import { Browser, Events } from '@wailsio/runtime';
import { useEffect, useRef, useState } from 'react';
import {
  Button, Checkbox, InlineLoading, InlineNotification, MenuButton, MenuItem, MenuItemDivider, Pagination, PasswordInput, RadioButton,
  RadioButtonGroup, Select, SelectItem, Tab, TabList, TabPanel, TabPanels, Table, TableBody, TableCell, TableContainer, TableHead, TableHeader,
  TableRow, TableSelectAll, TableSelectRow, TableToolbar, TableToolbarContent, TableToolbarSearch, Tabs, Tag, TextInput,
} from '@carbon/react';
import { Add, Renew } from '@carbon/icons-react';
import { accountLabel, api, legacyTarget, migrationGuide } from './backend';
import type {
  Account, FolderGrant, Job, LocalRunner, RemoveOptions, ReviewItem, RunnerDefaults, RunnerPlan, RunnerRequest, RunnerTarget, SetupStep, TargetInfo,
  ToolState,
} from './backend';
import { Dialog, EmptyState, ErrorNotice, ResourcePicker, message, type Resource } from './ui';

const stepTitles: Record<string, string> = {
  user: 'Operating-system user', directories: 'Runner and work folders', package: 'Verified runner package',
  dependencies: 'Runner libraries', folders: 'Extra folder access', docker: 'Docker access', register: 'GitHub registration',
  service: 'Service', verify: 'Checks as the runner user',
  'remove: stop service': 'Stop and uninstall the service', 'remove: unregister': 'Remove from GitHub',
  'remove: docker access': 'Revoke Docker access', 'remove: folder access': 'Revoke folder access',
  'remove: runner files': 'Delete runner files', 'remove: workspace': 'Work folder', 'remove: user': 'Runner user',
};
const statusText: Record<SetupStep['status'], string> = {
  pending: 'Waiting', running: 'In progress', done: 'Done', failed: 'Failed', cancelled: 'Stopped', skipped: 'Skipped',
};
const statusTag: Record<SetupStep['status'], 'gray' | 'blue' | 'green' | 'red' | 'magenta' | 'cool-gray'> = {
  pending: 'gray', running: 'blue', done: 'green', failed: 'red', cancelled: 'magenta', skipped: 'cool-gray',
};

const tokenKinds = <ul className="plain-list">
  <li><strong>Registration token</strong>: lets one runner join this repository or organization for one hour. It can’t read code or change settings. Copy it from the runner settings page on GitHub.</li>
  <li><strong>Removal token</strong>: only removes runners from the same place, also for one hour.</li>
  <li><strong>Saved account</strong>: requests those tokens for you and can also change labels, groups and remove runners on GitHub. It needs administrator-level runner permission.</li>
</ul>;

// The GitHub page where a runner's registration or removal token is copied.
export function settingsURL(target: RunnerTarget) {
  return 'https://github.com/' + (target.scope === 'org' ? 'organizations/' + target.name : target.name) + '/settings/actions/runners';
}

// Follows runner:progress events for one runner while an operation runs.
export function useProgress(runner: string) {
  const [steps, setSteps] = useState<SetupStep[]>([]);
  useEffect(() => Events.On('runner:progress', (event: {data: {runner: string; step: SetupStep}}) => {
    if (event.data?.runner !== runner) return;
    setSteps((current) => {
      const index = current.findIndex((step) => step.name === event.data.step.name);
      return index < 0 ? [...current, event.data.step] : current.map((step, i) => i === index ? event.data.step : step);
    });
  }), [runner]);
  return [steps, setSteps] as const;
}

export function StepList({ steps, label }: { steps: SetupStep[]; label: string }) {
  return <ol className="step-list" aria-label={label} aria-live="polite">
    {steps.map((step) => <li key={step.name}>
      <Tag size="sm" type={statusTag[step.status]}>{statusText[step.status]}</Tag>
      <span><strong>{stepTitles[step.name] ?? step.name}</strong>{step.detail && <span className="step-detail">{step.detail}</span>}</span>
    </li>)}
  </ol>;
}

type Wizard = 'target' | 'runner' | 'user' | 'access' | 'review' | 'progress';
const wizardSteps: Wizard[] = ['target', 'runner', 'user', 'access', 'review'];
const wizardTitles: Record<Wizard, string> = {
  target: 'Target and credential', runner: 'Runner settings', user: 'Operating-system user and work folder',
  access: 'Folders, Docker and network', review: 'Review changes', progress: 'Setting up',
};

