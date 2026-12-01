import { Events } from '@wailsio/runtime';
import { useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import {
  Button, DataTable, InlineLoading, InlineNotification, Modal, Select, SelectItem,
  Table, TableBody, TableCell, TableContainer, TableHead, TableHeader, TableRow,
  TextInput, Theme,
} from '@carbon/react';
import { CloudDownload, Renew, Group, GroupObjects, ListBoxes, RepoSourceCode, UserMultiple } from '@carbon/icons-react';
import './carbon.scss';
import '@ibm/plex-sans/css/ibm-plex-sans-default.min.css';
import '@ibm/plex-mono/css/ibm-plex-mono-default.min.css';
import './style.css';
import { TokenWizard } from './TokenWizard';
import { Updates } from './Updates';
import { api } from './backend';
import type { Account, InventoryItem, InventoryView, RunnerDetails, View } from './backend';

const items = [
  { id: 'accounts', title: 'Accounts', icon: UserMultiple },
  { id: 'repositories', title: 'Repositories', icon: RepoSourceCode },
  { id: 'organizations', title: 'Organizations', icon: Group },
  { id: 'runners', title: 'Runners', icon: ListBoxes },
  { id: 'groups', title: 'Runner groups', icon: GroupObjects },
  { id: 'packages', title: 'Runner packages', icon: CloudDownload },
  { id: 'updates', title: 'Application updates', icon: Renew },
] as const;

function message(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

function ErrorNotice({ error }: { error: string }) {
  return error ? <InlineNotification kind="error" title="Operation failed" subtitle={error} hideCloseButton lowContrast /> : null;
}

function App() {
  const [theme, setTheme] = useState<'g100' | 'white'>(() => window.matchMedia('(prefers-color-scheme: dark)').matches ? 'g100' : 'white');
  useEffect(() => {
    const system = window.matchMedia('(prefers-color-scheme: dark)');
    const update = () => setTheme(system.matches ? 'g100' : 'white');
    system.addEventListener('change', update);
    return () => system.removeEventListener('change', update);
  }, []);
  const [about, setAbout] = useState(false);
  const [updateAvailable, setUpdateAvailable] = useState(false);
  const [updateRequest, requestUpdate] = useState(0);
  function openUpdates() {
    setAbout(false);
    setView('updates');
    requestUpdate((value) => value + 1);
  }
  useEffect(() => Events.On('application:update-check', openUpdates), []);
  const [view, setView] = useState<View>('accounts');
  const [version, setVersion] = useState('');
  const [profiles, setProfiles] = useState<Account[]>([]);
  const [profile, setProfile] = useState('');
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);

  async function loadProfiles() {
    setLoading(true);
    setError('');
    try {
      const updated = await api.accounts();
      setProfiles(updated);
      setProfile((selected) => updated.some((account) => selected === account.id) ? selected : '');
    } catch (failure) {
      setError(message(failure));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => { void loadProfiles(); }, []);
  useEffect(() => {
    let active = true;
    api.version().then((value) => { if (active) setVersion(value); }, () => {});
    return () => { active = false; };
  }, []);

  return (
    <Theme theme={theme} className="shell">
      <header className="topbar">
        <span className="app-brand"><img src="/grm.svg" width="26" height="26" alt="" />GitHub Runner Manager</span>
        <div className="app-brand">
          <span className="release-channel">Development preview{version && version !== 'development' && ' · ' + version}</span>
          {updateAvailable && <Button kind="ghost" size="sm" onClick={() => setView('updates')}>Update available</Button>}
          <Button kind="ghost" size="sm" onClick={() => setAbout(true)}>About</Button>
        </div>
      </header>
      <Modal open={about} passiveModal modalHeading="GitHub Runner Manager" onRequestClose={() => setAbout(false)}>
        <div className="app-brand"><img src="/grm.svg" width="48" height="48" alt="" />
          <p>{version ? `Version ${version}` : 'Development preview'}</p>
        </div>
        <p>Independent open-source application for inspecting GitHub Actions runner resources.</p>
        <Button size="sm" kind="ghost" onClick={openUpdates}>Check for Updates</Button>
      </Modal>
      <nav className="navigation" aria-label="Workspace">
        {items.map(({id, title, icon: Icon}) => (
          <button key={id} type="button" aria-current={id === view ? 'page' : undefined} onClick={() => setView(id)}>
            <Icon size={16} aria-hidden="true" />{title}
          </button>
        ))}
      </nav>
      <main className="workspace">
        <h1>{items.find((item) => item.id === view)?.title}</h1>
        <ErrorNotice error={error} />
        <div hidden={view !== 'updates'}><Updates current={version} request={updateRequest} onAvailable={setUpdateAvailable} /></div>
        {view === 'updates' ? null : view === 'accounts' ? (
          <Accounts profiles={profiles} loading={loading} available={!error} reload={loadProfiles} select={(id) => {
            setProfile(id);
            setView('repositories');
          }} />
        ) : view === 'packages' ? <Packages /> : (
          <>
            <Select id="profile" labelText="GitHub account" value={profile} onChange={(event) => setProfile(event.target.value)}>
              <SelectItem value="" text="Choose an account" />
              {profiles.map((account) => <SelectItem key={account.id} value={account.id} text={account.login + ' · ' + account.id.slice(0, 8)} />)}
            </Select>
            {profile ? <Inventory key={view + ':' + profile} view={view} profile={profile} />
              : <p className="empty">Connect and select an account to discover GitHub resources.</p>}
          </>
        )}
      </main>
    </Theme>
  );
}

type AccountAction = { kind: 'add' } | { kind: 'rotate' | 'remove'; account: Account };

function ProfileBackup({ reload, disabled }: { reload: () => Promise<void>; disabled: boolean }) {
  const [mode, setMode] = useState<'create' | 'restore'>();
  const [passphrase, setPassphrase] = useState('');
  const [confirm, setConfirm] = useState('');
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState('');
  const [error, setError] = useState('');
  const restore = mode === 'restore';
  const label = restore ? 'Restore profiles' : 'Back up profiles';
  const bytes = new TextEncoder().encode(passphrase).length;
  const ready = bytes >= 14 && bytes <= 1024 && (restore || passphrase === confirm);
  function dismiss() {
    setMode(undefined);
    setPassphrase('');
    setConfirm('');
  }
  async function submit() {
    if (!mode || !ready || busy) return;
    const secret = passphrase;
    dismiss();
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const result = await api.profileBackup(secret, restore);
      if (!result.path) return;
      if (restore) {
        setNotice(`Restored ${result.restored_profiles} profiles. Connect credentials with Rotate.`);
        await reload();
      } else {
        setNotice('Encrypted profile backup saved.');
      }
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section aria-label="Profile recovery">
      <div className="toolbar">
        <Button size="sm" kind="tertiary" disabled={disabled || busy} onClick={() => setMode('create')}>Back up profiles</Button>
        <Button size="sm" kind="tertiary" disabled={disabled || busy} onClick={() => setMode('restore')}>Restore profiles</Button>
      </div>
      {busy && <InlineLoading description="Processing encrypted profile backup…" />}
      <ErrorNotice error={error} />
      {notice && <p role="status" className="feedback">{notice}</p>}
      {mode && <Modal open modalHeading={label} primaryButtonText="Choose file"
        secondaryButtonText="Cancel" primaryButtonDisabled={!ready}
        onRequestClose={dismiss} onRequestSubmit={() => void submit()}>
        <p>Backups contain account identifiers and logins. GitHub tokens stay in the operating system vault.</p>
        <TextInput type="password" id="backup-passphrase" labelText="Backup passphrase" helperText="Use 14 to 1,024 UTF-8 bytes."
          autoComplete={restore ? 'current-password' : 'new-password'} value={passphrase}
          onChange={(event) => setPassphrase(event.target.value)} data-modal-primary-focus />
        {!restore && <TextInput type="password" id="backup-confirm" labelText="Confirm passphrase"
          autoComplete="new-password" value={confirm} onChange={(event) => setConfirm(event.target.value)} />}
      </Modal>}
    </section>
  );
}

function Accounts({ profiles, loading, available, reload, select }: {
  profiles: Account[];
  loading: boolean;
  available: boolean;
  reload: () => Promise<void>;
  select: (id: string) => void;
}) {
  const [action, setAction] = useState<AccountAction>();
  const [token, setToken] = useState('');
  const [validated, setValidated] = useState(false);
  const [permissionAccount, setPermissionAccount] = useState<string>();
  const [error, setError] = useState('');
  const [feedback, setFeedback] = useState('');
  const [busy, setBusy] = useState(false);

  function close() {
    if (busy) return;
    setToken('');
    setValidated(false);
    setAction(undefined);
  }

  async function perform() {
    if (!action || busy || (action.kind !== 'remove' && (!token || !validated))) return;
    const credential = token;
    setBusy(true);
    setError('');
    setFeedback('');
    try {
      switch (action.kind) {
        case 'add':
          setFeedback('Connected ' + (await api.add(credential)).login);
          break;
        case 'rotate':
          await api.rotate(action.account.id, credential);
          setFeedback('Updated the stored credential');
          break;
        case 'remove':
          await api.remove(action.account.id);
          setFeedback('Removed the local profile');
          break;
      }
      close();
      await reload();
    } catch (failure) {
      close();
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }

  async function verifyIdentity(id: string) {
    setBusy(true);
    setError('');
    setFeedback('');
    try {
      setFeedback('Authenticated as ' + (await api.verify(id)).login);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }

  async function checkDatabase() {
    setBusy(true);
    setError('');
    setFeedback('');
    try {
      await api.checkDatabase();
      setFeedback('Encrypted database page and structure checks passed');
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }

  const verb = action?.kind === 'rotate' ? 'Rotate credential' : action?.kind === 'remove' ? 'Remove account' : 'Connect account';

  return (
    <>
      <p className="description">GitHub Cloud profiles use credentials stored in the operating system vault.</p>
      <div className="toolbar">
        <Button size="sm" disabled={loading || busy || !available} onClick={() => setAction({kind: 'add'})}>Connect account</Button>
        <Button size="sm" kind="ghost" disabled={loading || busy} onClick={() => void reload()}>Refresh</Button>
        <Button size="sm" kind="ghost" disabled={loading || busy || !available} onClick={() => void checkDatabase()}>Check local database</Button>
      </div>
      <ProfileBackup reload={reload} disabled={loading || busy || !available} />
      <ErrorNotice error={error} />
      {feedback && <p role="status" className="feedback">{feedback}</p>}
      {(loading || busy) && <InlineLoading description="Updating account information…" />}
      {available && !profiles.length && !loading ? <p className="empty">No GitHub accounts are connected.</p> : (available && (
        <TableContainer>
          <Table size="sm" aria-label="Connected GitHub accounts">
            <TableHead><TableRow><TableHeader>GitHub login</TableHeader><TableHeader>Profile ID</TableHeader><TableHeader>Actions</TableHeader></TableRow></TableHead>
            <TableBody>
              {profiles.map((account) => <TableRow key={account.id}>
                <TableCell>{account.login}</TableCell>
                <TableCell><code>{account.id}</code></TableCell>
                <TableCell>
                  <div className="row-actions" role="group" aria-label={'Actions for ' + account.login}>
                    <Button size="sm" kind="ghost" disabled={busy} onClick={() => select(account.id)}>Discover</Button>
                    <Button size="sm" kind="ghost" disabled={busy} onClick={() => void verifyIdentity(account.id)}>Verify identity</Button>
                    <Button size="sm" kind="ghost" disabled={busy} onClick={() => setPermissionAccount(account.id)}>Check access</Button>
                    <Button size="sm" kind="ghost" disabled={busy} onClick={() => setAction({kind: 'rotate', account})}>Rotate</Button>
                    <Button size="sm" kind="danger--ghost" disabled={busy} onClick={() => setAction({kind: 'remove', account})}>Remove</Button>
                  </div>
                </TableCell>
              </TableRow>)}
            </TableBody>
          </Table>
        </TableContainer>
      ))}
      {permissionAccount && <Modal open passiveModal hasScrollingContent modalHeading="Check GitHub access" onRequestClose={() => setPermissionAccount(undefined)}>
        <TokenWizard token="" onToken={() => {}} account={permissionAccount} />
      </Modal>}
      {action && <Modal open hasScrollingContent
        danger={action.kind === 'remove'}
        modalHeading={verb}
        primaryButtonText={verb}
        secondaryButtonText="Cancel"
        primaryButtonDisabled={busy || action.kind !== 'remove' && (!token || !validated)}
        onRequestClose={close}
        onRequestSubmit={() => void perform()}
      >
        {action.kind === 'remove' ? <p>Remove the profile and stored credential for {action.account.login} from this device?</p>
          : <TokenWizard token={token} onToken={setToken} onValidated={setValidated} />}
      </Modal>}
    </>
  );
}

const columns = {
  repositories: [{ key: 'name', header: 'Repository' }, { key: 'detail', header: 'Visibility' }],
  organizations: [{ key: 'name', header: 'Organization' }, { key: 'detail', header: 'GitHub ID' }],
  groups: [
    { key: 'name', header: 'Runner group' }, { key: 'detail', header: 'Visibility' },
    { key: 'activity', header: 'Public repositories' }, { key: 'provenance', header: 'Source' },
  ],
  runners: [
    { key: 'name', header: 'Runner' }, { key: 'os', header: 'OS' },
    { key: 'detail', header: 'GitHub status' }, { key: 'activity', header: 'Activity' }, { key: 'labels', header: 'Labels' },
  ],
};

function row(item: InventoryItem, view: InventoryView) {
  const id = String(item.id);
  switch (view) {
    case 'repositories':
      return { id, name: item.full_name ?? id, detail: item.private ? 'Private' : 'Public' };
    case 'organizations':
      return { id, name: item.login ?? id, detail: id };
    case 'groups':
      return {
        id, name: item.name ?? id, detail: item.visibility ?? 'Unknown',
        activity: item.allows_public_repositories ? 'Allowed' : 'Disallowed',
        provenance: item.inherited ? 'Inherited' : item.default ? 'Default' : 'Custom',
      };
    case 'runners':
      return {
        id, name: item.name ?? id, os: item.os ?? 'Unknown',
        detail: item.status ?? 'Unknown', activity: item.busy ? 'Busy' : item.status === 'online' ? 'Idle' : '–',
        labels: (item.labels ?? []).map((label) => label.name).join(', '),
      };
  }
}

function Inventory({ view, profile }: { view: InventoryView; profile: string }) {
  const requiresTarget = view === 'runners' || view === 'groups';
  const [scope, setScope] = useState(view === 'groups' ? 'org' : 'repo');
  const [target, setTarget] = useState('');
  const [query, setQuery] = useState({ scope: '', target: '', request: 0 });
  const [records, setRecords] = useState<InventoryItem[]>([]);
  const [status, setStatus] = useState<'idle' | 'loading' | 'ready' | 'error'>('idle');
  const [error, setError] = useState('');
  const [filter, setFilter] = useState('');
  const [runnerID, setRunnerID] = useState('');

  useEffect(() => {
    if (requiresTarget && !query.target) return;
    let active = true;
    setStatus('loading');
    setError('');
    api.inventory(profile, view, query.scope, query.target).then(
      (result) => {
        if (!active) return;
        setRecords(result);
        setStatus('ready');
      },
      (failure: unknown) => {
        if (!active) return;
        setError(message(failure));
        setStatus('error');
      },
    );
    return () => { active = false; };
  }, [profile, query, view, requiresTarget]);

  const rows = records.map((item) => row(item, view)).filter((item) =>
    Object.values(item).some((value) => value.toLowerCase().includes(filter.trim().toLowerCase())));
  const scopeTarget = scope === 'repo' ? 'Owner/repository' : scope === 'enterprise' ? 'Enterprise slug' : 'Organization login';
  const resource = view === 'groups' ? 'runner groups' : 'runners';
  return (
    <section className="inventory" aria-label="Results">
      {requiresTarget && (
        <form className="runner-form" onSubmit={(event) => {
          event.preventDefault();
          if (target.trim()) {
            setRunnerID('');
            setQuery({ scope, target: target.trim(), request: query.request + 1 });
          }
        }}>
          <Select id="scope" labelText="Scope" value={scope} onChange={(event) => {
            setScope(event.target.value);
            setTarget('');
          }}>
            {view !== 'groups' && <SelectItem value="repo" text="Repository" />}
            <SelectItem value="org" text="Organization" />
            <SelectItem value="enterprise" text="Enterprise" />
          </Select>
          <TextInput id="target" labelText={scopeTarget} value={target} onChange={(event) => setTarget(event.target.value)} required />
          <Button disabled={!target.trim() || status === 'loading'} type="submit">List {resource}</Button>
        </form>
      )}
      {status === 'idle' && requiresTarget && <p className="empty">Choose a scope and enter its target to list {resource}.</p>}
      {!requiresTarget && <Button kind="ghost" size="sm" disabled={status === 'loading'} onClick={() =>
        setQuery({ ...query, request: query.request + 1 })}>Refresh</Button>}
      <ErrorNotice error={error} />
      {status === 'loading' && <InlineLoading description="Retrieving GitHub inventory…" />}
      {status === 'ready' && (
        <>
          {query.target && <p className="feedback">Results for <strong>{query.target}</strong></p>}
          <TextInput type="search" id="filter" labelText="Filter results" value={filter} onChange={(event) => setFilter(event.target.value)} />
          {rows.length === 0 ? <p className="empty">No matching results.</p> : (
            <DataTable rows={rows} headers={columns[view]} isSortable size="sm">
              {({ rows: visible, headers, getHeaderProps, getTableProps }) => (
                <TableContainer>
                  <Table {...getTableProps()} aria-label={view}>
                    <TableHead><TableRow>
                      {headers.map((header) => {
                        const { key, ...props } = getHeaderProps({header});
                        return <TableHeader key={key} {...props}>{header.header}</TableHeader>;
                      })}
                    </TableRow></TableHead>
                    <TableBody>
                      {visible.map((record) => <TableRow key={record.id}>
                        {record.cells.map((cell) => <TableCell key={cell.id}>
                          {view === 'runners' && cell.info.header === 'name' && Number.isSafeInteger(Number(record.id))
                            ? <Button kind="ghost" size="sm" onClick={() => setRunnerID(record.id)}>{cell.value}</Button>
                            : cell.value}
                        </TableCell>)}
                      </TableRow>)}
                    </TableBody>
                  </Table>
                </TableContainer>
              )}
            </DataTable>
          )}
        </>
      )}
      {runnerID && <RunnerInspection profile={profile} scope={query.scope} target={query.target}
        runnerID={runnerID} onClose={() => setRunnerID('')} />}
    </section>
  );
}

function RunnerInspection({profile, scope, target, runnerID, onClose}: {
  profile: string; scope: string; target: string; runnerID: string; onClose: () => void;
}) {
  const [details, setDetails] = useState<RunnerDetails>();
  const [error, setError] = useState('');

  useEffect(() => {
    let active = true;
    api.inspectRunner(profile, scope, target, runnerID).then(
      (result) => { if (active) setDetails(result); },
      (failure: unknown) => { if (active) setError(message(failure)); },
    );
    return () => { active = false; };
  }, [profile, scope, target, runnerID]);

  return (
    <Modal open passiveModal modalHeading={details?.name ?? 'Runner details'} modalLabel={target} onRequestClose={onClose}>
      <ErrorNotice error={error} />
      {!details && !error && <InlineLoading description="Retrieving runner details…" />}
      {details && <dl>
        <dt>Runner ID</dt><dd>{runnerID}</dd>
        <dt>Operating system</dt><dd>{details.os || 'Unknown'}</dd>
        <dt>GitHub status</dt><dd>{details.status}</dd>
        <dt>Activity</dt><dd>{details.busy ? 'Busy' : details.status === 'online' ? 'Idle' : 'Unavailable'}</dd>
        {details.version && <><dt>Runner version</dt><dd>{details.version}</dd></>}
        {details.ephemeral !== undefined && <><dt>Ephemeral</dt><dd>{details.ephemeral ? 'Yes' : 'No'}</dd></>}
        <dt>Labels</dt><dd>{details.labels.length ? details.labels.map((label) =>
          `${label.name} (${label.type})`).join(', ') : 'None'}</dd>
      </dl>}
    </Modal>
  );
}

function Packages() {
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const [download, setDownload] = useState<{path: string; version: string}>();

  async function fetchArchive(stage: boolean) {
    setLoading(true);
    setError('');
    setDownload(undefined);
    try {
      const result = await (stage ? api.stage() : api.download());
      if (result.path) setDownload(result);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setLoading(false);
    }
  }

  return (
    <>
      <p className="description">Download the official runner package for this machine. The download is checked against its pinned size and SHA-256 digest.</p>
      <div className="toolbar">
        <Button disabled={loading} renderIcon={CloudDownload} onClick={() => void fetchArchive(false)}>Download archive</Button>
        <Button disabled={loading} kind="secondary" onClick={() => void fetchArchive(true)}>Prepare directory</Button>
      </div>
      <p className="description">Preparing a directory extracts the executable files and skips the bundled Node tool symlinks.</p>
      {loading && <InlineLoading description="Preparing runner archive…" />}
      <ErrorNotice error={error} />
      {download && <p role="status" className="feedback">Verified runner {download.version}<br /><code>{download.path}</code></p>}
    </>
  );
}

const root = document.getElementById('root');
if (root) createRoot(root).render(<App />);
