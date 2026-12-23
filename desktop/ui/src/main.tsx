import { Browser, Events, Window } from '@wailsio/runtime';
import { useEffect, useRef, useState, type ChangeEvent } from 'react';
import { createRoot } from 'react-dom/client';
import {
  Breadcrumb, BreadcrumbItem, Button, DataTable, FeatureFlags, InlineLoading, InlineNotification, MenuButton, MenuItem, MenuItemDivider, MenuItemRadioGroup,
  Pagination, PasswordInput, Select, SelectItem, Table, TableBody, TableCell, TableContainer, TableHead, TableHeader,
  TableRow, TableToolbar, TableToolbarContent, TableToolbarSearch, Tag, TextInput, Theme,
} from '@carbon/react';
import { Add, Cloud, CloudDownload, Dashboard, Renew, Group, GroupObjects, ListBoxes, RepoSourceCode, UserMultiple } from '@carbon/icons-react';
import '@ibm/plex-sans/css/ibm-plex-sans-default.min.css';
import '@ibm/plex-mono/css/ibm-plex-mono-default.min.css';
import './app.scss';
import { BrowserConnection } from './BrowserConnection';
import { AppConnection } from './AppConnection';
import { TokenWizard } from './TokenWizard';
import { Updates } from './Updates';
import { LocalRunners } from './Runners';
import { Operations } from './Operations';
import { accountLabel, api, legacyAccount, migrationGuide } from './backend';
import type { Account, CLISession, InventoryItem, InventoryView, RunnerDetails, View } from './backend';
import { Dialog, EmptyState, ErrorNotice, ResourcePicker, message, returnFocusToHeading, type Resource } from './ui';

// The navigation is grouped by where a change lands: this computer, GitHub, or the app itself.
const items = [
  { id: 'local', group: 'This computer', title: 'Runners', icon: ListBoxes,
    description: 'Runner services installed here: their state, permissions and lifecycle.' },
  { id: 'operations', group: 'This computer', title: 'Operations', icon: Dashboard,
    description: 'Health, adopting runners, toolchains, fleet files, workflows, roles and audit.' },
  { id: 'runners', group: 'GitHub', title: 'Runners on GitHub', icon: Cloud,
    description: 'Runners registered to a repository or organization, as GitHub reports them.' },
  { id: 'repositories', group: 'GitHub', title: 'Repositories', icon: RepoSourceCode,
    description: 'Repositories the current account can see.' },
  { id: 'organizations', group: 'GitHub', title: 'Organizations', icon: Group,
    description: 'Organizations the current account belongs to.' },
  { id: 'groups', group: 'GitHub', title: 'Runner groups', icon: GroupObjects,
    description: 'Organization runner groups and the repositories that may use them.' },
  { id: 'accounts', group: 'Settings', title: 'Accounts', icon: UserMultiple,
    description: 'GitHub credentials this app may use. Tokens and keys stay in the operating system vault.' },
  { id: 'packages', group: 'Settings', title: 'Runner packages', icon: CloudDownload,
    description: 'Official runner packages, verified against their pinned size and SHA-256 digest.' },
  { id: 'updates', group: 'Settings', title: 'Application updates', icon: Renew,
    description: 'Signed releases of this application.' },
] as const;
const groups = ['This computer', 'GitHub', 'Settings'] as const;

// #view, or #local/NAME for one runner's page.
function viewFromHash(): View {
  const id = location.hash.slice(1).split('/')[0];
  return items.find((item) => item.id === id)?.id ?? 'local';
}