// initial resumes an unfinished setup with its saved settings; retry needs the same settings.
export function AddRunner({ profiles, activeAccount = '', mode, initial, onClose }: {
  profiles: Account[]; activeAccount?: string; mode?: 'default' | 'token'; initial?: RunnerRequest; onClose: (changed: boolean) => void;
}) {
  const [page, setPage] = useState<Wizard>('target');
  const [defaults, setDefaults] = useState<RunnerDefaults>();
  const [credential, setCredential] = useState<'token' | 'account'>(mode === 'token' || !profiles.length ? 'token' : 'account');
  const [chosen, setAccount] = useState(activeAccount);
  // Accounts can arrive after the dialog opens: until one is chosen, use the default.
  const account = profiles.some((item) => item.id === chosen) ? chosen : profiles.find((item) => item.default)?.id ?? profiles[0]?.id ?? '';
  const initialURL = initial && !legacyTarget(initial.target) ? 'https://github.com/' + initial.target.name : '';
  const [url, setURL] = useState(initialURL);
  const [info, setInfo] = useState<TargetInfo>();
  const [choices, setChoices] = useState<Resource[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [name, setName] = useState(initial?.name ?? '');
  const [labels, setLabels] = useState(initial?.labels?.join(', ') ?? '');
  const [group, setGroup] = useState(initial?.group ?? '');
  const [groups, setGroups] = useState<string[]>();
  const [jit, setJit] = useState(initial?.jit ?? false);
  const [ephemeral, setEphemeral] = useState(initial?.ephemeral ?? false);
  const [disableUpdate, setDisableUpdate] = useState(initial?.disable_update ?? false);
  const [startAtBoot, setStartAtBoot] = useState(initial?.start_at_boot ?? true);
  const [existing, setExisting] = useState(initial ? !initial.create_user : false);
  const [user, setUser] = useState(initial?.user ?? '');
  const [workspace, setWorkspace] = useState(initial?.workspace ?? '');
  // Once a folder is given, keep its field even when cleared, so it can't vanish mid-edit.
  const [folderGiven, setFolderGiven] = useState(Boolean(initial?.workspace));
  const [folders, setFolders] = useState<FolderGrant[]>(initial?.folders ?? []);
  const [profile, setProfile] = useState<'restricted' | 'standard'>(initial?.profile === 'standard' ? 'standard' : 'restricted');
  const [docker, setDocker] = useState<'none' | 'rootless' | 'rootful'>(initial?.docker ? (initial.docker_rootful ? 'rootful' : 'rootless') : 'none');
  const [outbound, setOutbound] = useState(initial?.outbound === 'web');
  const [plan, setPlan] = useState<RunnerPlan>();
  const [token, setToken] = useState('');
  const [error, setError] = useState('');
  const [working, setWorking] = useState(false);
  const [result, setResult] = useState<'done' | 'failed' | 'cancelled'>();
  const call = useRef<{cancel: () => void} | undefined>(undefined);
  const runnerName = name.trim() || defaults?.name || '';
  const [steps, setSteps] = useProgress(runnerName);

  useEffect(() => { void api.runnerDefaults().then(setDefaults, (failure) => setError(message(failure))); }, []);
  useEffect(() => {
    if (credential !== 'account' || !account) return;
    let current = true;
    setDiscovering(true);
    void Promise.all([api.inventory(account, 'repositories', '', ''), api.inventory(account, 'organizations', '', '')]).then(
      ([repos, orgs]) => {
        if (!current) return;
        setChoices([...orgs.flatMap((org) => org.login ? [{ name: org.login }] : []),
          ...repos.flatMap((repo) => repo.full_name ? [{ name: repo.full_name, private: Boolean(repo.private) }] : [])]);
      },
      () => { if (current) setChoices([]); },
    ).finally(() => { if (current) setDiscovering(false); });
    return () => { current = false; };
  }, [credential, account]);
  useEffect(() => {
    if (credential !== 'account' || !account || !info || info.target.scope === 'repo') { setGroups(undefined); return; }
    let current = true;
    api.inventory(account, 'groups', info.target.scope, info.target.name).then(
      (items) => { if (current) setGroups(items.flatMap((item) => item.name ? [item.name] : [])); },
      () => { if (current) setGroups(undefined); },
    );
    return () => { current = false; };
  }, [credential, account, info]);

  function request(): RunnerRequest | undefined {
    if (!info) return undefined;
    return {
      target: info.target, name: runnerName, labels: labels.split(',').map((label) => label.trim()).filter(Boolean),
      group: info.target.scope === 'repo' ? '' : group.trim(), ephemeral: !jit && ephemeral, jit, disable_update: disableUpdate,
      user: user.trim() || (existing ? '' : info.default_user ?? ''), create_user: !existing,
      workspace: workspace.trim(), folders: folders.filter((folder) => folder.path.trim()), start_at_boot: !jit && startAtBoot,
      profile, docker: docker !== 'none', docker_rootful: docker === 'rootful', outbound: outbound ? 'web' : '',
    };
  }

  async function next() {
    setError('');
    try {
      if (page === 'target') {
        setInfo(await api.parseRunnerTarget(url, runnerName));
        setPage('runner');
      } else if (page === 'runner') {
        setInfo(await api.parseRunnerTarget(url, runnerName));
        setPage('user');
      } else if (page === 'user') {
        setPage('access');
      } else if (page === 'access') {
        const value = request();
        if (!value) return;
        setPlan(undefined);
        setWorking(true);
        setPlan(await api.previewRunner(value, credential === 'account' ? account : ''));
        setPage('review');
      }
    } catch (failure) {
      setError(message(failure));
    } finally {
      setWorking(false);
    }
  }

  async function apply() {
    const value = request();
    if (!value || working) return;
    const secret = credential === 'token' ? token : ''; // an account requests its own token
    setToken('');
    setPage('progress');
    setSteps([]);
    setResult(undefined);
    setError('');
    setWorking(true);
    const pending = api.addRunner(value, credential === 'account' ? account : '', secret);
    call.current = pending;
    try {
      await pending;
      setResult('done');
    } catch (failure) {
      const text = message(failure);
      setResult(/cancel/i.test(text) ? 'cancelled' : 'failed');
      setError(text);
    } finally {
      call.current = undefined;
      setWorking(false);
    }
  }

  const index = wizardSteps.indexOf(page);
  const registered = steps.some((step) => step.name === 'register' && step.status === 'done');
  const needsToken = credential === 'token' && !registered && !jit;
  // A JIT runner registers through an account for every job, so it can't continue with a pasted token.
  const canContinue = page === 'target' ? Boolean(url.trim()) && (credential === 'token' ? !jit : Boolean(account))
    : page === 'review' ? Boolean(plan) && (!needsToken || Boolean(token.trim())) : true;
  const primary = page === 'review' ? 'Set up runner' : page === 'progress'
    ? (working ? 'Stop after this step' : result === 'done' ? 'Done' : 'Retry') : 'Next';

  function submit() {
    if (page === 'progress') {
      if (working) call.current?.cancel();
      else if (result === 'done') onClose(true);
      else setPage('review');
      return;
    }
    if (page === 'review') void apply(); else void next();
  }

  return <Dialog hasScrollingContent modalHeading={'Add runner · ' + wizardTitles[page]}
    modalLabel={page === 'progress' ? runnerName : `Step ${index + 1} of ${wizardSteps.length}`}
    primaryButtonText={primary} primaryButtonDisabled={(working && page !== 'progress') || !canContinue}
    secondaryButtonText={page === 'progress' ? (working ? '' : 'Close') : index > 0 ? 'Back' : 'Cancel'}
    onSecondarySubmit={() => {
      if (page === 'progress') { if (!working) onClose(result === 'done' || steps.length > 0); return; }
      if (index > 0) { setError(''); setPage(wizardSteps[index - 1]); } else onClose(false);
    }}
    onRequestClose={() => { if (!working) onClose(page === 'progress' && steps.length > 0); }}
    onRequestSubmit={submit}>
    <div className="stack">
      {defaults && !defaults.supported && <InlineNotification kind="warning" lowContrast hideCloseButton title="Not available on this computer" subtitle={defaults.reason} />}
      {page === 'target' && <>
        <RadioButtonGroup legendText="Credential" name="credential" valueSelected={credential} orientation="vertical"
          onChange={(value) => { setCredential(value as 'token' | 'account'); if (value === 'token' && !initial) setJit(false); }}>
          <RadioButton id="credential-account" value="account" labelText="Use a saved account" disabled={!profiles.length}
            data-modal-primary-focus={credential === 'account' || undefined} />
          <RadioButton id="credential-token" value="token" labelText="Paste a registration token from GitHub (no account needed)" />
        </RadioButtonGroup>
        {jit && credential === 'token' && <InlineNotification kind="info" lowContrast hideCloseButton title="This is a just-in-time runner"
          subtitle="It registers through a saved account for every job. Connect or choose an account to continue." />}
        {credential === 'account' && <Select id="runner-account" labelText="Account" value={account} onChange={(event) => setAccount(event.target.value)}>
          {profiles.map((item) => <SelectItem key={item.id} value={item.id} text={accountLabel(item) + (item.default ? ' · default' : '')} />)}
        </Select>}
        {credential === 'account' && <ResourcePicker id="runner-target-picker" label="Choose a repository or organization"
          kind="repositories and organizations" resources={choices} loading={discovering}
          value={choices.some((choice) => url === `https://github.com/${choice.name}`) ? url.replace('https://github.com/', '') : ''}
          onChange={(value) => { if (value) setURL(`https://github.com/${value}`); }} />}
        <TextInput id="runner-url" labelText="Repository or organization URL" value={url} placeholder="https://github.com/OWNER/REPO"
          helperText="Or enter it here: https://github.com/OWNER/REPO for a repository, https://github.com/ORG for an organization."
          onChange={(event) => setURL(event.target.value)} data-modal-primary-focus={credential === 'token' || undefined} />
        {credential === 'account' && <p className="helper">The account needs administrator access to the target: Administration (write) on a repository, or Self-hosted runners (write) on an organization.</p>}
        {tokenKinds}
      </>}
      {page === 'runner' && info && <>
        <TextInput id="runner-name" labelText="Runner name" value={name} placeholder={defaults?.name}
          helperText="Letters, digits, dot, dash or underscore. GitHub shows this name." onChange={(event) => setName(event.target.value)} data-modal-primary-focus />
        <TextInput id="runner-labels" labelText="Extra labels (optional)" value={labels} placeholder="gpu, build"
          helperText="Comma separated. The built-in labels self-hosted, operating system and architecture are always kept." onChange={(event) => setLabels(event.target.value)} />
        {info.target.scope !== 'repo' && (groups ? <Select id="runner-group" labelText="Runner group" value={group} onChange={(event) => setGroup(event.target.value)}>
          <SelectItem value="" text="Default group" />
          {groups.map((item) => <SelectItem key={item} value={item} text={item} />)}
        </Select> : <TextInput id="runner-group" labelText="Runner group (optional)" value={group} helperText="Leave empty for the default group."
          onChange={(event) => setGroup(event.target.value)} />)}
        <fieldset className="stack-tight"><legend className="cds--label">Behavior</legend>
          <Checkbox id="runner-boot" labelText="Start when the computer starts" checked={!jit && startAtBoot} disabled={jit} onChange={(_, { checked }) => setStartAtBoot(checked)} />
          <Checkbox id="runner-ephemeral" labelText="Ephemeral: take one job, then unregister" checked={!jit && ephemeral} disabled={jit} onChange={(_, { checked }) => setEphemeral(checked)} />
          <Checkbox id="runner-update" labelText="Turn off the runner’s automatic updates" checked={disableUpdate} onChange={(_, { checked }) => setDisableUpdate(checked)}
            helperText={disableUpdate ? 'GitHub only sends jobs to runners within its supported versions; use Change runner version from the runner’s Actions menu to update it.' : undefined} />
        </fieldset>
        {(credential === 'account' || jit) && <Checkbox id="runner-jit" labelText="Use just-in-time registration"
          checked={jit} disabled={Boolean(initial)} onChange={(_, { checked }) => setJit(checked)} />}
        {jit && <p className="description">After setup, use Operations → Runners to serve jobs. GitHub issues a fresh registration for each job.</p>}
      </>}
      {page === 'user' && info && <>
        <RadioButtonGroup legendText="Profile" name="runner-profile" valueSelected={profile} orientation="vertical"
          onChange={(value) => { setProfile(value as 'restricted' | 'standard'); if (value === 'restricted' && docker === 'rootful') setDocker('none'); }}>
          <RadioButton id="runner-profile-restricted" value="restricted" labelText="Restricted service user (recommended): no login, SSH, SFTP or sudo; sandboxed service; rootless Docker only" />
          <RadioButton id="runner-profile-standard" value="standard" labelText="Standard: no SSH denial or service sandbox; allows rootful Docker" />
        </RadioButtonGroup>
        <p className="helper">{profile === 'restricted'
          ? 'Inbound: the runner user can’t sign in, and SSH and SFTP logins as it are refused. This is separate from the optional outbound port limit on the next page.'
          : 'Inbound logins as the runner user follow this computer’s normal rules.'}{defaults?.os === 'darwin' ? ' On macOS the service runs as the user without a separate sandbox.' : ''}</p>
        <RadioButtonGroup legendText="Run jobs as" name="runner-user" valueSelected={existing ? 'existing' : 'new'} orientation="vertical"
          onChange={(value) => { setExisting(value === 'existing'); setUser(''); }}>
          <RadioButton id="runner-user-new" value="new" labelText="A new dedicated user (recommended)" />
          <RadioButton id="runner-user-existing" value="existing" labelText="An existing user: checked first for administrator rights, a login shell, a password and sudo rules" />
        </RadioButtonGroup>
        {existing && <p className="description">Runners that share a user share its folder access, Docker access and login and outbound policies. Removing one of them keeps the user and that access until the last runner using it is removed. Use separate users for different policies, and separate virtual machines for jobs that must be isolated from each other.</p>}
        <TextInput id="runner-user-name" labelText={existing ? 'Existing user name' : 'New user name'} value={user}
          placeholder={existing ? '' : info.default_user} onChange={(event) => setUser(event.target.value)} />
        {!existing && profile === 'restricted' && !folderGiven
          ? <p className="helper" id="runner-workspace-default">Work folder: {`${defaults?.base ?? ''}/work/${runnerName}`} (the default for a new dedicated user with the Restricted profile; choose Standard or an existing user to pick another).</p>
          : <TextInput id="runner-workspace" labelText="Work folder (optional)" value={workspace} placeholder={`${defaults?.base ?? ''}/work/${runnerName}`}
            helperText="Any folder outside home folders and system locations, including another drive. It becomes private to the runner user."
            onChange={(event) => { setWorkspace(event.target.value); setFolderGiven(true); }} />}
      </>}
      {page === 'access' && info && <>
        <fieldset className="stack-tight"><legend className="cds--label">Extra folders the runner can use</legend>
          {folders.map((folder, i) => <div className="form-row" key={i}>
            <div className="field"><TextInput id={'folder-' + i} labelText={`Folder ${i + 1}`} value={folder.path} placeholder="/srv/data"
              onChange={(event) => setFolders(folders.map((item, j) => j === i ? { ...item, path: event.target.value } : item))} /></div>
            <div className="field field--narrow"><Select id={'folder-access-' + i} labelText="Access" value={folder.access}
              onChange={(event) => setFolders(folders.map((item, j) => j === i ? { ...item, access: event.target.value as FolderGrant['access'] } : item))}>
              <SelectItem value="read" text="Read only" /><SelectItem value="write" text="Read and write" />
            </Select></div>
            <Button kind="ghost" size="md" onClick={() => setFolders(folders.filter((_, j) => j !== i))}>Remove folder {i + 1}</Button>
          </div>)}
          <div><Button kind="tertiary" size="sm" renderIcon={Add} onClick={() => setFolders([...folders, { path: '', access: 'read' }])}>Add folder</Button></div>
          <p className="description">Links are resolved first. Your home folder itself, credential folders such as .ssh and .config, system folders and other people’s files can’t be granted. Parent folders get pass-through access only.</p>
        </fieldset>
        <Select id="runner-docker" labelText="Docker for jobs" value={docker} onChange={(event) => setDocker(event.target.value as typeof docker)}
          helperText={docker === 'rootless' ? 'Docker’s own daemon running as the runner user. Containers can’t gain root on this computer; they run outside the service sandbox.'
            : docker === 'rootful' ? defaults?.docker.grant : defaults?.docker.rootless ? 'Off by default.' : defaults?.docker.rootless_reason}>
          <SelectItem value="none" text="No Docker" />
          <SelectItem value="rootless" text="Rootless Docker" disabled={defaults?.os !== 'linux'} />
          <SelectItem value="rootful" text="Rootful Docker (docker group)" disabled={profile === 'restricted' || !defaults?.docker.supported} />
        </Select>
        {docker === 'rootful' && <InlineNotification kind="warning" lowContrast hideCloseButton title="Administrator-equivalent access"
          subtitle="Jobs that can use the root Docker socket can control this computer. This is outside the restricted profile; only use it for trusted workflows." />}
        <fieldset className="stack-tight"><legend className="cds--label">Outbound network</legend>
          <Checkbox id="runner-outbound" labelText="Only allow DNS, HTTP and HTTPS ports out (any host)" checked={outbound} disabled={defaults?.os === 'darwin'}
            onChange={(_, { checked }) => setOutbound(checked)}
            helperText={defaults?.os === 'darwin' ? 'Not available on macOS: it has no per-user firewall rule.'
              : 'A port filter for connections the runner user opens: SSH and every other port are blocked. Destinations aren’t filtered, so any host on ports 53, 80 and 443 stays reachable.'} />
        </fieldset>
      </>}
      {page === 'review' && plan && <>
        <dl className="details-list">
          {plan.review.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
            <dd>{item.detail}{item.risk && <strong className="risk"> {item.risk}</strong>}</dd></div>)}
        </dl>
        {needsToken && info && <>
          <p>Open <button type="button" className="link-button" onClick={() => void Browser.OpenURL(info.settings_url)}>{info.settings_url}</button>, choose your operating system and copy the value after <code>--token</code>. It works for one hour and is never saved.</p>
          <PasswordInput id="runner-token" labelText="Registration token" autoComplete="off" value={token}
            onChange={(event) => setToken(event.target.value)} data-modal-primary-focus />
        </>}
        <p className="description">Your computer asks for administrator authorization to make these changes.</p>
      </>}
      {page === 'progress' && <>
        {steps.length === 0 && working && <InlineLoading description="Waiting for administrator authorization…" />}
        <StepList steps={steps} label="Setup progress" />
        {result === 'done' && <p role="status" className="feedback">{jit ? 'The runner is set up. Open Operations → Runners to serve jobs.' : 'The runner is set up and connected to GitHub.'}</p>}
        {result && result !== 'done' && <p>{result === 'cancelled' ? 'Setup stopped.' : 'Setup stopped at the failed step.'} Steps already done are kept. Choose Retry to continue from where it stopped{needsToken ? ' (you’ll need a fresh registration token)' : ''}, or remove the runner to undo them.</p>}
      </>}
      {working && page !== 'progress' && <InlineLoading description="Checking…" />}
      <ErrorNotice error={error} title={page === 'progress' ? 'Setup didn’t finish' : 'Check this step'} />
    </div>
  </Dialog>;
}

