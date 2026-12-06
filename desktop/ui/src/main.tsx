import { Events, Window } from '@wailsio/runtime';
import { useEffect, useState, type ChangeEvent } from 'react';
import { createRoot } from 'react-dom/client';
import {
  Button, DataTable, FeatureFlags, InlineLoading, InlineNotification, MenuButton, MenuItem, MenuItemDivider, MenuItemRadioGroup,
  Pagination, PasswordInput, Select, SelectItem, Table, TableBody, TableCell, TableContainer, TableHead, TableHeader,
  TableRow, TableToolbar, TableToolbarContent, TableToolbarSearch, TextInput, Theme,
} from '@carbon/react';
import { CloudDownload, Dashboard, Renew, Group, GroupObjects, ListBoxes, RepoSourceCode, UserMultiple } from '@carbon/icons-react';
import '@ibm/plex-sans/css/ibm-plex-sans-default.min.css';
import '@ibm/plex-mono/css/ibm-plex-mono-default.min.css';
import './app.scss';
import { BrowserConnection } from './BrowserConnection';
import { AppConnection } from './AppConnection';
import { TokenWizard } from './TokenWizard';
import { Updates } from './Updates';
import { LocalRunners } from './Runners';
import { Operations } from './Operations';
import { api } from './backend';
import type { Account, CLISession, InventoryItem, InventoryView, RunnerDetails, View } from './backend';
import { Dialog, EmptyState, ErrorNotice, ResourcePicker, message, returnFocusToHeading, type Resource } from './ui';

const items = [
  { id: 'accounts', title: 'Accounts', icon: UserMultiple },
  { id: 'repositories', title: 'Repositories', icon: RepoSourceCode },
  { id: 'organizations', title: 'Organizations', icon: Group },
  { id: 'runners', title: 'Runners', icon: ListBoxes },
  { id: 'groups', title: 'Runner groups', icon: GroupObjects },
  { id: 'operations', title: 'Operations', icon: Dashboard },
  { id: 'packages', title: 'Runner packages', icon: CloudDownload },
  { id: 'updates', title: 'Application updates', icon: Renew },
] as const;

type ThemeChoice = 'system' | 'light' | 'dark';
const themeLabels: Record<ThemeChoice, string> = { system: 'Match system', light: 'Light', dark: 'Dark' };
const themeKey = 'grm.theme';
const systemDark = window.matchMedia('(prefers-color-scheme: dark)');

function storedTheme(): ThemeChoice {
  try {
    const value = localStorage.getItem(themeKey);
    return value === 'light' || value === 'dark' ? value : 'system';
  } catch {
    return 'system';
  }
}

// The CSS theme follows data-theme on <html>; the native window background follows too, so resizing
// and window gaps never show the other theme's colour.
function applyTheme(choice: ThemeChoice) {
  if (choice === 'system') delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = choice;
  const dark = choice === 'dark' || (choice === 'system' && systemDark.matches);
  void Window.SetBackgroundColour(...(dark ? [22, 22, 22, 255] : [255, 255, 255, 255]) as [number, number, number, number]).catch(() => {});
}

applyTheme(storedTheme());