function runnerFromHash() {
  if (!location.hash.startsWith('#local/')) return '';
  try {
    return decodeURIComponent(location.hash.slice('#local/'.length));
  } catch {
    return '';
  }
}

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
    navigate('updates');
    requestUpdate((value) => value + 1);
  }
  useEffect(() => Events.On('application:update-check', openUpdates), []);
  const [view, setView] = useState<View>(viewFromHash);
  // Each view is a history entry, so Back and Forward move between views.
  const [runner, setRunner] = useState(runnerFromHash);
  function navigate(next: View, name = '') {
    const hash = '#' + next + (name && '/' + encodeURIComponent(name));
    if (location.hash !== hash) history.pushState(null, '', hash);
    setView(next);
    setRunner(name);
  }
  // Opening or leaving a runner replaces the page, and the control that was pressed is gone.
  const shownRunner = useRef(runner);
  useEffect(() => {
    if (shownRunner.current === runner) return;
    shownRunner.current = runner;
    if (view !== 'local') return;
    document.querySelector('main')?.scrollTo(0, 0);
    document.querySelector<HTMLElement>('main h1')?.focus();
  }, [runner, view]);
  useEffect(() => {
    const restore = () => { setView(viewFromHash()); setRunner(runnerFromHash()); requestAddRunner(undefined); };
    window.addEventListener('popstate', restore);
    return () => window.removeEventListener('popstate', restore);
  }, []);
  const [connectRequest, requestConnect] = useState(0);
  const [version, setVersion] = useState('');
  const [profiles, setProfiles] = useState<Account[]>([]);
  const [profile, setProfile] = useState('');
  const [error, setError] = useState('');
  const [loading, setLoading] = useState(true);
  const [addRunner, requestAddRunner] = useState<'default' | 'token'>();

  async function loadProfiles() {
    setLoading(true);
    setError('');
    try {
      const updated = await api.accounts();
      setProfiles(updated);
      const usable = updated.filter((account) => !legacyAccount(account));
      setProfile((selected) => usable.some((account) => selected === account.id)
        ? selected
        : (usable.find((account) => account.default) ?? (usable.length === 1 ? usable[0] : undefined))?.id ?? '');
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
  const usable = profiles.filter((account) => !legacyAccount(account));
  const switcherLabel = (account: Account) =>
    accountLabel(account) + (usable.filter((other) => other.login === account.login).length > 1 ? ' · ' + account.id.slice(0, 8) : '');
  const page = items.find((item) => item.id === view)!;
  function open(next: View) { navigate(next); requestAddRunner(undefined); }
  const connect = () => { open('accounts'); requestConnect((value) => value + 1); };
  const showAddRunner = (mode: 'default' | 'token') => { open('local'); requestAddRunner(mode); };
  const addWithToken = () => showAddRunner('token');
  return (
    <div className="shell">
      <Theme theme="g100" as="header" className="topbar">
        <span className="app-brand"><img src="/grm.svg" width="24" height="24" alt="" />GitHub Runner Manager</span>
        <div className="topbar-actions">
          {usable.length > 0 && <Select id="profile" className="account-switcher" size="sm" inline labelText="GitHub account" value={profile}
            title={usable.some((account) => account.id === profile) ? switcherLabel(usable.find((account) => account.id === profile)!) : undefined}
            onChange={(event) => setProfile(event.target.value)}>
            {!profile && <SelectItem value="" text="Choose an account" />}
            {usable.map((account) => <SelectItem key={account.id} value={account.id} text={switcherLabel(account)} />)}
          </Select>}
          {updateAvailable && <Button kind="ghost" size="sm" onClick={() => open('updates')}>Update available</Button>}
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
          <p>Independent open-source application for managing GitHub Actions self-hosted runners on github.com repositories and organizations.</p>
          <div><Button size="sm" kind="tertiary" onClick={openUpdates}>Check for updates</Button></div>
        </div>
      </Dialog>}
      <nav className="navigation" aria-label="Workspace">
        {groups.map((group) => <div key={group} className="nav-group" role="group" aria-labelledby={'nav-' + group}>
          <span id={'nav-' + group} className="nav-group__label">{group}</span>
          {items.filter((item) => item.group === group).map(({id, title, icon: Icon}) => (
            <button key={id} type="button" title={title} aria-current={id === view ? 'page' : undefined} onClick={() => open(id)}>
              <Icon size={16} aria-hidden="true" /><span className="nav-label">{title}</span>
            </button>
          ))}
        </div>)}
        <span className="release-channel">{channel}</span>
      </nav>
      <main className="workspace">
        <header className="page-header">
          {runner && <Breadcrumb noTrailingSlash><BreadcrumbItem href="#local">Runners</BreadcrumbItem></Breadcrumb>}
          <h1 tabIndex={-1}>{runner || page.title}</h1>
          {!runner && <p className="description">{page.description}</p>}
          {view === 'runners' && <div className="toolbar">
            <Button size="md" onClick={() => showAddRunner('default')}>Add runner</Button>
          </div>}
        </header>
        <ErrorNotice error={error} title="Local storage unavailable" />
        <div hidden={view !== 'updates'}><Updates current={version} request={updateRequest} onAvailable={setUpdateAvailable} /></div>
        {view === 'updates' ? null : view === 'accounts' ? (
          <Accounts profiles={profiles} current={profile} loading={loading} available={!error} reload={loadProfiles} connectRequest={connectRequest}
            select={(id) => setProfile(id)} addRunner={addWithToken} />
        ) : view === 'packages' ? <Packages />
          : view === 'operations' ? <Operations profiles={usable} profile={profile} />
          : view === 'local' ? <LocalRunners profiles={usable} profile={profile} addRequest={addRunner} connect={connect}
            name={runner} open={(name) => navigate('local', name)} />
          : profile ? <Inventory key={view + ':' + profile} view={view} profile={profile} />
          : <EmptyState title="Choose an account">
            <p>{usable.length ? 'Choose the GitHub account to use in the bar at the top of the window.' : 'Connect a GitHub account in Accounts to see what it can access on GitHub.'}</p>
            {!usable.length && <div className="toolbar">
              <Button size="md" onClick={connect}>Connect GitHub account</Button>
              <Button size="md" kind="tertiary" onClick={addWithToken}>Add runner with a token</Button>
            </div>}
          </EmptyState>}
      </main>
    </div>
  );
}