function RemoveRunner({ runner, profiles, onClose }: { runner: LocalRunner; profiles: Account[]; onClose: (changed: boolean) => void }) {
  const record = runner.record;
  const legacy = legacyTarget(record.request.target);
  const eligible = profiles;
  const [options, setOptions] = useState<RemoveOptions>({ unregister: record.registered && !legacy, delete_workspace: false, delete_user: false, force: false });
  const [account, setAccount] = useState(eligible.find((item) => item.default)?.id ?? eligible[0]?.id ?? '');
  const [token, setToken] = useState('');
  const [working, setWorking] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState('');
  const [steps, setSteps] = useProgress(record.request.name);
  const [plan, setPlan] = useState<ReviewItem[]>();
  useEffect(() => {
    let current = true;
    api.planRunnerRemoval(record.request.name, options).then((items) => { if (current) setPlan(items); }, () => { if (current) setPlan(undefined); });
    return () => { current = false; };
  }, [record.request.name, options]);
  const url = settingsURL(record.request.target);
  async function remove() {
    const secret = token;
    setToken('');
    setWorking(true);
    setError('');
    setSteps([]);
    try {
      await api.removeRunner(record.request.name, options, options.unregister && account ? account : '', secret);
      setDone(true);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setWorking(false);
    }
  }
  const ready = !options.unregister || Boolean(account) || Boolean(token.trim());
  return <Dialog danger hasScrollingContent modalHeading={'Remove ' + record.request.name} modalLabel={record.request.target.name}
    primaryButtonText={done ? 'Done' : 'Remove runner'} primaryButtonDisabled={working || (!done && !ready)}
    secondaryButtonText={done || working ? '' : 'Cancel'}
    onRequestClose={() => !working && onClose(done || steps.length > 0)}
    onRequestSubmit={() => done ? onClose(true) : void remove()}>
    <div className="stack">
      {!done && <>
        <p>Removes the runner from this computer: its service stops and is uninstalled, the folder and Docker access setup added is revoked, and the runner files are deleted. To pause instead, close this and choose Stop or Don’t start at boot.</p>
        {runner.service.busy && <InlineNotification kind="warning" lowContrast hideCloseButton title="A job is running" subtitle="Removing now cancels it." />}
        {runner.service.busy && <Checkbox id="remove-force" labelText="Remove anyway and cancel the job" checked={options.force} onChange={(_, { checked }) => setOptions({ ...options, force: checked })} />}
        <Checkbox id="remove-unregister" labelText="Also remove it from GitHub" disabled={!record.registered || legacy} checked={options.unregister}
          helperText={legacy ? 'Its registration is on a GitHub Enterprise target this version doesn’t contact. Remove it here, then delete it on that host’s runner settings page.'
            : record.registered ? 'Unregisters it, so GitHub stops listing it. If you don’t, GitHub keeps it as offline until you delete it there.' : 'It isn’t registered.'}
          onChange={(_, { checked }) => setOptions({ ...options, unregister: checked })} />
        {options.unregister && (eligible.length ? <Select id="remove-account" labelText="Unregister with" value={account} onChange={(event) => setAccount(event.target.value)}>
          {eligible.map((item) => <SelectItem key={item.id} value={item.id} text={accountLabel(item)} />)}
          <SelectItem value="" text="A removal token I paste" />
        </Select> : null)}
        {options.unregister && !account && <>
          <p>Open <button type="button" className="link-button" onClick={() => void Browser.OpenURL(url)}>{url}</button>, choose the runner, Remove, and copy the removal token.</p>
          <PasswordInput id="remove-token" labelText="Removal token" autoComplete="off" value={token} onChange={(event) => setToken(event.target.value)} />
        </>}
        <Checkbox id="remove-workspace" labelText={('Delete the work folder ' + (record.request.workspace ?? '')).trim()} disabled={!record.workspace_created}
          helperText={record.workspace_created ? 'Setup created it; its contents are deleted.' : 'It existed before setup, so it’s kept.'}
          checked={options.delete_workspace} onChange={(_, { checked }) => setOptions({ ...options, delete_workspace: checked })} />
        <Checkbox id="remove-user" labelText={'Delete the user ' + record.request.user} disabled={!record.user_created}
          helperText={record.user_created ? 'Setup created it; its home folder is deleted too.' : 'It existed before setup, so it’s kept.'}
          checked={options.delete_user} onChange={(_, { checked }) => setOptions({ ...options, delete_user: checked })} />
        {plan && <dl className="details-list" aria-label="What removal changes">
          {plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
            <dd>{item.detail}{item.risk && <strong className="risk"> {item.risk}</strong>}</dd></div>)}
        </dl>}
      </>}
      {working && steps.length === 0 && <InlineLoading description="Waiting for administrator authorization…" />}
      <StepList steps={steps} label="Removal progress" />
      {done && <p role="status" className="feedback">Removed.</p>}
      <ErrorNotice error={error} title="Removal didn’t finish" />
    </div>
  </Dialog>;
}