function App() {
  const [theme, setTheme] = useState<ThemeChoice>(storedTheme);
  useEffect(() => {
    applyTheme(theme);
    try {
      if (theme === 'system') localStorage.removeItem(themeKey); else localStorage.setItem(themeKey, theme);
    } catch { /* preference stays for this session */ }
    if (theme !== 'system') return;
    const update = () => applyTheme('system');
    systemDark.addEventListener('change', update);
    return () => systemDark.removeEventListener('change', update);
  }, [theme]);
  const [about, setAbout] = useState(false);
  const [updateAvailable, setUpdateAvailable] = useState(false);
  const [updateRequest, requestUpdate] = useState(0);
  function openUpdates() {
    returnFocusToHeading();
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
  const [addRunner, requestAddRunner] = useState(0);

  async function loadProfiles() {
    setLoading(true);
    setError('');
    try {
      const updated = await api.accounts();
      setProfiles(updated);
      setProfile((selected) => updated.some((account) => selected === account.id)
        ? selected
        : updated.find((account) => account.default)?.id ?? '');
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

  const channel = 'Development preview' + (version && version !== 'development' ? ' · ' + version : '');
  return (
    <div className="shell">
      <Theme theme="g100" as="header" className="topbar">
        <span className="app-brand"><img src="/grm.svg" width="24" height="24" alt="" />GitHub Runner Manager</span>
        <div className="topbar-actions">
          <span className="release-channel" title={channel}>{channel}</span>
          {updateAvailable && <Button kind="ghost" size="sm" onClick={() => setView('updates')}>Update available</Button>}
          <MenuButton label="Theme" kind="ghost" size="sm" menuAlignment="bottom-end">
            <MenuItemRadioGroup label="Theme" items={['system', 'light', 'dark']}
              itemToString={(item) => themeLabels[item as ThemeChoice]} selectedItem={theme} onChange={(item) => setTheme(item as ThemeChoice)} />
          </MenuButton>
          <Button kind="ghost" size="sm" onClick={() => setAbout(true)}>About</Button>
        </div>
      </Theme>
      {about && <Dialog passiveModal size="sm" modalHeading="GitHub Runner Manager" onRequestClose={() => setAbout(false)}>
        <div className="stack">
          <div className="app-brand"><img src="/grm.svg" width="48" height="48" alt="" />
            <p>{version ? `Version ${version}` : 'Development preview'}</p>
          </div>
          <p>Independent open-source application for inspecting GitHub Actions runner resources.</p>
          <div><Button size="sm" kind="tertiary" onClick={openUpdates}>Check for updates</Button></div>
        </div>
      </Dialog>}
      <nav className="navigation" aria-label="Workspace">
        {items.map(({id, title, icon: Icon}) => (
          <button key={id} type="button" aria-current={id === view ? 'page' : undefined} onClick={() => { setView(id); requestAddRunner(0); }}>
            <Icon size={16} aria-hidden="true" />{title}
          </button>
        ))}
      </nav>
      <main className="workspace">
        <h1 tabIndex={-1}>{items.find((item) => item.id === view)?.title}</h1>
        <ErrorNotice error={error} title="Local storage unavailable" />
        <div hidden={view !== 'updates'}><Updates current={version} request={updateRequest} onAvailable={setUpdateAvailable} /></div>
        {view === 'updates' ? null : view === 'accounts' ? (
          <Accounts profiles={profiles} loading={loading} available={!error} reload={loadProfiles} select={(id) => {
            setProfile(id);
            setView('repositories');
          }} addRunner={() => { setView('runners'); requestAddRunner((value) => value + 1); }} />
        ) : view === 'packages' ? <Packages /> : view === 'operations' ? <Operations profiles={profiles} profile={profile} setProfile={setProfile} /> : (
          <>
            {view === 'runners' && <LocalRunners profiles={profiles} profile={profile} addRequest={addRunner} />}
            {view === 'runners' && <h2 className="section-heading">On GitHub</h2>}
            <div className="field field--account">
              <Select id="profile" labelText="GitHub account" value={profile} onChange={(event) => setProfile(event.target.value)}>
                <SelectItem value="" text="Choose an account" />
                {profiles.map((account) => <SelectItem key={account.id} value={account.id} text={(account.display_name ? account.display_name + ' (' + account.login + ')' : account.login) + ' · ' + (account.host ?? 'github.com') + ' · ' + account.id.slice(0, 8)} />)}
              </Select>
            </div>
            {profile ? <Inventory key={view + ':' + profile} view={view} profile={profile} host={profiles.find((item) => item.id === profile)?.host ?? 'github.com'} />
              : <EmptyState title="Choose an account">
                <p>{profiles.length ? 'Select a connected GitHub account to discover its resources.' : 'Connect a GitHub account in Accounts to discover its resources.'}</p>
              </EmptyState>}
          </>
        )}
      </main>
    </div>
  );
}

type AccountAction = { kind: 'add' | 'gh' | 'browser' | 'app' } | { kind: 'rotate' | 'remove' | 'rotate-app'; account: Account };

function ProfileBackup({ reload, disabled }: { reload: () => Promise<void>; disabled: boolean }) {
  const [mode, setMode] = useState<'create' | 'restore'>();
  const [rotating, setRotating] = useState(false);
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
  async function rotateKey() {
    setRotating(false);
    setBusy(true);
    setError('');
    setNotice('');
    try {
      await api.rotateDatabaseKey();
      setNotice('The account database now uses a new encryption key.');
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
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
        setNotice(`Restored ${result.restored_profiles} profiles. Connect credentials with Replace token.`);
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
    <section className="stack" aria-label="Profile recovery">
      <div className="toolbar">
        <Button size="md" kind="ghost" disabled={disabled || busy} onClick={() => setMode('create')}>Back up profiles</Button>
        <Button size="md" kind="ghost" disabled={disabled || busy} onClick={() => setMode('restore')}>Restore profiles</Button>
        <Button size="md" kind="ghost" disabled={disabled || busy} onClick={() => setRotating(true)}>Rotate database key</Button>
        {busy && <InlineLoading description="Updating encrypted profile data…" />}
      </div>
      <ErrorNotice error={error} />
      {notice && <p role="status" className="feedback">{notice}</p>}
      {rotating && <Dialog size="sm" modalHeading="Rotate database key" primaryButtonText="Rotate key"
        secondaryButtonText="Cancel" onRequestClose={() => setRotating(false)} onRequestSubmit={() => void rotateKey()}>
        <p>The local account database is re-encrypted with a new random key, and the key in the operating system vault is replaced. GitHub tokens are not changed. Existing backups keep working: they use their own passphrase.</p>
      </Dialog>}
      {mode && <Dialog size="sm" modalHeading={label} primaryButtonText="Choose file"
        secondaryButtonText="Cancel" primaryButtonDisabled={!ready}
        onRequestClose={dismiss} onRequestSubmit={() => void submit()}>
        <div className="stack">
          <p>Backups contain account identifiers and logins. GitHub tokens stay in the operating system vault.</p>
          <PasswordInput id="backup-passphrase" labelText="Backup passphrase" helperText="Use 14 to 1,024 UTF-8 bytes."
            autoComplete={restore ? 'current-password' : 'new-password'} value={passphrase}
            onChange={(event) => setPassphrase(event.target.value)} data-modal-primary-focus />
          {!restore && <PasswordInput id="backup-confirm" labelText="Confirm passphrase" autoComplete="new-password" value={confirm}
            invalid={confirm !== '' && confirm !== passphrase} invalidText="Passphrases don’t match."
            onChange={(event) => setConfirm(event.target.value)} />}
        </div>
      </Dialog>}
    </section>
  );
}

function Accounts({ profiles, loading, available, reload, select, addRunner }: {
  profiles: Account[];
  loading: boolean;
  available: boolean;
  reload: () => Promise<void>;
  select: (id: string) => void;
  addRunner: () => void;
}) {
  const [action, setAction] = useState<AccountAction>();
  const [token, setToken] = useState('');
  const [tokenHost, setTokenHost] = useState('github.com');
  const [validated, setValidated] = useState(false);
  const [browserConfigured, setBrowserConfigured] = useState(false);
  useEffect(() => { void api.browserConfigured().then(setBrowserConfigured, () => {}); }, []);
  const [sessions, setSessions] = useState<CLISession[]>();
  const [session, setSession] = useState('');
  const [sessionError, setSessionError] = useState('');
  const [sessionLoading, setSessionLoading] = useState(false);
  const selectedSession = sessions?.find(item => item.host + '/' + item.login === session);
  const [permissionAccount, setPermissionAccount] = useState<string>();
  const [renaming, setRenaming] = useState<Account>();
  const [displayName, setDisplayName] = useState('');
  const [error, setError] = useState('');
  const [feedback, setFeedback] = useState('');
  const [busy, setBusy] = useState(false);

  function close() {
    if (busy || sessionLoading) return;
    setToken('');
    setTokenHost('github.com');
    setSession('');
    setSessions(undefined);
    setSessionError('');
    setValidated(false);
    setAction(undefined);
  }

  async function loadSessions() {
    setSessionLoading(true);
    setSessions(undefined);
    setSession('');
    setSessionError('');
    try {
      const items = await api.cliSessions();
      setSessions(items);
      const usable = items.filter(item => item.state === 'success');
      if (usable.length === 1) setSession(usable[0].host + '/' + usable[0].login);
    } catch (failure) {
      setSessionError(message(failure));
    } finally {
      setSessionLoading(false);
    }
  }

  async function perform() {
    if (!action || action.kind === 'browser' || action.kind === 'app' || action.kind === 'rotate-app' || busy || (action.kind === 'gh' ? !selectedSession :
      action.kind !== 'remove' && (!token || !validated))) return;
    const credential = token;
    setBusy(true);
    setError('');
    setFeedback('');
    try {
      switch (action.kind) {
        case 'gh':
        case 'add': {
          const account = action.kind === 'gh' && selectedSession
            ? await api.connectCLI(selectedSession.host, selectedSession.login)
            : await api.add(credential, tokenHost);
          close();
          await reload();
          select(account.id);
          return;
        }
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

  async function saveProfilePreference(operation: () => Promise<void>, label: string) {
    setBusy(true);
    setError('');
    setFeedback('');
    try {
      await operation();
      setRenaming(undefined);
      await reload();
      setFeedback(label);
    } catch (failure) {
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

  const wizardHost = action && 'account' in action ? action.account.host || 'github.com' : tokenHost || 'github.com';
  const verb = action?.kind === 'browser' ? 'Connect with GitHub' : action?.kind === 'gh' ? 'Connect GitHub CLI account' : action?.kind === 'rotate' ? 'Replace token' : action?.kind === 'remove' ? 'Remove account' : 'Connect account';

  return (
    <>
      <p className="description">Connect your GitHub CLI session or save a personal access token in the operating system vault.</p>
      <div className="toolbar">
        <Button size="md" disabled={loading || busy || !available} onClick={() => setAction({kind: 'gh'})}>Connect account</Button>
        <Button size="md" kind="ghost" disabled={loading || busy} onClick={() => void reload()}>Refresh</Button>
        <Button size="md" kind="ghost" disabled={loading || busy || !available} onClick={() => void checkDatabase()}>Check local database</Button>
        {(loading || busy) && <InlineLoading description="Updating account information…" />}
      </div>
      <ProfileBackup reload={reload} disabled={loading || busy || !available} />
      <ErrorNotice error={error} />
      {feedback && <p role="status" className="feedback">{feedback}</p>}
      {available && !profiles.length && !loading ? <EmptyState title="No GitHub accounts are connected.">
        <p>Local storage is ready. Connect an account to see the repositories it can access, then choose a target in Runners.</p>
        <p>No account? Add a runner with a registration token copied from your repository, organization or enterprise settings on GitHub.</p>
        <div><Button size="md" kind="tertiary" onClick={addRunner}>Add runner with a token</Button></div>
        <p>You can also check for application updates without a GitHub account.</p>
      </EmptyState> : (available && profiles.length > 0 && (
        <TableContainer>
          <Table size="md" aria-label="Connected GitHub accounts">
            <TableHead><TableRow><TableHeader>GitHub login</TableHeader><TableHeader>Host and method</TableHeader><TableHeader>Actions</TableHeader></TableRow></TableHead>
            <TableBody>
              {profiles.map((account) => <TableRow key={account.id}>
                <TableCell>{account.display_name && <strong>{account.display_name} · </strong>}{account.login}{account.default && ' · Default'}</TableCell>
                <TableCell>{account.host || 'github.com'} · {account.method === 'gh' ? 'GitHub CLI' : account.method === 'app' ? 'GitHub App' : 'Vault credential'}</TableCell>
                <TableCell className="actions-cell">
                  <div className="toolbar" role="group" aria-label={'Actions for ' + account.login}>
                    <Button size="sm" kind="ghost" disabled={busy} onClick={() => select(account.id)}>Discover</Button>
                    <MenuButton label="Actions" kind="ghost" size="sm" menuAlignment="bottom-end" disabled={busy}>
                      <MenuItem label="Verify identity" onClick={() => void verifyIdentity(account.id)} />
                      <MenuItem label="Check access" onClick={() => setPermissionAccount(account.id)} />
                      {account.method === 'app' ? <MenuItem label="Replace key" onClick={() => setAction({kind: 'rotate-app', account})} />
                        : account.method !== 'gh' && <MenuItem label="Replace token" onClick={() => setAction({kind: 'rotate', account})} />}
                      <MenuItem label="Rename" onClick={() => { setDisplayName(account.display_name ?? ''); setRenaming(account); }} />
                      <MenuItem label={account.default ? 'Clear default' : 'Set as default'} onClick={() => void saveProfilePreference(
                        () => api.setDefault(account.default ? '' : account.id), account.default ? 'Default account cleared' : 'Default account updated')} />
                      <MenuItemDivider />
                      <MenuItem kind="danger" label="Remove" onClick={() => setAction({kind: 'remove', account})} />
                    </MenuButton>
                  </div>
                </TableCell>
              </TableRow>)}
            </TableBody>
          </Table>
        </TableContainer>
      ))}
      {renaming && <Dialog size="sm" modalHeading={'Rename ' + renaming.login} primaryButtonText="Save name" secondaryButtonText="Cancel"
        primaryButtonDisabled={busy} onRequestClose={() => !busy && setRenaming(undefined)}
        onRequestSubmit={() => void saveProfilePreference(() => api.rename(renaming.id, displayName), 'Profile name saved')}>
        <div className="stack">
          <TextInput id="account-display-name" labelText="Local profile name" helperText="Leave blank to use the GitHub login."
            maxLength={80} value={displayName} onChange={(event) => setDisplayName(event.target.value)} data-modal-primary-focus />
          <ErrorNotice error={error} />
        </div>
      </Dialog>}
      {permissionAccount && <Dialog passiveModal hasScrollingContent modalHeading="Check GitHub access" onRequestClose={() => setPermissionAccount(undefined)}>
        <TokenWizard token="" onToken={() => {}} account={permissionAccount} />
      </Dialog>}
      {action?.kind === 'browser' && <Dialog passiveModal hasScrollingContent modalHeading="Connect with GitHub" onRequestClose={close}>
        <BrowserConnection onConnected={async (account) => { close(); await reload(); select(account.id); }} />
      </Dialog>}
      {(action?.kind === 'app' || action?.kind === 'rotate-app') && <Dialog passiveModal hasScrollingContent
        modalHeading={action.kind === 'rotate-app' ? 'Replace the key of ' + action.account.login : 'Connect a GitHub App'} onRequestClose={close}>
        <AppConnection rotate={action.kind === 'rotate-app' ? action.account : undefined} onConnected={async (account) => {
          close(); await reload();
          if (account) select(account.id); else setFeedback('Replaced the GitHub App key');
        }} />
      </Dialog>}
      {action && action.kind !== 'browser' && action.kind !== 'app' && action.kind !== 'rotate-app' && <Dialog key={action.kind} hasScrollingContent
        size={action.kind === 'remove' ? 'sm' : undefined}
        danger={action.kind === 'remove'}
        modalHeading={verb}
        primaryButtonText={verb}
        secondaryButtonText="Cancel"
        primaryButtonDisabled={busy || (action.kind === 'gh' ? !selectedSession : action.kind !== 'remove' && (!token || !validated))}
        onRequestClose={close}
        onRequestSubmit={() => void perform()}
      >
        {action.kind === 'remove' ? <p>Disconnect {action.account.login} from this application? GitHub runners and your GitHub CLI sessions stay active. For a stored token, you can also revoke it in GitHub.</p>
          : action.kind === 'gh' ? <div className="stack">
            <p>Connect an account already signed in to GitHub CLI, authorize in your browser, or use a personal access token.</p>
            <div className="toolbar">
              {browserConfigured && <Button size="sm" kind="tertiary" disabled={sessionLoading || busy} onClick={() => setAction({kind: 'browser'})}>Authorize in browser</Button>}
              <Button size="sm" kind="tertiary" disabled={sessionLoading || busy} onClick={() => void loadSessions()}>{sessions ? 'Refresh GitHub CLI sessions' : 'Find GitHub CLI sessions'}</Button>
              <Button size="sm" kind="ghost" disabled={sessionLoading || busy} onClick={() => setAction({kind: 'add'})}>Use a personal access token</Button>
              <Button size="sm" kind="ghost" disabled={sessionLoading || busy} onClick={() => setAction({kind: 'app'})}>Use a GitHub App</Button>
            </div>
            {sessionLoading && <InlineLoading description="Finding authenticated GitHub CLI accounts…" />}
            <ErrorNotice error={sessionError} />
            {sessions && sessions.some(item => item.state === 'success') && <Select id="gh-session" labelText="GitHub CLI account"
              value={session} disabled={busy} onChange={(event) => setSession(event.target.value)}>
              <SelectItem value="" text="Select an account" />
              {sessions.filter(item => item.state === 'success').map(item => {
                const id = item.host + '/' + item.login;
                return <SelectItem key={id} value={id} text={item.login + ' · ' + item.host} />;
              })}
            </Select>}
            {sessions && !sessions.some(item => item.state === 'success') && <p>Open Terminal and run <code>gh auth login</code>, then refresh. You can also connect with a personal access token.</p>}
          </div> : <div className="stack">
            {action.kind === 'add' && <TextInput id="token-host" labelText="GitHub host" value={tokenHost}
              helperText="github.com, a GitHub Enterprise Server hostname, or SUBDOMAIN.ghe.com"
              onChange={(event) => { setTokenHost(event.target.value.trim()); setValidated(false); }} />}
            <TokenWizard key={wizardHost} token={token} onToken={setToken} onValidated={setValidated} host={wizardHost} />
          </div>}
      </Dialog>}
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

const nouns: Record<InventoryView, string> = { repositories: 'repositories', organizations: 'organizations', runners: 'runners', groups: 'runner groups' };

function Inventory({ view, profile, host }: { view: InventoryView; profile: string; host: string }) {
  const requiresTarget = view === 'runners' || view === 'groups';
  const [scope, setScope] = useState(view === 'groups' ? 'org' : 'repo');
  const [target, setTarget] = useState('');
  const [query, setQuery] = useState({ scope: '', target: '', request: 0 });
  const [records, setRecords] = useState<InventoryItem[]>([]);
  const [status, setStatus] = useState<'idle' | 'loading' | 'ready' | 'error'>('idle');
  const [error, setError] = useState('');
  const [runnerID, setRunnerID] = useState('');
  const [group, setGroup] = useState<InventoryItem>();
  const [choices, setChoices] = useState<Resource[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [discoveryFailure, setDiscoveryFailure] = useState(false);
  const [manual, setManual] = useState(false);
  const [targetError, setTargetError] = useState('');
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(25);

  useEffect(() => {
    if (!requiresTarget || scope === 'enterprise' || manual) return;
    let current = true;
    setChoices([]);
    setDiscovering(true);
    setDiscoveryFailure(false);
    const repository = scope === 'repo';
    void api.inventory(profile, repository ? 'repositories' : 'organizations', '', '').then(
      (items) => {
        if (current) setChoices(items.flatMap((item) => {
          const name = repository ? item.full_name : item.login;
          return name ? [{ name, private: repository ? Boolean(item.private) : undefined }] : [];
        }));
      },
      () => { if (current) setDiscoveryFailure(true); },
    ).finally(() => { if (current) setDiscovering(false); });
    return () => { current = false; };
  }, [requiresTarget, scope, profile, manual]);

  useEffect(() => {
    if (requiresTarget && !query.target) return;
    let active = true;
    setStatus('loading');
    setError('');
    api.inventory(profile, view, query.scope, query.target).then(
      (result) => {
        if (!active) return;
        setRecords(result);
        setPage(1);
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

  const rows = records.map((item) => row(item, view));
  const scopeTarget = scope === 'repo' ? 'Owner/repository' : scope === 'enterprise' ? 'Enterprise slug' : 'Organization login';
  const resource = nouns[view];
  const refresh = () => setQuery({ ...query, request: query.request + 1 });
  return (
    <section className="stack" aria-label="Results">
      {requiresTarget && (
        <form className="stack" aria-label={'Choose where to list ' + resource} onSubmit={(event) => {
          event.preventDefault();
          // The button stays enabled while loading so keyboard focus stays on it; repeat submits are ignored.
          if (status === 'loading') return;
          setTargetError('');
          let name = target.trim();
          if (scope === 'repo' && name.includes('://')) {
            try {
              const url = new URL(name);
              if (url.protocol !== 'https:' || url.host !== host || url.username || url.password || url.search || url.hash) throw new Error();
              name = url.pathname.replace(/^\//, '').replace(/\/$/, '');
            } catch {
              setTargetError('Enter an HTTPS repository URL on ' + host + ', or use owner/repository.');
              return;
            }
          }
          if (name) {
            setRunnerID('');
            setQuery({ scope, target: name, request: query.request + 1 });
          }
        }}>
          <div className="form-row">
          <div className="field field--narrow">
            <Select id="scope" labelText="Scope" value={scope} onChange={(event) => {
              setScope(event.target.value);
              setManual(false);
              setTargetError('');
              setTarget('');
            }}>
              {view !== 'groups' && <SelectItem value="repo" text="Repository" />}
              <SelectItem value="org" text="Organization" />
              <SelectItem value="enterprise" text="Enterprise" />
            </Select>
          </div>
          <div className="field">
            {manual || scope === 'enterprise' ?
              <TextInput id="target" labelText={scopeTarget} value={target} required
                helperText={scope === 'repo' ? 'Paste a repository URL or enter owner/repository.' : scope === 'org' ? 'Enter the organization login.' : 'Enter the enterprise slug from its GitHub URL.'}
                invalid={Boolean(targetError)} invalidText={targetError}
                onChange={(event) => setTarget(event.target.value)} /> :
              <ResourcePicker key={scope} id="target-picker" label={scope === 'repo' ? 'Repository' : 'Organization'}
                kind={scope === 'repo' ? 'repositories' : 'organizations'} resources={choices} loading={discovering}
                value={target} onChange={setTarget} />}
          </div>
          </div>
          <div className="toolbar">
            <Button size="md" disabled={!target.trim()} type="submit">List {resource}</Button>
            {scope !== 'enterprise' && <Button size="md" kind="ghost" onClick={() => { setManual(!manual); setTarget(''); setTargetError(''); }}>
              {manual ? 'Search my resources' : 'Enter target manually'}
            </Button>}
          </div>
        </form>
      )}
      {discoveryFailure && !manual && scope !== 'enterprise' && <InlineNotification kind="warning" lowContrast hideCloseButton
        title="Your resources couldn’t be listed" subtitle="GitHub didn’t return them for this account. Choose Enter target manually to continue." />}
      {status === 'idle' && requiresTarget && <EmptyState title="Choose a target">
        <p>Pick a scope and a target above, then choose List {resource}.</p>
      </EmptyState>}
      <ErrorNotice error={error} title={'Couldn’t list ' + resource} />
      {status === 'loading' && <InlineLoading description="Retrieving GitHub inventory…" />}
      {status === 'error' && <div><Button size="md" kind="tertiary" onClick={refresh}>Try again</Button></div>}
      {status === 'ready' && (records.length === 0 ? <EmptyState title={'No ' + resource + ' found'}>
        <p>{query.target ? `GitHub returned no ${resource} for ${query.target} on ${host}.` : `This account can’t see any ${resource} on ${host}.`}</p>
        <div><Button size="md" kind="tertiary" onClick={refresh}>Refresh</Button></div>
      </EmptyState> : (
        <DataTable rows={rows} headers={columns[view]} isSortable size="md">
          {({ rows: visible, headers, getHeaderProps, getTableProps, getToolbarProps, onInputChange }) => {
            const lastPage = Math.max(1, Math.ceil(visible.length / pageSize));
            const current = Math.min(page, lastPage);
            return <TableContainer title={query.target ? `${query.target} on ${host}` : `${host} ${resource}`}
              description={view === 'runners' ? `${records.length} runners · ${records.filter(record => record.status === 'online').length} online · ${records.filter(record => record.status === 'offline').length} offline · ${records.filter(record => record.busy).length} busy`
                : `${records.length.toLocaleString()} ${resource}, live from GitHub`}>
              <TableToolbar {...getToolbarProps()} aria-label={resource + ' table toolbar'}>
                <TableToolbarContent>
                  <TableToolbarSearch persistent labelText={'Filter ' + resource} placeholder={'Filter ' + resource}
                    onChange={(event, value) => { if (event && typeof event !== 'string') onInputChange(event as ChangeEvent<HTMLInputElement>, value); setPage(1); }} />
                  <Button kind="ghost" renderIcon={Renew} onClick={refresh}>Refresh</Button>
                </TableToolbarContent>
              </TableToolbar>
              <Table {...getTableProps()} aria-label={resource}>
                <TableHead><TableRow>
                  {headers.map((header) => {
                    const { key, ...props } = getHeaderProps({header});
                    return <TableHeader key={key} {...props}>{header.header}</TableHeader>;
                  })}
                </TableRow></TableHead>
                <TableBody>
                  {visible.length === 0 && <TableRow><TableCell colSpan={headers.length}>No {resource} match the filter.</TableCell></TableRow>}
                  {visible.slice((current - 1) * pageSize, current * pageSize).map((record) => <TableRow key={record.id}>
                    {record.cells.map((cell) => <TableCell key={cell.id}>
                      {view === 'runners' && cell.info.header === 'name' && Number.isSafeInteger(Number(record.id))
                        ? <button type="button" className="link-button" onClick={() => setRunnerID(record.id)}>{cell.value}</button>
                        : view === 'groups' && cell.info.header === 'name'
                          ? <button type="button" className="link-button" onClick={() => setGroup(records.find((item) => String(item.id) === record.id))}>{cell.value}</button>
                          : cell.value}
                    </TableCell>)}
                  </TableRow>)}
                </TableBody>
              </Table>
              {visible.length > 25 && <Pagination page={current} pageSize={pageSize} pageSizes={[25, 50, 100]} totalItems={visible.length}
                onChange={(next) => { setPage(next.page); setPageSize(next.pageSize); }} />}
            </TableContainer>;
          }}
        </DataTable>
      ))}
      {runnerID && <RunnerInspection profile={profile} host={host} scope={query.scope} target={query.target}
        runnerID={runnerID} onClose={(changed) => { setRunnerID(''); if (changed) refresh(); }} />}
      {group && <GroupAccess profile={profile} host={host} scope={query.scope} target={query.target} group={group} onClose={() => setGroup(undefined)} />}
    </section>
  );
}

function GroupAccess({ profile, host, scope, target, group, onClose }: {
  profile: string; host: string; scope: string; target: string; group: InventoryItem; onClose: () => void;
}) {
  const [repository, setRepository] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [feedback, setFeedback] = useState('');
  const selectable = scope === 'org' && group.visibility === 'selected';
  async function change(allowed: boolean) {
    setBusy(true);
    setError('');
    setFeedback('');
    try {
      await api.setGroupRepository(profile, host, target, group.id, repository.trim(), allowed);
      setFeedback(`${repository.trim()} ${allowed ? 'can now use' : 'can no longer use'} ${group.name ?? 'this group'}.`);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }
  return <Dialog passiveModal size="sm" modalHeading={group.name ?? 'Runner group'} modalLabel={target} onRequestClose={onClose}>
    <div className="stack">
      <dl className="details-list">
        <dt>Repository access</dt><dd>{group.visibility === 'all' ? 'All repositories' : group.visibility === 'selected' ? 'Selected repositories' : group.visibility ?? 'Unknown'}</dd>
        <dt>Public repositories</dt><dd>{group.allows_public_repositories ? 'Allowed' : 'Not allowed'}</dd>
      </dl>
      {selectable ? <>
        <TextInput id="group-repository" labelText="Repository (owner/name)" value={repository} onChange={(event) => setRepository(event.target.value)} />
        <div className="toolbar">
          <Button size="sm" disabled={busy || !repository.trim()} onClick={() => void change(true)}>Allow repository</Button>
          <Button size="sm" kind="ghost" disabled={busy || !repository.trim()} onClick={() => void change(false)}>Remove repository</Button>
        </div>
      </> : <p className="description">{scope === 'org' ? 'Repository access can be edited for groups limited to selected repositories.' : 'Enterprise groups are shared with organizations in the enterprise settings on GitHub.'} Move runners into this group from a runner’s details.</p>}
      {busy && <InlineLoading description="Updating the group…" />}
      <ErrorNotice error={error} />
      {feedback && <p role="status" className="feedback">{feedback}</p>}
    </div>
  </Dialog>;
}

function RunnerInspection({profile, host, scope, target, runnerID, onClose}: {
  profile: string; host: string; scope: string; target: string; runnerID: string; onClose: (changed: boolean) => void;
}) {
  const [details, setDetails] = useState<RunnerDetails>();
  const [error, setError] = useState('');
  const [groups, setGroups] = useState<InventoryItem[]>([]);
  const [group, setGroup] = useState('');
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState('');
  useEffect(() => {
    if (scope === 'repo') return;
    let active = true;
    api.inventory(profile, 'groups', scope, target).then((items) => { if (active) setGroups(items); }, () => {});
    return () => { active = false; };
  }, [profile, scope, target]);
  async function act(label: string, operation: () => Promise<void>, close = false) {
    setBusy(true);
    setError('');
    setFeedback('');
    try {
      await operation();
      if (close) { onClose(true); return; }
      setFeedback(label);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    let active = true;
    api.inspectRunner(profile, scope, target, runnerID).then(
      (result) => { if (active) setDetails(result); },
      (failure: unknown) => { if (active) setError(message(failure)); },
    );
    return () => { active = false; };
  }, [profile, scope, target, runnerID]);

  return (
    <Dialog passiveModal size="sm" modalHeading={details?.name ?? 'Runner details'} modalLabel={target} onRequestClose={() => onClose(Boolean(feedback))}>
      <ErrorNotice error={error} title="Couldn’t load runner details" />
      {!details && !error && <InlineLoading description="Retrieving runner details…" />}
      {details && <dl className="details-list">
        <dt>Runner ID</dt><dd>{runnerID}</dd>
        <dt>Operating system</dt><dd>{details.os || 'Unknown'}</dd>
        <dt>GitHub status</dt><dd>{details.status}</dd>
        <dt>Activity</dt><dd>{details.busy ? 'Busy' : details.status === 'online' ? 'Idle' : 'Unavailable'}</dd>
        {details.version && <><dt>Runner version</dt><dd>{details.version}</dd></>}
        {details.ephemeral !== undefined && <><dt>Ephemeral</dt><dd>{details.ephemeral ? 'Yes' : 'No'}</dd></>}
        <dt>Labels</dt><dd>{details.labels.length ? details.labels.map((label) =>
          `${label.name} (${label.type})`).join(', ') : 'None'}</dd>
      </dl>}
      {details && scope !== 'repo' && groups.length > 0 && <div className="form-row">
        <div className="field"><Select id="runner-move-group" labelText="Move to runner group" value={group} onChange={(event) => setGroup(event.target.value)}>
          <SelectItem value="" text="Choose a group" />
          {groups.map((item) => <SelectItem key={item.id} value={String(item.id)} text={item.name ?? String(item.id)} />)}
        </Select></div>
        <div className="toolbar"><Button size="md" kind="tertiary" disabled={busy || !group}
          onClick={() => void act('Moved to ' + (groups.find((item) => String(item.id) === group)?.name ?? 'the group'),
            () => api.setRunnerGroup(profile, host, scope, target, Number(group), Number(runnerID), true))}>Move</Button></div>
      </div>}
      {details && !confirmDelete && <div className="toolbar"><Button size="sm" kind="danger--ghost" disabled={busy} onClick={() => setConfirmDelete(true)}>Delete on GitHub…</Button></div>}
      {details && confirmDelete && <div className="stack">
        <p>Delete {details.name} from GitHub? Use this when its computer is gone. If the runner still runs somewhere, it stops receiving jobs and its local service keeps failing until you remove it there.</p>
        <div className="toolbar">
          <Button size="sm" kind="danger" disabled={busy} onClick={() => void act('Deleted', () => api.deleteRemoteRunner(profile, host, scope, target, runnerID), true)}>Delete runner</Button>
          <Button size="sm" kind="ghost" disabled={busy} onClick={() => setConfirmDelete(false)}>Keep it</Button>
        </div>
      </div>}
      {busy && <InlineLoading description="Updating GitHub…" />}
      {feedback && <p role="status" className="feedback">{feedback}</p>}
    </Dialog>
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
        <Button size="md" disabled={loading} renderIcon={CloudDownload} onClick={() => void fetchArchive(false)}>Download archive</Button>
        <Button size="md" disabled={loading} kind="secondary" onClick={() => void fetchArchive(true)}>Prepare directory</Button>
        {loading && <InlineLoading description="Preparing runner archive…" />}
      </div>
      <p className="description">Preparing a directory extracts the executable files and skips the bundled Node tool symlinks.</p>
      <ErrorNotice error={error} />
      {download && <p role="status" className="feedback">Verified runner {download.version}<br /><code>{download.path}</code></p>}
    </>
  );
}

const root = document.getElementById('root');
// Carbon's keydown focus trap keeps focus inside dialogs instead of letting it leave and pulling it back.
if (root) createRoot(root).render(<FeatureFlags enableFocusWrapWithoutSentinels><App /></FeatureFlags>);