type AccountAction = { kind: 'connect' | 'add' | 'gh' | 'browser' | 'app' } | { kind: 'rotate' | 'remove' | 'rotate-app'; account: Account };

function ProfileBackup({ reload, disabled, check }: { reload: () => Promise<void>; disabled: boolean; check: () => void }) {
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
    <section className="stack" aria-label="Local account data">
      <div className="toolbar">
        <Button size="md" kind="ghost" disabled={disabled || busy} onClick={() => setMode('create')}>Back up profiles</Button>
        <Button size="md" kind="ghost" disabled={disabled || busy} onClick={() => setMode('restore')}>Restore profiles</Button>
        <Button size="md" kind="ghost" disabled={disabled || busy} onClick={check}>Check local database</Button>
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

const methods: Record<string, string> = { gh: 'GitHub CLI session', app: 'GitHub App', pat: 'Personal access token', device: 'Browser sign-in' };

function Accounts({ profiles, current, loading, available, reload, connectRequest, select, addRunner }: {
  profiles: Account[];
  current: string;
  loading: boolean;
  available: boolean;
  reload: () => Promise<void>;
  connectRequest: number;
  select: (id: string) => void;
  addRunner: () => void;
}) {
  const [action, setAction] = useState<AccountAction>();
  const [token, setToken] = useState('');
  const [tokenError, setTokenError] = useState('');
  const [browserConfigured, setBrowserConfigured] = useState(false);
  useEffect(() => { void api.browserConfigured().then(setBrowserConfigured, () => {}); }, []);
  useEffect(() => { if (connectRequest) setAction({kind: 'connect'}); }, [connectRequest]);
  const [sessions, setSessions] = useState<CLISession[]>();
  const [session, setSession] = useState('');
  const [sessionError, setSessionError] = useState('');
  const [sessionLoading, setSessionLoading] = useState(false);
  const [permissionAccount, setPermissionAccount] = useState<string>();
  const [renaming, setRenaming] = useState<Account>();
  const [displayName, setDisplayName] = useState('');
  const [error, setError] = useState('');
  const [failed, setFailed] = useState<Account>();
  const [feedback, setFeedback] = useState('');
  const [busy, setBusy] = useState(false);
  const [filter, setFilter] = useState('');

  function close() {
    if (busy || sessionLoading) return;
    setToken('');
    setSession('');
    setSessions(undefined);
    setSessionError('');
    setTokenError('');
    setAction(undefined);
  }

  async function loadSessions() {
    setSessionLoading(true);
    setSessions(undefined);
    setSession('');
    setSessionError('');
    try {
      const items = (await api.cliSessions()).filter(item => item.state === 'success');
      setSessions(items);
      if (items.length === 1) setSession(items[0].login);
    } catch (failure) {
      setSessionError(message(failure));
    } finally {
      setSessionLoading(false);
    }
  }

  function choose(kind: 'gh' | 'add' | 'browser' | 'app') {
    setAction({kind});
    if (kind === 'gh') void loadSessions();
  }

  async function perform() {
    // AddAccount and RotateAccount verify the token with GitHub before saving it, so validating first is optional.
    if (!action || busy || (action.kind === 'gh' ? !session : action.kind === 'add' || action.kind === 'rotate' ? !token : action.kind !== 'remove')) return;
    const credential = token;
    setBusy(true);
    setTokenError('');
    setError('');
    setFailed(undefined);
    setFeedback('');
    try {
      switch (action.kind) {
        case 'gh':
        case 'add': {
          const account = action.kind === 'gh' ? await api.connectCLI(session) : await api.add(credential);
          close();
          await reload();
          select(account.id);
          setFeedback('Connected ' + account.login + '. It is now the current account.');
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
      // A rejected token keeps the dialog open with the token, so it can be corrected.
      if (action.kind === 'add' || action.kind === 'rotate') { setTokenError(message(failure)); return; }
      close();
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }

  async function saveProfilePreference(operation: () => Promise<void>, label: string) {
    setBusy(true);
    setError('');
    setFailed(undefined);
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

  async function verifyIdentity(account: Account) {
    setBusy(true);
    setError('');
    setFailed(undefined);
    setFeedback('');
    try {
      setFeedback('Authenticated as ' + (await api.verify(account.id)).login);
    } catch (failure) {
      setError(message(failure));
      setFailed(account);
    } finally {
      setBusy(false);
    }
  }

  async function checkDatabase() {
    setBusy(true);
    setError('');
    setFailed(undefined);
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

  const reconnect = (account: Account) => setAction(account.method === 'app' ? {kind: 'rotate-app', account}
    : account.method === 'gh' ? {kind: 'connect'} : account.method === 'device' ? {kind: 'browser'} : {kind: 'rotate', account});
  const verb = action?.kind === 'gh' ? 'Connect GitHub CLI account' : action?.kind === 'rotate' ? 'Replace token'
    : action?.kind === 'remove' ? 'Remove account' : 'Connect account';
  const shown = profiles.filter((account) => (account.login + ' ' + (account.display_name ?? '')).toLowerCase().includes(filter.trim().toLowerCase()));

  return (
    <>
      <div className="toolbar">
        <Button size="md" renderIcon={Add} disabled={loading || busy || !available} onClick={() => setAction({kind: 'connect'})}>Connect GitHub account</Button>
        <Button size="md" kind="tertiary" onClick={addRunner}>Add runner with a token</Button>
        <Button size="md" kind="ghost" renderIcon={Renew} disabled={loading || busy} onClick={() => void reload()}>Refresh</Button>
        {(loading || busy) && <InlineLoading description="Updating account information…" />}
      </div>
      <ErrorNotice error={error} />
      {failed && !legacyAccount(failed) && <div className="toolbar">
        <Button size="sm" kind="tertiary" onClick={() => reconnect(failed)}>
          {failed.method === 'app' ? 'Replace the App key' : failed.method === 'gh' ? 'Connect again with GitHub CLI' : failed.method === 'device' ? 'Sign in again' : 'Replace token'}
        </Button>
        {failed.method === 'gh' && <span className="cell-detail">If the GitHub CLI session expired, run <code>gh auth refresh</code> first.</span>}
      </div>}
      {feedback && <p role="status" className="feedback">{feedback}</p>}
      {available && !profiles.length && !loading ? <EmptyState title="No GitHub accounts are connected.">
        <p>Connect an account to list the repositories, organizations and runners it can see, and to register runners without copying tokens.</p>
        <p>No account? Add a runner with a one-hour registration token copied from the repository or organization settings on GitHub. Nothing is saved.</p>
        <div className="toolbar">
          <Button size="md" onClick={() => setAction({kind: 'connect'})}>Connect GitHub account</Button>
          <Button size="md" kind="tertiary" onClick={addRunner}>Add runner with a token</Button>
        </div>
      </EmptyState> : (available && profiles.length > 0 && (
        <TableContainer title="Saved accounts" description={`${profiles.length} saved · the current account is used for every GitHub action`}>
          <TableToolbar aria-label="accounts table toolbar">
            <TableToolbarContent>
              <TableToolbarSearch persistent labelText="Search accounts" placeholder="Search accounts" onChange={(_, value) => setFilter(value ?? '')} />
            </TableToolbarContent>
          </TableToolbar>
          <Table size="md">
            <TableHead><TableRow><TableHeader>Account</TableHeader><TableHeader>Sign-in method</TableHeader><TableHeader>Status</TableHeader><TableHeader>Actions</TableHeader></TableRow></TableHead>
            <TableBody>
              {shown.length === 0 && <TableRow><TableCell colSpan={4}>No accounts match the search.</TableCell></TableRow>}
              {shown.map((account) => {
                const legacy = legacyAccount(account);
                return <TableRow key={account.id}>
                  <TableCell>{account.display_name ? <><strong>{account.display_name}</strong><span className="cell-detail">{account.login}</span></> : <strong>{account.login}</strong>}
                    {legacy && <span className="cell-detail cell-detail--warning">{account.host}: GitHub Enterprise hosts aren’t supported any more. The profile is kept so you can export it or remove it.</span>}</TableCell>
                  <TableCell>{methods[account.method ?? 'pat'] ?? account.method}</TableCell>
                  <TableCell><div className="tags">
                    {legacy ? <Tag size="sm" type="red">Unsupported host</Tag> : account.id === current && <Tag size="sm" type="blue">Current</Tag>}
                    {account.default && <Tag size="sm" type="gray">Default</Tag>}
                  </div></TableCell>
                  <TableCell className="actions-cell">
                    <div className="toolbar" role="group" aria-label={'Actions for ' + account.login}>
                      {!legacy && <Button size="sm" kind="ghost" disabled={busy || account.id === current} onClick={() => { select(account.id); setFeedback(account.login + ' is now the current account.'); }}>Use</Button>}
                      <MenuButton label="Actions" kind="ghost" size="sm" menuAlignment="top-end" disabled={busy}>
                        {legacy ? <MenuItem label="Migration guide" onClick={() => void Browser.OpenURL(migrationGuide)} /> : <>
                          <MenuItem label="Verify identity" onClick={() => void verifyIdentity(account)} />
                          <MenuItem label="Check access" onClick={() => setPermissionAccount(account.id)} />
                          {account.method === 'app' ? <MenuItem label="Replace key" onClick={() => setAction({kind: 'rotate-app', account})} />
                            : account.method !== 'gh' && <MenuItem label="Replace token" onClick={() => setAction({kind: 'rotate', account})} />}
                          <MenuItem label="Rename" onClick={() => { setDisplayName(account.display_name ?? ''); setRenaming(account); }} />
                          <MenuItem label={account.default ? 'Clear default' : 'Set as default'} onClick={() => void saveProfilePreference(
                            () => api.setDefault(account.default ? '' : account.id), account.default ? 'Default account cleared' : 'Default account updated')} />
                        </>}
                        <MenuItemDivider />
                        <MenuItem kind="danger" label="Remove" onClick={() => setAction({kind: 'remove', account})} />
                      </MenuButton>
                    </div>
                  </TableCell>
                </TableRow>;
              })}
            </TableBody>
          </Table>
        </TableContainer>
      ))}
      <h2 className="section-heading">Local account data</h2>
      <p className="description">Profiles live in an encrypted local database whose key is in the operating system vault. Backups hold account identifiers and logins, never tokens.</p>
      <ProfileBackup reload={reload} disabled={loading || busy || !available} check={() => void checkDatabase()} />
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
      {action?.kind === 'connect' && <Dialog passiveModal hasScrollingContent modalHeading="Connect GitHub account" onRequestClose={close}>
        <div className="stack">
          <p>Choose how this app signs in to github.com. Each method can list repositories, organizations and runners; registering and removing runners needs administrator access to them.</p>
          <div className="choices">
            {browserConfigured && <button type="button" className="choice" onClick={() => choose('browser')}>
              <strong>Sign in with GitHub in your browser</strong>
              <span>Approve a one-time code on github.com. Reads organizations; private repositories only if you ask for them. Nothing to copy.</span>
            </button>}
            <button type="button" className="choice" onClick={() => choose('gh')}>
              <strong>Use a GitHub CLI session</strong>
              <span>Reuses an account you signed in to with <code>gh auth login</code>. GitHub CLI keeps the token; this app asks it each time.</span>
            </button>
            <button type="button" className="choice" onClick={() => choose('add')}>
              <strong>Use a personal access token</strong>
              <span>Fine-grained is recommended: Administration on repositories, or Self-hosted runners on an organization. Stored in the operating system vault.</span>
            </button>
            <button type="button" className="choice" onClick={() => choose('app')}>
              <strong>Use a GitHub App</strong>
              <span>Short-lived installation tokens from the App’s private key. Suited to shared or automated use.</span>
            </button>
          </div>
          <p className="helper">To add a runner without any account, close this and choose Add runner with a token.</p>
        </div>
      </Dialog>}
      {action?.kind === 'browser' && <Dialog passiveModal hasScrollingContent modalHeading="Sign in with GitHub" onRequestClose={close}>
        <BrowserConnection onConnected={async (account) => { close(); await reload(); select(account.id); }} />
      </Dialog>}
      {(action?.kind === 'app' || action?.kind === 'rotate-app') && <Dialog passiveModal hasScrollingContent
        modalHeading={action.kind === 'rotate-app' ? 'Replace the key of ' + action.account.login : 'Connect a GitHub App'} onRequestClose={close}>
        <AppConnection rotate={action.kind === 'rotate-app' ? action.account : undefined} onConnected={async (account) => {
          close(); await reload();
          if (account) select(account.id); else setFeedback('Replaced the GitHub App key');
        }} />
      </Dialog>}
      {action && (action.kind === 'gh' || action.kind === 'add' || action.kind === 'rotate' || action.kind === 'remove') && <Dialog key={action.kind} hasScrollingContent
        size={action.kind === 'remove' ? 'sm' : undefined}
        danger={action.kind === 'remove'}
        modalHeading={verb}
        modalLabel={action.kind === 'rotate' || action.kind === 'remove' ? action.account.login : undefined}
        primaryButtonText={verb}
        secondaryButtonText="Cancel"
        primaryButtonDisabled={busy || (action.kind === 'gh' ? !session : action.kind !== 'remove' && !token)}
        onRequestClose={close}
        onRequestSubmit={() => void perform()}
      >
        {action.kind === 'remove' ? <div className="stack">
          <p>Removes the profile and its stored credential from this computer.</p>
          <ul className="plain-list">
            <li>Runners on this computer and on GitHub keep running.</li>
            <li>GitHub CLI sessions and GitHub Apps stay as they are.</li>
            <li>A personal access token stays valid on GitHub until you revoke it there.</li>
          </ul>
        </div>
          : action.kind === 'gh' ? <div className="stack">
            <p>Accounts signed in to GitHub CLI on github.com. The app asks GitHub CLI for a token whenever it needs one and never stores it.</p>
            <div><Button size="sm" kind="ghost" renderIcon={Renew} disabled={sessionLoading || busy} onClick={() => void loadSessions()}>Refresh GitHub CLI sessions</Button></div>
            {sessionLoading && <InlineLoading description="Finding authenticated GitHub CLI accounts…" />}
            <ErrorNotice error={sessionError} />
            {sessions && sessions.length > 0 && <Select id="gh-session" labelText="GitHub CLI account"
              value={session} disabled={busy} onChange={(event) => setSession(event.target.value)}>
              <SelectItem value="" text="Select an account" />
              {sessions.map(item => <SelectItem key={item.login} value={item.login} text={item.login} />)}
            </Select>}
            {sessions && !sessions.length && <p>No signed-in account was found. Open Terminal and run <code>gh auth login</code>, then refresh. You can also go back and use a personal access token.</p>}
          </div> : <>
            <ErrorNotice error={tokenError} title="GitHub didn’t accept the token" />
            <TokenWizard token={token} onToken={(value) => { setTokenError(''); setToken(value); }} />
          </>}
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

function Inventory({ view, profile }: { view: InventoryView; profile: string }) {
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
    if (!requiresTarget || manual) return;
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
  const scopeTarget = scope === 'repo' ? 'Owner/repository' : 'Organization login';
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
              if (url.protocol !== 'https:' || url.host !== 'github.com' || url.username || url.password || url.search || url.hash) throw new Error();
              name = url.pathname.replace(/^\//, '').replace(/\/$/, '');
            } catch {
              setTargetError('Enter an HTTPS repository URL on github.com, or use owner/repository.');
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
            </Select>
          </div>
          <div className="field">
            {manual ?
              <TextInput id="target" labelText={scopeTarget} value={target} required
                helperText={scope === 'repo' ? 'Paste a repository URL or enter owner/repository.' : 'Enter the organization login.'}
                invalid={Boolean(targetError)} invalidText={targetError}
                onChange={(event) => setTarget(event.target.value)} /> :
              <ResourcePicker key={scope} id="target-picker" label={scope === 'repo' ? 'Repository' : 'Organization'}
                kind={scope === 'repo' ? 'repositories' : 'organizations'} resources={choices} loading={discovering}
                value={target} onChange={setTarget} />}
          </div>
          </div>
          <div className="toolbar">
            <Button size="md" disabled={!target.trim()} type="submit">List {resource}</Button>
            <Button size="md" kind="ghost" onClick={() => { setManual(!manual); setTarget(''); setTargetError(''); }}>
              {manual ? 'Search my resources' : 'Enter target manually'}
            </Button>
          </div>
        </form>
      )}
      {discoveryFailure && !manual && <InlineNotification kind="warning" lowContrast hideCloseButton
        title="Your resources couldn’t be listed" subtitle="GitHub didn’t return them for this account. Choose Enter target manually to continue." />}
      {status === 'idle' && requiresTarget && <EmptyState title="Choose a target">
        <p>Pick a scope and a target above, then choose List {resource}.</p>
      </EmptyState>}
      <ErrorNotice error={error} title={'Couldn’t list ' + resource} />
      {status === 'loading' && <InlineLoading description="Retrieving GitHub inventory…" />}
      {status === 'error' && <div><Button size="md" kind="tertiary" onClick={refresh}>Try again</Button></div>}
      {status === 'ready' && (records.length === 0 ? <EmptyState title={'No ' + resource + ' found'}>
        <p>{query.target ? `GitHub returned no ${resource} for ${query.target}.` : `This account can’t see any ${resource}.`}{view === 'runners' && ' Add one from Runners on this computer.'}</p>
        <div><Button size="md" kind="tertiary" onClick={refresh}>Refresh</Button></div>
      </EmptyState> : (
        <DataTable rows={rows} headers={columns[view]} isSortable size="md">
          {({ rows: visible, headers, getHeaderProps, getTableProps, getToolbarProps, onInputChange }) => {
            const lastPage = Math.max(1, Math.ceil(visible.length / pageSize));
            const current = Math.min(page, lastPage);
            return <TableContainer title={query.target ? query.target : 'Your ' + resource}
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
                    {record.cells.map((cell) => <TableCell key={cell.id} className={cell.info.header === 'name' || cell.info.header === 'labels' ? undefined : 'short-cell'}>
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
      {runnerID && <RunnerInspection profile={profile} scope={query.scope} target={query.target}
        runnerID={runnerID} onClose={(changed) => { setRunnerID(''); if (changed) refresh(); }} />}
      {group && <GroupAccess profile={profile} scope={query.scope} target={query.target} group={group} onClose={() => setGroup(undefined)} />}
    </section>
  );
}

function GroupAccess({ profile, scope, target, group, onClose }: {
  profile: string; scope: string; target: string; group: InventoryItem; onClose: () => void;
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
      await api.setGroupRepository(profile, target, group.id, repository.trim(), allowed);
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
      </> : <p className="description">Repository access can be edited for groups limited to selected repositories. Move runners into this group from a runner’s details.</p>}
      {busy && <InlineLoading description="Updating the group…" />}
      <ErrorNotice error={error} />
      {feedback && <p role="status" className="feedback">{feedback}</p>}
    </div>
  </Dialog>;
}

function RunnerInspection({profile, scope, target, runnerID, onClose}: {
  profile: string; scope: string; target: string; runnerID: string; onClose: (changed: boolean) => void;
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
            () => api.setRunnerGroup(profile, scope, target, Number(group), Number(runnerID), true))}>Move</Button></div>
      </div>}
      {details && !confirmDelete && <div className="toolbar"><Button size="sm" kind="danger--ghost" disabled={busy} onClick={() => setConfirmDelete(true)}>Delete on GitHub…</Button></div>}
      {details && confirmDelete && <div className="stack">
        {/* One text node: macOS and Windows accessibility split interpolated text into pieces. */}
        <p>{`Delete ${details.name} (runner ID ${runnerID}) from ${scope === 'org' ? 'organization' : 'repository'} ${target} on GitHub? This only unregisters it: nothing changes on the computer that runs it.`}</p>
        <ul className="plain-list">
          <li>GitHub stops sending it jobs at once; a running job is cancelled.</li>
          <li>Its service, user and files stay; the service keeps failing until it is removed there. For a runner on this computer, use Remove in Runners on this computer instead.</li>
        </ul>
        <div className="toolbar">
          <Button size="sm" kind="danger" disabled={busy} onClick={() => void act('Deleted', () => api.deleteRemoteRunner(profile, scope, target, runnerID), true)}>Delete runner</Button>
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
      <p className="description">Download the official runner package for this machine.</p>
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