function Labels({ runner, account, onClose }: { runner: LocalRunner; account: string; onClose: () => void }) {
  const github = runner.github;
  const builtIn = github?.labels.filter((label) => label.type === 'read-only').map((label) => label.name) ?? [];
  const [value, setValue] = useState(github?.labels.filter((label) => label.type !== 'read-only').map((label) => label.name).join(', ') ?? '');
  const [working, setWorking] = useState(false);
  const [error, setError] = useState('');
  const target = runner.record.request.target;
  async function save() {
    if (!github) return;
    setWorking(true);
    setError('');
    try {
      await api.setRunnerLabels(account, target.scope, target.name, String(github.id), value.split(',').map((label) => label.trim()).filter(Boolean));
      onClose();
    } catch (failure) {
      setError(message(failure));
    } finally {
      setWorking(false);
    }
  }
  return <Dialog size="sm" modalHeading={'Labels for ' + runner.record.request.name} primaryButtonText="Save labels" secondaryButtonText="Cancel"
    primaryButtonDisabled={working} onRequestClose={onClose} onRequestSubmit={() => void save()}>
    <div className="stack">
      <p>Built-in labels stay: {builtIn.join(', ') || 'self-hosted, operating system and architecture'}.</p>
      <TextInput id="runner-custom-labels" labelText="Custom labels" helperText="Comma separated. Takes effect immediately; no re-registration needed."
        value={value} onChange={(event) => setValue(event.target.value)} data-modal-primary-focus />
      <ErrorNotice error={error} />
    </div>
  </Dialog>;
}

function Logs({ name, onClose }: { name: string; onClose: () => void }) {
  const [text, setText] = useState<string>();
  const [error, setError] = useState('');
  useEffect(() => { void api.runnerLogs(name).then(setText, (failure) => setError(message(failure))); }, [name]);
  return <Dialog passiveModal hasScrollingContent modalHeading={'Logs for ' + name} onRequestClose={onClose}>
    {text === undefined && !error && <InlineLoading description="Waiting for administrator authorization…" />}
    <ErrorNotice error={error} title="Couldn’t read logs" />
    {text !== undefined && <><p className="description">Recent service and runner diagnostics. Tokens are removed.</p><pre className="log-view" tabIndex={0}>{text || 'No log lines yet.'}</pre></>}
  </Dialog>;
}

function Jobs({ runner, account, onClose }: { runner: LocalRunner; account: string; onClose: () => void }) {
  const [jobs, setJobs] = useState<Job[]>();
  const [error, setError] = useState('');
  const target = runner.record.request.target;
  useEffect(() => {
    void api.runnerJobs(account, target.name, runner.record.request.name).then(setJobs, (failure) => setError(message(failure)));
  }, [account, target.name, runner.record.request.name]);
  return <Dialog passiveModal hasScrollingContent modalHeading={'Recent jobs on ' + runner.record.request.name} modalLabel={target.name} onRequestClose={onClose}>
    {!jobs && !error && <InlineLoading description="Reading recent workflow runs…" />}
    <ErrorNotice error={error} title="Couldn’t read jobs" />
    {jobs && (jobs.length ? <Table size="sm" aria-label="Recent jobs"><TableHead><TableRow>
      <TableHeader>Job</TableHeader><TableHeader>Result</TableHeader><TableHeader>Started</TableHeader></TableRow></TableHead>
      <TableBody>{jobs.map((job) => <TableRow key={job.id}><TableCell>{job.workflow_name ? job.workflow_name + ' · ' : ''}{job.name}</TableCell>
        <TableCell>{job.conclusion || job.status}</TableCell><TableCell>{job.started_at ? new Date(job.started_at).toLocaleString() : '–'}</TableCell></TableRow>)}</TableBody>
    </Table> : <p>No jobs ran on this runner in the latest workflow runs of {target.name}.</p>)}
  </Dialog>;
}

function RunnerVersion({ runner, rollback, onClose }: { runner: LocalRunner; rollback: boolean; onClose: (changed: boolean) => void }) {
  const name = runner.record.request.name;
  const [version, setVersion] = useState('latest');
  const [plan, setPlan] = useState<ReviewItem[]>();
  const [force, setForce] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const risky = runner.service.busy || Boolean(runner.problem?.startsWith('Could not tell'));
  async function review() {
    setBusy(true); setError(''); setPlan(undefined);
    try { setPlan(await api.planRunnerUpdate(name, version.trim(), rollback)); } catch (failure) { setError(message(failure)); } finally { setBusy(false); }
  }
  useEffect(() => { if (rollback) void review(); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  async function apply() {
    setBusy(true); setError('');
    try { await api.updateRunner(name, version.trim(), rollback, force); onClose(true); } catch (failure) { setError(message(failure)); setBusy(false); }
  }
  const heading = rollback ? 'Roll back ' + name : 'Change the runner version of ' + name;
  return <Dialog modalHeading={heading} primaryButtonText={rollback ? 'Roll back' : 'Switch version'} secondaryButtonText="Cancel"
    primaryButtonDisabled={busy || !plan || (risky && !force)} onRequestClose={() => !busy && onClose(false)} onRequestSubmit={() => void apply()}>
    <div className="stack">
      <p>Current version: {runner.record.runner_version ?? 'unknown'}. The replaced version stays beside the new one, so you can roll back.</p>
      {!rollback && <div className="toolbar">
        <TextInput id="runner-version" labelText="Version" helperText="latest, an exact version such as 2.338.2, or empty for the version this app pins"
          value={version} disabled={busy} onChange={(event) => { setVersion(event.target.value); setPlan(undefined); }} />
        <div><Button size="md" kind="tertiary" disabled={busy} onClick={() => void review()}>Review</Button></div>
      </div>}
      {busy && <InlineLoading description={plan ? 'Switching versions…' : 'Checking the release on GitHub…'} />}
      {plan && <dl className="details-list">{plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
        <dd>{item.detail}{item.risk && <> · <strong className="risk">{item.risk}</strong></>}</dd></div>)}</dl>}
      {risky && <Checkbox id="runner-version-force" labelText={(runner.service.busy ? 'A job is running.' : 'The app couldn’t tell whether a job is running.') + ' Cancel it and switch now'}
        checked={force} disabled={busy} onChange={(_, { checked }) => setForce(checked)} />}
      <ErrorNotice error={error} />
    </div>
  </Dialog>;
}

type Verb = 'start' | 'stop' | 'restart' | 'enable' | 'disable' | 'repair';
type Action = { kind: 'remove' | 'labels' | 'logs' | 'jobs' | 'resume' | 'details' | 'update' | 'rollback'; runner: LocalRunner }
  | { kind: 'control'; runner: LocalRunner; verb: Verb };

const verbs: Record<Verb, { title: string; button: string; done: string }> = {
  start: { title: 'Start', button: 'Start service', done: 'Started' },
  stop: { title: 'Stop', button: 'Stop service', done: 'Stopped' },
  restart: { title: 'Restart', button: 'Restart service', done: 'Restarted' },
  enable: { title: 'Start at boot', button: 'Start at boot', done: 'Starts at boot' },
  disable: { title: 'Don’t start at boot', button: 'Don’t start at boot', done: 'Won’t start at boot' },
  repair: { title: 'Repair', button: 'Repair runner', done: 'Repaired' },
};

// Bulk actions add a move to the runner version this app pins.
type BulkAction = Verb | 'update';
const bulkTitles: Record<BulkAction, string> = {
  start: 'Start', stop: 'Stop', restart: 'Restart', enable: 'Start at boot', disable: 'Don’t start at boot', repair: 'Repair',
  update: 'Update to this app’s runner version',
};
const interruptsJobs = (action: BulkAction) => ['stop', 'restart', 'repair', 'update'].includes(action);

const jobUnknown = (runner: LocalRunner) => Boolean(runner.problem?.startsWith('Could not tell'));

// Every service change shows what it does first; one that can cancel a job needs explicit consent.
function ControlRunner({ runner, verb, onClose }: { runner: LocalRunner; verb: Verb; onClose: (changed: boolean) => void }) {
  const name = runner.record.request.name;
  const [plan, setPlan] = useState<ReviewItem[]>();
  const [force, setForce] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const risky = interruptsJobs(verb) && (runner.service.busy || jobUnknown(runner));
  useEffect(() => {
    let current = true;
    api.planRunnerControl(name, verb).then((items) => { if (current) setPlan(items); }, (failure) => { if (current) setError(message(failure)); });
    return () => { current = false; };
  }, [name, verb]);
  async function apply() {
    setBusy(true);
    setError('');
    try {
      await (verb === 'repair' ? api.repairRunner(name, force) : api.controlRunner(name, verb, force));
      onClose(true);
    } catch (failure) {
      setError(message(failure));
      setBusy(false);
    }
  }
  return <Dialog size="sm" danger={risky} modalHeading={verbs[verb].title + ' ' + name} modalLabel={runner.record.request.target.name}
    primaryButtonText={verbs[verb].button} secondaryButtonText="Cancel" primaryButtonDisabled={busy || !plan || (risky && !force)}
    onRequestClose={() => !busy && onClose(false)} onRequestSubmit={() => void apply()}>
    <div className="stack">
      {!plan && !error && <InlineLoading description="Reading what this changes…" />}
      {plan && <dl className="details-list" aria-label="What this changes">
        {plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
          <dd>{item.detail}{item.risk && <strong className="risk"> {item.risk}</strong>}</dd></div>)}
      </dl>}
      {verb === 'repair' && <p className="helper">Repair reapplies this runner’s saved settings and asks for administrator authorization. GitHub registration is kept.</p>}
      {risky && <>
        <InlineNotification kind="warning" lowContrast hideCloseButton title={runner.service.busy ? 'A job is running' : 'The job state is unknown'}
          subtitle={`${verbs[verb].title} now cancels a running job, and GitHub marks it as cancelled.`} />
        <Checkbox id="control-force" labelText="Cancel the running job and continue" checked={force} disabled={busy}
          onChange={(_, { checked }) => setForce(checked)} />
      </>}
      {busy && <InlineLoading description={verb === 'repair' ? 'Waiting for administrator authorization…' : 'Working…'} />}
      <ErrorNotice error={error} />
    </div>
  </Dialog>;
}

// One action on several runners under one authorization; each runner reports its own result.
function BulkRunners({ runners, action, onClose }: { runners: LocalRunner[]; action: BulkAction; onClose: (changed: boolean) => void }) {
  const [force, setForce] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [results, setResults] = useState<{ name: string; error: string }[]>();
  const names = runners.map((runner) => runner.record.request.name);
  const count = `${names.length} ${names.length === 1 ? 'runner' : 'runners'}`;
  const atRisk = interruptsJobs(action) ? runners.filter((runner) => runner.service.busy || jobUnknown(runner)).map((runner) => runner.record.request.name) : [];
  // Consent covers the jobs shown when it was given; a job that starts later needs it again.
  const risk = atRisk.join('\n');
  useEffect(() => setForce(false), [risk]);
  async function apply() {
    setBusy(true);
    setError('');
    try {
      const reply = await api.bulkRunners(action, names, force, '');
      setResults(names.map((name, i) => ({ name, error: reply?.[i] ? reply[i].error ?? '' : 'No result was reported' })));
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }
  const close = () => { if (!busy) onClose(Boolean(results || error)); };
  return <Dialog size="sm" danger={force && !results} modalHeading={`${bulkTitles[action]}: ${count}`} primaryButtonText={results ? 'Done' : 'Apply to ' + count}
    secondaryButtonText={results ? '' : 'Cancel'} primaryButtonDisabled={busy} onRequestClose={close} onRequestSubmit={() => results ? close() : void apply()}>
    <div className="stack">
      {results ? <dl className="details-list" role="status" aria-label="Results">
        {results.map((item) => <div key={item.name} className="details-row"><dt>{item.name}</dt>
          <dd>{item.error ? <><strong className="risk">Failed</strong> · {item.error}</> : 'Done'}</dd></div>)}
      </dl> : <>
        <p>{names.join(', ')}</p>
        <p className="helper">You authorize once. Each runner is changed and recorded on its own, and one failure doesn’t stop the others.</p>
        {atRisk.length > 0 && <InlineNotification kind="warning" lowContrast hideCloseButton title="Jobs may be running"
          subtitle={`${atRisk.join(', ')}: running a job, or the job state is unknown. These are left unchanged unless you cancel running jobs.`} />}
        {interruptsJobs(action) && <Checkbox id="bulk-force" labelText="Cancel any running job on these runners and continue" checked={force} disabled={busy}
          onChange={(_, { checked }) => setForce(checked)} />}
      </>}
      {busy && <InlineLoading description="Waiting for authorization and applying…" />}
      <ErrorNotice error={error} />
    </div>
  </Dialog>;
}

const serviceTag = (runner: LocalRunner) => !runner.service.installed ? <Tag size="sm" type="red">Not installed</Tag>
  : runner.service.running ? (runner.service.busy ? <Tag size="sm" type="blue">Running a job</Tag> : <Tag size="sm" type="green">Running</Tag>)
  : <Tag size="sm" type="gray">Stopped</Tag>;

function githubState(runner: LocalRunner, profile: string) {
  if (legacyTarget(runner.record.request.target)) return <Tag size="sm" type="red">Unsupported target</Tag>;
  if (!runner.record.registered) return <Tag size="sm" type="gray">Not registered</Tag>;
  if (!runner.github) return <span className="cell-detail">{profile ? 'Unknown' : 'Choose an account'}</span>;
  return runner.github.busy ? <Tag size="sm" type="blue">Busy</Tag> : runner.github.status === 'online' ? <Tag size="sm" type="green">Online</Tag> : <Tag size="sm" type="gray">Offline</Tag>;
}

// One place for everything about a runner: what it is, what it may access, its tools and its lifecycle.
function RunnerDetails({ runner, others, onAction, onClose }: {
  runner: LocalRunner; others: string[]; onAction: (kind: 'logs' | 'jobs' | 'labels' | 'update' | 'remove' | 'repair') => void; onClose: () => void;
}) {
  const { record, service, github } = runner;
  const r = record.request;
  const [tools, setTools] = useState<ToolState>();
  const [toolError, setToolError] = useState('');
  useEffect(() => { void api.toolchainState().then(setTools, (failure) => setToolError(message(failure))); }, []);
  const attached = tools?.attached?.filter((item) => item.runner === r.name) ?? [];
  const pins = tools?.pins?.filter((item) => item.runner === r.name) ?? [];
  const legacy = legacyTarget(r.target);
  return <Dialog passiveModal size="lg" hasScrollingContent modalHeading={r.name} modalLabel={legacy ? r.target.host + ' · ' + r.target.name : r.target.name} onRequestClose={onClose}>
    <div className="stack">
      {legacy && <InlineNotification kind="warning" lowContrast hideCloseButton title="Registered on a target this version doesn’t manage"
        subtitle="It keeps running and can be stopped, repaired or removed from this computer. Unregister it on that host’s runner settings page." />}
      {runner.problem && !legacy && <InlineNotification kind="warning" lowContrast hideCloseButton title="Needs attention" subtitle={runner.problem} />}
      <div className="toolbar">
        <Button size="sm" kind="tertiary" onClick={() => onAction('logs')}>Logs</Button>
        <Button size="sm" kind="ghost" disabled={!github || legacy || r.target.scope !== 'repo'} onClick={() => onAction('jobs')}>Recent jobs</Button>
        <Button size="sm" kind="ghost" disabled={!github} onClick={() => onAction('labels')}>Edit labels</Button>
      </div>
      <Tabs><TabList aria-label="Runner details" contained>
        <Tab>Overview</Tab><Tab>Access and security</Tab><Tab>Toolchains</Tab><Tab>Lifecycle</Tab>
      </TabList><TabPanels>
        <TabPanel><dl className="details-list">
          <dt>Registered to</dt><dd>{r.target.scope === 'org' ? 'Organization ' : r.target.scope === 'repo' ? 'Repository ' : 'Enterprise '}{r.target.name}{legacy && ' on ' + r.target.host}</dd>
          <dt>Service</dt><dd>{serviceTag(runner)} {service.start_at_boot ? 'Starts at boot' : 'Doesn’t start at boot'}</dd>
          <dt>On GitHub</dt><dd>{githubState(runner, 'x')}{github && ' · runner ID ' + github.id}</dd>
          <dt>Labels</dt><dd>{github ? github.labels.map((label) => label.name).join(', ') : (['self-hosted', ...(r.labels ?? [])].join(', ') + ' (as saved here)')}</dd>
          {!legacy && r.target.scope === 'org' && <><dt>Runner group</dt><dd>{r.group || 'Default'}</dd></>}
          <dt>Runner version</dt><dd>{record.runner_version ?? 'Unknown'}{record.previous_runner_version && ` · ${record.previous_runner_version} kept for rollback`}{r.disable_update ? ' · automatic updates off' : ''}</dd>
          <dt>Kind</dt><dd>{r.ephemeral ? 'Ephemeral: takes one job, then unregisters' : r.jit ? 'Just-in-time' : 'Persistent'}</dd>
        </dl></TabPanel>
        <TabPanel><dl className="details-list">
          <dt>Operating-system user</dt><dd>{r.user}{record.user_created ? ' · created by setup' : ' · existed before setup'}{others.length ? ' · shared with ' + others.join(', ') : ''}</dd>
          <dt>Profile</dt><dd>{r.profile === 'standard' ? 'Standard' : 'Restricted: no login, SSH, SFTP or sudo'}</dd>
          <dt>Work folder</dt><dd>{r.workspace || 'Default'}{record.workspace_created ? ' · created by setup' : ''}</dd>
          <dt>Extra folders</dt><dd>{r.folders?.length ? r.folders.map((folder) => `${folder.path} (${folder.access === 'write' ? 'read and write' : 'read only'})`).join(', ') : 'None'}</dd>
          <dt>Docker</dt><dd>{!r.docker ? 'No access' : r.docker_rootful ? 'Rootful (docker group): administrator-equivalent' : 'Rootless: its own daemon as the runner user'}</dd>
          <dt>Outbound network</dt><dd>{r.outbound === 'web' ? 'Ports 53, 80 and 443 only; destinations aren’t filtered' : 'Not limited'}</dd>
          {(record.controls ?? []).map((item) => <div key={item.name} className="details-row"><dt>{item.name}</dt>
            <dd><strong className={item.available && !item.enforced ? 'risk' : undefined}>{!item.available ? 'Not available' : item.enforced ? 'In force' : 'Not in force'}</strong> · {item.detail}</dd></div>)}
          {!record.controls?.length && <><dt>Security controls</dt><dd>Not checked yet. Repair the runner to check them.</dd></>}
        </dl></TabPanel>
        <TabPanel>
          <ErrorNotice error={toolError} title="Couldn’t read toolchains" />
          {!tools && !toolError && <InlineLoading description="Reading toolchains…" />}
          {tools && (attached.length || pins.length ? <dl className="details-list">
            {attached.map((item) => <div key={item.tool} className="details-row"><dt>{item.tool}</dt><dd>{item.version} ({item.arch}) · {item.mode}{pins.find((pin) => pin.tool === item.tool) ? ' · pinned to ' + pins.find((pin) => pin.tool === item.tool)!.spec : ''}</dd></div>)}
            {pins.filter((pin) => !attached.some((item) => item.tool === pin.tool)).map((pin) => <div key={pin.tool} className="details-row"><dt>{pin.tool}</dt><dd>Pinned to {pin.spec}, not attached yet</dd></div>)}
          </dl> : <p>No toolchains are attached. Attach them in Operations → Toolchains.</p>)}
        </TabPanel>
        <TabPanel><div className="stack">
          <p className="helper">Last changed {new Date(record.updated).toLocaleString()}. {record.registered ? 'Registered on GitHub.' : 'Not registered.'} {record.installed ? 'Service installed.' : 'Service not installed.'}</p>
          {record.steps.length > 0 && <StepList steps={record.steps} label="Last setup or repair" />}
          <div className="toolbar">
            <Button size="sm" kind="tertiary" disabled={legacy && !record.registered} onClick={() => onAction('repair')}>{record.registered ? 'Repair…' : 'Finish setup…'}</Button>
            <Button size="sm" kind="ghost" disabled={!record.installed} onClick={() => onAction('update')}>Change runner version…</Button>
            <Button size="sm" kind="danger--ghost" onClick={() => onAction('remove')}>Remove from this computer…</Button>
          </div>
        </div></TabPanel>
      </TabPanels></Tabs>
    </div>
  </Dialog>;
}

// Each refresh asks GitHub about every runner, so the wait grows with the list: at most 1,200 lookups an hour.
const refreshDelay = (runners: number, account: string) => Math.max(30, account ? runners * 3 : 0) * 1000;

export function LocalRunners({ profiles, profile, addRequest, connect }: { profiles: Account[]; profile: string; addRequest?: 'default' | 'token'; connect: () => void }) {
  const [items, setItems] = useState<LocalRunner[]>();
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [adding, setAdding] = useState<'default' | 'token'>();
  const [action, setAction] = useState<Action>();
  const [defaults, setDefaults] = useState<RunnerDefaults>();
  const [request, setRequest] = useState(0);
  const [filter, setFilter] = useState('');
  const [page, setPage] = useState(1);
  const [pageSize, setPageSize] = useState(25);
  const [updated, setUpdated] = useState<Date>();
  const [selected, setSelected] = useState<string[]>([]);
  const [bulk, setBulk] = useState<{ action: BulkAction; names: string[] }>();
  useEffect(() => { if (addRequest) setAdding(addRequest); }, [addRequest]);
  useEffect(() => { void api.runnerDefaults().then(setDefaults, () => {}); }, []);
  useEffect(() => {
    let active = true;
    let timer = 0;
    let due = false; // a refresh that came up while the window was hidden
    let count = 0;
    async function load() {
      due = false;
      try {
        const result = await api.localRunners(profile);
        if (!active) return;
        count = result.length;
        setItems(result);
        setUpdated(new Date());
        setError('');
      } catch (failure) {
        if (!active) return;
        setError(message(failure));
      }
      timer = window.setTimeout(() => { if (document.hidden) due = true; else void load(); }, refreshDelay(count, profile));
    }
    const shown = () => { if (due && !document.hidden) void load(); };
    document.addEventListener('visibilitychange', shown);
    void load();
    return () => { active = false; window.clearTimeout(timer); document.removeEventListener('visibilitychange', shown); };
  }, [profile, request]);
  const reload = () => setRequest((value) => value + 1);
  const closed = (label?: string) => (changed: boolean) => {
    const runner = action?.runner.record.request.name;
    setAction(undefined);
    if (changed) { if (label && runner) setNotice(label + ': ' + runner); reload(); }
  };
  function control(runner: LocalRunner, verb: Verb) {
    setNotice('');
    setAction({ kind: 'control', runner, verb });
  }

  const sharedWith = (name: string, user: string) => (items ?? []).filter((item) => item.record.request.user === user && item.record.request.name !== name).map((item) => item.record.request.name);
  const shown = (items ?? []).filter((runner) => (runner.record.request.name + ' ' + runner.record.request.target.name).toLowerCase().includes(filter.trim().toLowerCase()));
  const lastPage = Math.max(1, Math.ceil(shown.length / pageSize));
  const currentPage = Math.min(page, lastPage);
  const visible = shown.slice((currentPage - 1) * pageSize, currentPage * pageSize);
  const chosen = (items ?? []).filter((runner) => selected.includes(runner.record.request.name));
  const visibleNames = visible.map((runner) => runner.record.request.name);
  const visibleChosen = visibleNames.filter((name) => selected.includes(name)).length;
  const unsupported = defaults ? !defaults.supported : false;
  return <section className="stack" aria-label="Runners on this computer">
    <div className="toolbar">
      {!(items && items.length === 0) && <Button size="md" renderIcon={Add} disabled={unsupported} onClick={() => setAdding('default')}>Add runner</Button>}
      <Button size="md" kind="ghost" renderIcon={Renew} onClick={reload}>Refresh</Button>
      {updated && <span className="cell-detail">Updated {updated.toLocaleTimeString()}</span>}
    </div>
    {defaults && !defaults.supported && <InlineNotification kind="info" lowContrast hideCloseButton title="Local setup isn’t available here" subtitle={defaults.reason} />}
    <ErrorNotice error={error} title="Couldn’t read the runners on this computer" />
    {error && <div><Button size="md" kind="tertiary" onClick={reload}>Try again</Button></div>}
    {notice && <p role="status" className="feedback">{notice}</p>}
    {items && items.length === 0 && <EmptyState title="No runners on this computer yet">
      <p>A runner registers with a repository or organization on github.com and runs its jobs here, as a service under its own restricted user.</p>
      <ul className="plain-list">
        <li><strong>Add runner with a token</strong>: copy a one-hour registration token from the runner settings page on GitHub. No account is saved.</li>
        <li><strong>Connect GitHub account</strong>: pick targets from a list, and manage labels, groups and removal from here.</li>
      </ul>
      <div className="toolbar">
        <Button size="md" renderIcon={Add} disabled={unsupported} onClick={() => setAdding('token')}>Add runner with a token</Button>
        {!profiles.length && <Button size="md" kind="tertiary" onClick={connect}>Connect GitHub account</Button>}
      </div>
    </EmptyState>}
    {items && items.length > 0 && <TableContainer title="Runners on this computer" description={`${items.length} on this computer · ${items.filter((runner) => runner.service.running).length} running · ${items.filter((runner) => runner.problem).length} need attention`}>
      <TableToolbar aria-label="runners table toolbar"><TableToolbarContent>
        <TableToolbarSearch persistent labelText="Search runners" placeholder="Search runners" onChange={(_, value) => { setFilter(value ?? ''); setPage(1); }} />
        <MenuButton label={chosen.length ? `Change ${chosen.length} selected` : 'Change selected'} kind="ghost" size="sm" className="bulk-menu" menuAlignment="bottom-end" disabled={!chosen.length}>
          {(Object.keys(bulkTitles) as BulkAction[]).map((name) =>
            <MenuItem key={name} label={bulkTitles[name] + '…'} onClick={() => { setNotice(''); setBulk({ action: name, names: chosen.map((runner) => runner.record.request.name) }); }} />)}
        </MenuButton>
      </TableToolbarContent></TableToolbar>
      <Table size="md">
        <TableHead><TableRow>
          <TableSelectAll id="select-page" name="select-page" aria-label="Select all runners on this page" disabled={!visible.length}
            checked={visible.length > 0 && visibleChosen === visible.length} indeterminate={visibleChosen > 0 && visibleChosen < visible.length}
            onSelect={() => setSelected(visibleChosen === visible.length ? selected.filter((name) => !visibleNames.includes(name)) : [...new Set([...selected, ...visibleNames])])} />
          <TableHeader>Runner</TableHeader><TableHeader>Service</TableHeader>
          <TableHeader>GitHub</TableHeader><TableHeader>Actions</TableHeader></TableRow></TableHead>
        <TableBody>{shown.length === 0 && <TableRow><TableCell colSpan={5}>No runners match the search.</TableCell></TableRow>}
          {visible.map((runner) => {
          const r = runner.record.request;
          const legacy = legacyTarget(r.target);
          const canRemote = Boolean(profile && runner.github && !legacy);
          const others = sharedWith(r.name, r.user);
          return <TableRow key={r.name}>
            <TableSelectRow id={'select-' + r.name} name={'select-' + r.name} aria-label={'Select ' + r.name} checked={selected.includes(r.name)}
              onSelect={() => setSelected(selected.includes(r.name) ? selected.filter((name) => name !== r.name) : [...selected, r.name])} />
            <TableCell><button type="button" id={'runner-' + r.name} className="link-button runner-name" onClick={() => setAction({ kind: 'details', runner })}>{r.name}</button>
              <span className="cell-detail cell-detail--clamped" title={r.target.name}>{legacy ? r.target.host + '/' : ''}{r.target.name}</span>
              <span className="cell-detail">runs as {r.user}
              {r.profile === 'standard' ? ' · standard profile' : ' · restricted'}{others.length ? ' · user shared with ' + others.join(', ') : ''}{runner.record.runner_version ? ' · v' + runner.record.runner_version : ''}</span>
              {runner.problem && <span className="cell-detail cell-detail--warning">{runner.problem}</span>}
              {legacy && <button type="button" className="link-button cell-detail" onClick={() => void Browser.OpenURL(migrationGuide)}>How to migrate this runner</button>}</TableCell>
            <TableCell>{serviceTag(runner)}<span className="cell-detail">{runner.service.start_at_boot ? 'Starts at boot' : 'Doesn’t start at boot'}</span></TableCell>
            <TableCell>{githubState(runner, profile)}</TableCell>
            <TableCell className="actions-cell">
              <div className="toolbar" role="group" aria-label={'Actions for ' + r.name}>
              {!runner.record.registered && runner.problem && !legacy &&
                <Button size="sm" kind="tertiary" onClick={() => setAction({ kind: 'resume', runner })}>Finish setup…</Button>}
              <MenuButton label="Actions" kind="ghost" size="sm" menuAlignment="bottom-end" ref={(element: HTMLDivElement | null) =>
                element?.querySelector('.cds--menu-button__trigger')?.setAttribute('aria-describedby', 'runner-' + r.name)}>
                <MenuItem label="Details" onClick={() => setAction({ kind: 'details', runner })} />
                <MenuItemDivider />
                {runner.service.running ? <MenuItem label="Stop…" onClick={() => control(runner, 'stop')} />
                  : <MenuItem label="Start…" disabled={!runner.service.installed} onClick={() => control(runner, 'start')} />}
                <MenuItem label="Restart…" disabled={!runner.service.installed} onClick={() => control(runner, 'restart')} />
                {runner.service.start_at_boot ? <MenuItem label="Don’t start at boot…" onClick={() => control(runner, 'disable')} />
                  : <MenuItem label="Start at boot…" disabled={!runner.service.installed} onClick={() => control(runner, 'enable')} />}
                <MenuItemDivider />
                <MenuItem label="Edit labels" disabled={!canRemote} onClick={() => setAction({ kind: 'labels', runner })} />
                <MenuItem label="Recent jobs" disabled={!canRemote || r.target.scope !== 'repo'} onClick={() => setAction({ kind: 'jobs', runner })} />
                <MenuItem label="Logs" onClick={() => setAction({ kind: 'logs', runner })} />
                <MenuItem label="Change runner version…" disabled={!runner.record.installed} onClick={() => setAction({ kind: 'update', runner })} />
                {runner.record.previous_runner_version && <MenuItem label={'Roll back to ' + runner.record.previous_runner_version + '…'}
                  onClick={() => setAction({ kind: 'rollback', runner })} />}
                <MenuItem label={runner.record.registered ? 'Repair…' : 'Finish setup…'} disabled={!runner.record.registered && legacy} onClick={() => runner.record.registered
                  ? control(runner, 'repair') : setAction({ kind: 'resume', runner })} />
                <MenuItemDivider />
                <MenuItem kind="danger" label="Remove…" onClick={() => setAction({ kind: 'remove', runner })} />
              </MenuButton>
              </div>
            </TableCell>
          </TableRow>;
        })}</TableBody>
      </Table>
      {shown.length > 25 && <Pagination page={currentPage} pageSize={pageSize} pageSizes={[25, 50, 100]} totalItems={shown.length}
        onChange={(next) => { setPage(next.page); setPageSize(next.pageSize); }} />}
    </TableContainer>}
    {!items && !error && <InlineLoading description="Reading runners on this computer…" />}
    {adding && !unsupported && <AddRunner profiles={profiles} activeAccount={profile} mode={adding} onClose={(changed) => { setAdding(undefined); if (changed) reload(); }} />}
    {bulk && <BulkRunners action={bulk.action} runners={(items ?? []).filter((runner) => bulk.names.includes(runner.record.request.name))} onClose={(changed) => { setBulk(undefined); if (changed) { setSelected([]); reload(); } }} />}
    {action?.kind === 'details' && <RunnerDetails runner={action.runner} others={sharedWith(action.runner.record.request.name, action.runner.record.request.user)}
      onClose={() => setAction(undefined)}
      onAction={(kind) => kind === 'repair' ? (action.runner.record.registered ? control(action.runner, 'repair') : setAction({ kind: 'resume', runner: action.runner }))
        : setAction({ kind, runner: action.runner })} />}
    {action?.kind === 'control' && <ControlRunner runner={action.runner} verb={action.verb} onClose={closed(verbs[action.verb].done)} />}
    {action?.kind === 'remove' && <RemoveRunner runner={action.runner} profiles={profiles} onClose={closed()} />}
    {action?.kind === 'labels' && <Labels runner={action.runner} account={profile} onClose={() => { setAction(undefined); reload(); }} />}
    {action?.kind === 'logs' && <Logs name={action.runner.record.request.name} onClose={() => setAction(undefined)} />}
    {action?.kind === 'jobs' && <Jobs runner={action.runner} account={profile} onClose={() => setAction(undefined)} />}
    {action?.kind === 'resume' && <AddRunner profiles={profiles} activeAccount={profile} initial={action.runner.record.request} onClose={closed()} />}
    {(action?.kind === 'update' || action?.kind === 'rollback') && <RunnerVersion runner={action.runner} rollback={action.kind === 'rollback'}
      onClose={closed()} />}
  </section>;
}
