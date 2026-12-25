import { Browser, Clipboard } from '@wailsio/runtime';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import {
  Button, Checkbox, InlineLoading, InlineNotification, MenuButton, MenuItem, MenuItemDivider, Pagination, PasswordInput, RadioButton,
  RadioButtonGroup, Select, SelectItem, Tab, TabList, TabPanel, TabPanels, Table, TableBody, TableCell, TableContainer, TableHead, TableHeader,
  TableRow, TableSelectAll, TableSelectRow, TableToolbar, TableToolbarContent, TableToolbarSearch, Tabs, Tag,
} from '@carbon/react';
import { Add, Renew } from '@carbon/icons-react';
import { accountLabel, api, damaged, droppedByGitHub, here, jobAtRisk, jobUnknown, legacyTarget, migrationGuide, needsForce, authorizes, onComputer, removed as wasRemoved, renamedTo } from './backend';
import type {
  Account, FolderGrant, Job, LocalRunner, RemoveOptions, ReviewItem, RunnerDefaults, RunnerPlan, RunnerRequest, TargetInfo,
} from './backend';
import { JobChoice, JobSettingsFields, RegisterRunner, jobSettingsOf, jobSettingsRequest, jobSettingsValid, useWaiting, type JobPolicy } from './Care';
import { RunnerSettings } from './RunnerSettings';
import { Dialog, EmptyState, ErrorNotice, LongText, ResourcePicker, StepList, TextInput, message, settingsURL, useAfterChange, useProgress, type Resource } from './ui';

const tokenKinds = <ul className="plain-list">
  <li><strong>Registration token</strong>: lets one runner join this repository or organization for one hour. It can’t read code or change settings. Copy it from the runner settings page on GitHub.</li>
  <li><strong>Removal token</strong>: only removes runners from the same place, also for one hour.</li>
  <li><strong>Saved account</strong>: requests those tokens for you and can also change labels, groups and remove runners on GitHub. It needs administrator-level runner permission.</li>
</ul>;

// Another computer never asks: it needs root or sudo without a password.
const waiting = () => here() === 'this computer' ? 'Waiting for administrator authorization…' : `Working on ${here()}…`;

// Two steps: where, then check and set up. The option pages open from the review and return to it.
type Wizard = 'target' | 'runner' | 'user' | 'access' | 'review' | 'progress';
const optionPages = ['runner', 'user', 'access'] as const;
const wizardTitles: Record<Wizard, string> = {
  target: 'Where it runs jobs', runner: 'Labels and startup', user: 'User and work folder',
  access: 'Folders, Docker, network and limits', review: 'Check and set up', progress: 'Setting up',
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
  const jit = initial?.jit ?? false; // set up with the ghrunner command; finishing its setup keeps the choice
  const [ephemeral, setEphemeral] = useState(initial?.ephemeral ?? false);
  const [disableUpdate, setDisableUpdate] = useState(initial?.disable_update ?? false);
  const [replace, setReplace] = useState(false);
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
  const [jobSettings, setJobSettings] = useState(() => jobSettingsOf(initial));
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

  async function check(target?: TargetInfo) {
    const value = request(target);
    if (!value) return;
    setPlan(undefined);
    // Shown even when the check fails: one of the options may be the cause.
    setPage('review');
    setWorking(true);
    setPlan(await api.previewRunner(value, credential === 'account' ? account : ''));
  }

  function request(info?: TargetInfo): RunnerRequest | undefined {
    if (!info) return undefined;
    return {
      target: info.target, name: runnerName, labels: labels.split(',').map((label) => label.trim()).filter(Boolean),
      group: info.target.scope === 'repo' ? '' : group.trim(), ephemeral: !jit && ephemeral, jit, disable_update: disableUpdate, ...(!jit && replace ? { replace } : {}),
      user: user.trim() || (existing ? '' : info.default_user ?? ''), create_user: !existing,
      workspace: workspace.trim(), folders: folders.filter((folder) => folder.path.trim()), start_at_boot: !jit && startAtBoot,
      profile, docker: docker !== 'none', docker_rootful: docker === 'rootful', outbound: outbound ? 'web' : '', ...jobSettingsRequest(jobSettings),
    };
  }

  async function next() {
    setError('');
    try {
      if (page === 'target') {
        const parsed = await api.parseRunnerTarget(url, runnerName);
        if (info && info.url !== parsed.url) setGroup(''); // groups belong to one organization
        setInfo(parsed);
        await check(parsed);
      } else await check(info);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setWorking(false);
    }
  }

  async function apply() {
    const value = request(info);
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

  // Changing the page or checking again removes the button that was pressed; without this, focus would leave the dialog.
  useEffect(() => {
    if (document.activeElement !== document.body) return;
    const dialog = document.querySelector<HTMLElement>('.cds--modal.is-visible .cds--modal-container');
    (dialog?.querySelector<HTMLElement>('[data-modal-primary-focus]') ?? dialog)?.focus();
  }, [page, working]);
  const option = optionPages.some((name) => name === page);
  const registered = steps.some((step) => step.name === 'register' && step.status === 'done');
  const needsToken = credential === 'token' && !registered && !jit;
  // A JIT runner registers through an account for every job, so it can't continue with a pasted token.
  const canContinue = page === 'target' ? Boolean(url.trim()) && (credential === 'token' ? !jit : Boolean(account))
    : page === 'review' ? Boolean(plan?.supported) && (!needsToken || Boolean(token.trim())) : page !== 'access' || jobSettingsValid(jobSettings);
  const primary = page === 'review' ? 'Set up runner' : page === 'progress'
    ? (working ? 'Stop after this step' : result === 'done' ? 'Done' : 'Retry') : option ? 'Save options' : 'Next';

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
    modalLabel={page === 'progress' ? runnerName : option ? 'Options' : `Step ${page === 'target' ? 1 : 2} of 2`}
    primaryButtonText={primary} primaryButtonDisabled={(working && page !== 'progress') || !canContinue}
    secondaryButtonText={page === 'progress' ? (working ? '' : 'Close') : option ? '' : page === 'review' ? 'Back' : 'Cancel'}
    onSecondarySubmit={() => {
      if (page === 'progress') { if (!working) onClose(result === 'done' || steps.length > 0); return; }
      if (page === 'review') { setError(''); setPage('target'); } else onClose(false);
    }}
    onRequestClose={() => { if (!working) onClose(page === 'progress' && steps.length > 0); }}
    onRequestSubmit={submit}>
    <div className="stack">
      {defaults && !defaults.supported && <InlineNotification kind="warning" lowContrast hideCloseButton title={'Not available on ' + here()} subtitle={defaults.reason} />}
      {page === 'target' && <>
        <RadioButtonGroup legendText="Credential" name="credential" valueSelected={credential} orientation="vertical"
          onChange={(value) => setCredential(value as 'token' | 'account')}>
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
          onChange={(value) => setURL(value && `https://github.com/${value}`)} />}
        <TextInput id="runner-url" labelText="Repository or organization URL" value={url} placeholder="https://github.com/OWNER/REPO"
          helperText="Or enter it here: https://github.com/OWNER/REPO for a repository, https://github.com/ORG for an organization."
          onChange={(event) => setURL(event.target.value)} data-modal-primary-focus={credential === 'token' || undefined} />
        <TextInput id="runner-name" labelText="Runner name" value={name} placeholder={defaults?.name}
          helperText="Letters, digits, dot, dash or underscore. GitHub shows this name." onChange={(event) => setName(event.target.value)} />
        {credential === 'account' && <p className="helper">The account needs administrator access to the target: Administration (write) on a repository, or Self-hosted runners (write) on an organization.</p>}
        {tokenKinds}
      </>}
      {page === 'runner' && info && <>
        <TextInput id="runner-labels" data-modal-primary-focus labelText="Extra labels (optional)" value={labels} placeholder="gpu, build"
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
            helperText={disableUpdate ? 'GitHub only sends jobs to runners within its supported versions; use Change runner version in the runner’s Settings to update it.' : undefined} />
          <Checkbox id="runner-replace" labelText="Replace a runner that already has this name on GitHub" checked={!jit && replace} disabled={jit} onChange={(_, { checked }) => setReplace(checked)}
            helperText="For a runner whose computer is gone. Without this, setup stops if GitHub already lists the name." />
        </fieldset>
      </>}
      {page === 'user' && info && <>
        <RadioButtonGroup legendText="Profile" name="runner-profile" valueSelected={profile} orientation="vertical"
          onChange={(value) => { setProfile(value as 'restricted' | 'standard'); if (value === 'restricted' && docker === 'rootful') setDocker('none'); }}>
          <RadioButton id="runner-profile-restricted" value="restricted" labelText="Restricted service user (recommended): no login, SSH, SFTP or sudo; sandboxed service; rootless Docker only" />
          <RadioButton id="runner-profile-standard" value="standard" labelText="Standard: no SSH denial or service sandbox; allows rootful Docker" />
        </RadioButtonGroup>
        <p className="helper">{profile === 'restricted'
          ? 'Inbound: the runner user can’t sign in, and SSH and SFTP logins as it are refused. This is separate from the optional outbound port limit under Folders, Docker, network and limits.'
          : 'Inbound logins as the runner user follow the computer’s normal rules.'}{defaults?.os === 'darwin' ? ' On macOS the service runs as the user without a separate sandbox.' : ''}</p>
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
          helperText={docker === 'rootless' ? 'Docker’s own daemon running as the runner user. Containers can’t gain root on the computer; they run outside the service sandbox.'
            : docker === 'rootful' ? defaults?.docker.grant : defaults?.docker.rootless ? 'Off by default.' : defaults?.docker.rootless_reason}>
          <SelectItem value="none" text="No Docker" />
          <SelectItem value="rootless" text="Rootless Docker" disabled={defaults?.os !== 'linux'} />
          <SelectItem value="rootful" text="Rootful Docker (docker group)" disabled={profile === 'restricted' || !defaults?.docker.supported} />
        </Select>
        {docker === 'rootful' && <InlineNotification kind="warning" lowContrast hideCloseButton title="Administrator-equivalent access"
          subtitle="Jobs that can use the root Docker socket can control the computer. This is outside the restricted profile; only use it for trusted workflows." />}
        <fieldset className="stack-tight"><legend className="cds--label">Outbound network</legend>
          <Checkbox id="runner-outbound" labelText="Only allow DNS, HTTP and HTTPS ports out (any host)" checked={outbound} disabled={defaults?.os === 'darwin'}
            onChange={(_, { checked }) => setOutbound(checked)}
            helperText={defaults?.os === 'darwin' ? 'Not available on macOS: it has no per-user firewall rule.'
              : 'A port filter for connections the runner user opens: SSH and every other port are blocked. Destinations aren’t filtered, so any host on ports 53, 80 and 443 stays reachable.'} />
        </fieldset>
        <JobSettingsFields id="runner" value={jobSettings} onChange={setJobSettings} linux={defaults?.os === 'linux'} />
      </>}
      {page === 'review' && info && <>
        <p>This is what setup will do. The recommended settings are filled in; change them only if your jobs need it.</p>
        <div className="toolbar" role="group" aria-label="Options">
          {optionPages.map((name) => <Button key={name} size="sm" kind="tertiary" disabled={working} onClick={() => { setError(''); setPage(name); }}>{wizardTitles[name]}…</Button>)}
          {!plan && !working && <Button size="sm" onClick={() => void next()}>Check again</Button>}
        </div>
      </>}
      {page === 'review' && plan && !plan.supported && <InlineNotification kind="error" lowContrast hideCloseButton title={'Not supported on ' + here()} subtitle={plan.reason} />}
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
        <p className="description">{here() === 'this computer' ? 'Your computer asks for administrator authorization to make these changes.' : `These changes are made on ${here()} over SSH, as root or with sudo.`}</p>
      </>}
      {page === 'progress' && <>
        {steps.length === 0 && working && <InlineLoading description={waiting()} />}
        <StepList steps={steps} label="Setup progress" />
        {result === 'done' && <p role="status" className="feedback">{jit ? 'The runner is set up. Serve jobs with ghrunner runner jit.' : 'The runner is set up and connected to GitHub. To run several jobs at the same time, open it and choose Settings.'}</p>}
        {result && result !== 'done' && <p>{result === 'cancelled' ? 'Setup stopped.' : 'Setup stopped at the failed step.'} Steps already done are kept. Choose Retry to continue from where it stopped{needsToken ? ' (you’ll need a fresh registration token)' : ''}, or remove the runner to undo them.</p>}
      </>}
      {working && page !== 'progress' && <InlineLoading description="Checking…" />}
      <ErrorNotice error={error} title={page === 'progress' ? 'Setup didn’t finish' : 'Check this step'} />
    </div>
  </Dialog>;
}

// A button that disappears when pressed would drop the keyboard focus out of the dialog.
const focusDialog = (button: HTMLElement) => button.closest<HTMLElement>('[role=dialog], [role=alertdialog]')?.focus();

function RemoveRunner({ runner, profiles, onClose }: { runner: LocalRunner; profiles: Account[]; onClose: (changed: boolean, removed: boolean) => void }) {
  const record = runner.record;
  const legacy = legacyTarget(record.request.target);
  const broken = damaged(runner);
  const eligible = profiles;
  const [options, setOptions] = useState<RemoveOptions>({ unregister: record.registered && !legacy, delete_workspace: false, delete_user: false, force: broken });
  const [left, setLeft] = useState<string[]>([]);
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
  async function remove(options: RemoveOptions) {
    const secret = token.trim();
    setToken('');
    setWorking(true);
    setError('');
    setSteps([]);
    try {
      const result = await api.removeRunner(record.request.name, options, options.unregister && account ? account : '', secret);
      setLeft(result?.left ?? []);
      setDone(true);
    } catch (failure) {
      setError(message(failure));
    } finally {
      setWorking(false);
    }
  }
  const ready = !options.unregister || options.force || Boolean(account) || Boolean(token.trim());
  return <Dialog danger hasScrollingContent modalHeading={'Remove ' + record.request.name + onComputer()} modalLabel={record.request.target.name}
    primaryButtonText={done ? 'Done' : 'Remove runner'} primaryButtonDisabled={working || (!done && !ready)}
    secondaryButtonText={done || working ? '' : 'Cancel'}
    onRequestClose={() => !working && onClose(done || steps.length > 0, done)}
    onRequestSubmit={() => done ? onClose(true, true) : void remove(options)}>
    <div className="stack">
      {!done && <>
        <p>Removes the runner from {here()}: its service stops and is uninstalled, the folder and Docker access setup added is revoked, and the runner files are deleted. To pause instead, close this and choose Stop or Don’t start at boot.</p>
        {broken && <InlineNotification kind="warning" lowContrast hideCloseButton title="Its record is damaged" subtitle="Only its service and files can be removed. Its user, work folder, folder access and GitHub registration are unknown and stay." />}
        {jobAtRisk(runner) && <InlineNotification kind="warning" lowContrast hideCloseButton title={runner.service.busy ? 'A job is running' : 'The job state is unknown'} subtitle="Removal is refused unless you force it, which cancels the job." />}
        <Checkbox id="remove-force" labelText="Force: cancel a running job and go on if a step fails" checked={options.force} disabled={broken}
          helperText="What can’t be undone is listed afterwards." onChange={(_, { checked }) => setOptions({ ...options, force: checked })} />
        {!broken && <><Checkbox id="remove-unregister" labelText="Also remove it from GitHub" disabled={!record.registered || legacy} checked={options.unregister}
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
          checked={options.delete_user} onChange={(_, { checked }) => setOptions({ ...options, delete_user: checked })} /></>}
        {plan && <dl className="details-list" aria-label="What removal changes">
          {plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
            <dd>{item.detail}{item.risk && <strong className="risk"> {item.risk}</strong>}</dd></div>)}
        </dl>}
      </>}
      {working && steps.length === 0 && <InlineLoading description={waiting()} />}
      <StepList steps={steps} label="Removal progress" />
      {done && <p role="status" className="feedback">Removed.</p>}
      {done && left.length > 0 && <InlineNotification kind="warning" lowContrast hideCloseButton title="Left behind" subtitle={left.join(' · ')} />}
      <ErrorNotice error={error} title="Removal didn’t finish" />
      {error && !options.force && <div>
        <p>You can force it: a running job is cancelled, steps that fail are skipped and listed, and the runner is no longer managed here.</p>
        <Button size="sm" kind="danger--tertiary" disabled={working} onClick={(event) => { focusDialog(event.currentTarget); const next = { ...options, force: true }; setOptions(next); void remove(next); }}>Force removal</Button>
      </div>}
    </div>
  </Dialog>;
}

// GitHub can't rename a runner: it is registered again under the new name, and its files, user and access stay.
function RenameRunner({ runner, account, onClose }: { runner: LocalRunner; account: string; onClose: (name?: string, problem?: string) => void }) {
  const { record } = runner;
  const name = record.request.name;
  const [to, setTo] = useState(name);
  const [plan, setPlan] = useState<ReviewItem[]>();
  const [registration, setRegistration] = useState('');
  const [removal, setRemoval] = useState('');
  const [force, setForce] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [steps, setSteps] = useProgress(name);
  const moved = renamedTo(error); // it has the new name, but its setup did not finish
  const close = () => moved ? onClose(moved, error) : onClose(steps.length ? name : undefined);
  const url = settingsURL(record.request.target);
  const pasteRegistration = !account && !record.request.jit;
  const pasteRemoval = !account && record.registered;
  async function submit() {
    setBusy(true);
    setError('');
    try {
      if (!plan) setPlan(await api.planRunnerRename(name, to));
      else {
        setSteps([]);
        const tokens = [registration.trim(), removal.trim()];
        setRegistration('');
        setRemoval('');
        await api.renameRunner(name, to, account, tokens[0], tokens[1], force);
        onClose(to);
      }
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy(false);
    }
  }
  const ready = plan ? (!pasteRegistration || registration.trim()) && (!pasteRemoval || removal.trim() || force) && (!jobAtRisk(runner) || force) : to && to !== name;
  // After a failure the runner may already have its new name, so the list is read again.
  return <Dialog hasScrollingContent danger={force} modalHeading={'Rename ' + name + onComputer()} modalLabel={record.request.target.name}
    primaryButtonText={moved ? 'Close' : plan ? 'Rename runner' : 'Review'} secondaryButtonText={moved ? '' : 'Cancel'} primaryButtonDisabled={busy || (!moved && !ready)}
    onRequestClose={() => { if (!busy) close(); }} onRequestSubmit={() => moved ? close() : void submit()}>
    <div className="stack">
      <TextInput id="rename-to" labelText="New name" helperText="Letters, digits, dot, dash or underscore. GitHub shows this name." value={to} disabled={busy || Boolean(moved)}
        onChange={(event) => { setTo(event.target.value.trim()); setPlan(undefined); }} data-modal-primary-focus />
      {plan && <>
        <dl className="details-list" aria-label="What this changes">
          {plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
            <dd>{item.detail}{item.risk && <strong className="risk"> {item.risk}</strong>}</dd></div>)}
        </dl>
        {(pasteRegistration || pasteRemoval) && <p>Without an account, copy the tokens from <button type="button" className="link-button" onClick={() => void Browser.OpenURL(url)}>{url}</button>. They work for one hour and are never saved.</p>}
        {pasteRegistration && <PasswordInput id="rename-registration" labelText="Registration token" autoComplete="off" helperText="From New self-hosted runner." value={registration} onChange={(event) => setRegistration(event.target.value)} />}
        {pasteRemoval && <PasswordInput id="rename-removal" labelText="Removal token" autoComplete="off" helperText="From the runner’s page, Remove." value={removal} onChange={(event) => setRemoval(event.target.value)} />}
        <Checkbox id="rename-force" labelText="Force: cancel a running job, and go on if GitHub keeps the old name" checked={force} disabled={busy} onChange={(_, { checked }) => setForce(checked)} />
      </>}
      {busy && steps.length === 0 && <InlineLoading description={plan ? waiting() : 'Checking…'} />}
      <StepList steps={steps} label="Rename progress" />
      <ErrorNotice error={error} title={plan ? 'The rename didn’t finish' : 'Choose another name'} />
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

// The same change on several runners, one after the other: each reports its own result, and one failure doesn't stop the rest.
export function BatchDialog({ heading, button, danger, ready = true, tasks, children, onClose }: {
  heading: string; button: string; danger?: boolean; ready?: boolean; children: ReactNode; onClose: (changed: boolean) => void;
  tasks: { name: string; run: () => Promise<unknown>; force?: () => Promise<unknown> }[]; // force is offered after run failed
}) {
  const [results, setResults] = useState<{ name: string; error: string; left?: string }[]>([]);
  const [forced, setForced] = useState(false);
  const [state, setState] = useState<'ask' | 'busy' | 'done'>('ask');
  async function apply() {
    setState('busy');
    for (const task of tasks) {
      const result = await attempt(task.name, task.run);
      setResults((all) => [...all, result]);
    }
    setState('done');
  }
  async function attempt(name: string, run: () => Promise<unknown>) {
    try { return { name, error: '', left: ((await run()) as { left?: string[] } | null)?.left?.join('; ') }; } catch (failure) { return { name, error: message(failure) }; }
  }
  const failed = results.flatMap((result, index) => result.error && tasks[index]?.force ? [index] : []);
  async function forceFailed() {
    setForced(true);
    setState('busy');
    for (const index of failed) {
      const result = await attempt(tasks[index].name, tasks[index].force!);
      setResults((all) => all.map((item, i) => i === index ? result : item));
    }
    setState('done');
  }
  return <Dialog size="sm" danger={danger && state !== 'done'} hasScrollingContent={tasks.length > 8} modalHeading={heading} primaryButtonText={state === 'done' ? 'Done' : button}
    secondaryButtonText={state === 'ask' ? 'Cancel' : ''} primaryButtonDisabled={state === 'busy' || (state === 'ask' && (!ready || !tasks.length))}
    onRequestClose={() => { if (state !== 'busy') onClose(state === 'done'); }} onRequestSubmit={() => state === 'done' ? onClose(true) : void apply()}>
    <div className="stack">
      {state === 'ask' && children}
      {results.length > 0 && <div role="status" aria-label="Results"><dl className="details-list">
        {results.map((item, index) => <div key={index} className="details-row"><dt>{item.name}</dt>
          <dd>{item.error ? <LongText><strong className="risk">Failed</strong> · {item.error}</LongText> : item.left ? <LongText>Done · left behind: {item.left}</LongText> : 'Done'}</dd></div>)}
      </dl></div>}
      {state === 'done' && failed.length > 0 && !forced && <div>
        <p>You can force these: running jobs are cancelled and steps that fail are skipped and listed.</p>
        <Button size="sm" kind="danger--tertiary" onClick={(event) => { focusDialog(event.currentTarget); void forceFailed(); }}>{`Force the ${failed.length} that failed`}</Button>
      </div>}
      {state === 'busy' && forced ? <InlineLoading description="Forcing…" /> : state === 'busy' && <InlineLoading description={`${results.length} of ${tasks.length} finished…`} />}
    </div>
  </Dialog>;
}

export type LabelTarget = { id: string; name: string; scope: string; target: string; labels: { name: string; type?: string }[] };
const labelNames = (text: string) => [...new Set(text.split(',').map((label) => label.trim()).filter(Boolean))];

export function BulkLabels({ runners, skipped = [], account, onClose }: { runners: LabelTarget[]; skipped?: string[]; account: string; onClose: (changed: boolean) => void }) {
  const [add, setAdd] = useState('');
  const [remove, setRemove] = useState('');
  const removed = new Set(labelNames(remove).map((label) => label.toLowerCase()));
  return <BatchDialog heading={`Labels: ${runners.length} ${runners.length === 1 ? 'runner' : 'runners'}`} button="Save labels" ready={Boolean(labelNames(add).length || removed.size)} onClose={onClose}
    tasks={runners.map((runner) => ({ name: runner.name, run: () => api.setRunnerLabels(account, runner.scope, runner.target, runner.id, [...new Set([
      ...runner.labels.filter((label) => label.type !== 'read-only' && !removed.has(label.name.toLowerCase())).map((label) => label.name), ...labelNames(add)])]) }))}>
    <p>{runners.map((runner) => runner.name).join(', ')}</p>
    {skipped.length > 0 && <p>Left unchanged, because the chosen account can’t change them on GitHub: {skipped.join(', ')}.</p>}
    <TextInput id="bulk-labels-add" labelText="Labels to add" helperText="Comma separated. Their other labels stay." value={add} onChange={(event) => setAdd(event.target.value)} data-modal-primary-focus />
    <TextInput id="bulk-labels-remove" labelText="Labels to remove" helperText="Built-in labels always stay." value={remove} onChange={(event) => setRemove(event.target.value)} />
  </BatchDialog>;
}

function BulkRemove({ runners, account, onClose }: { runners: LocalRunner[]; account: string; onClose: (changed: boolean) => void }) {
  const [unregister, setUnregister] = useState(Boolean(account));
  const [workspace, setWorkspace] = useState(false);
  const [users, setUsers] = useState(false);
  const [force, setForce] = useState(false);
  const remove = ({ record }: LocalRunner, force: boolean) => {
    const leave = unregister && record.registered && !legacyTarget(record.request.target);
    return api.removeRunner(record.request.name, { unregister: leave, delete_workspace: workspace && record.workspace_created, delete_user: users && record.user_created, force }, leave ? account : '', '');
  };
  return <BatchDialog danger heading={`Remove ${runners.length} ${runners.length === 1 ? 'runner' : 'runners'}${onComputer()}`} button="Remove runners" onClose={onClose}
    tasks={runners.map((runner) => ({ name: runner.record.request.name, run: () => remove(runner, force), force: force ? undefined : () => remove(runner, true) }))}>
    <p>{runners.map((runner) => runner.record.request.name).join(', ')}</p>
    <p>Removes them from {here()}: their services and files are deleted. A runner that is running a job is left unchanged unless you cancel its job below.</p>
    <Checkbox id="bulk-remove-unregister" labelText="Also remove them from GitHub" checked={unregister} disabled={!account} onChange={(_, { checked }) => setUnregister(checked)}
      helperText={account ? 'With the GitHub account chosen at the top. Otherwise GitHub lists them as offline.' : 'Choose a GitHub account at the top for this, or remove each runner on its own with a token.'} />
    <Checkbox id="bulk-remove-workspace" labelText="Also delete the work folders setup created" checked={workspace} onChange={(_, { checked }) => setWorkspace(checked)} />
    <Checkbox id="bulk-remove-users" labelText="Also delete the users setup created" checked={users} onChange={(_, { checked }) => setUsers(checked)} helperText="A user another runner still needs is kept." />
    <Checkbox id="bulk-remove-force" labelText="Cancel any running job on these runners and go on if a step fails" checked={force} onChange={(_, { checked }) => setForce(checked)} />
    {here() === 'this computer' && <p className="helper">Your computer may ask for administrator authorization for each runner.</p>}
  </BatchDialog>;
}

// Reads again when turn changes, and keeps the old text until then.
function LogsView({ name, turn }: { name: string; turn: number }) {
  const [text, setText] = useState<string>();
  const [error, setError] = useState('');
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    let current = true;
    api.runnerLogs(name).then((text) => { if (current) { setText(text); setError(''); setCopied(false); } }, (failure) => { if (current) setError(message(failure)); });
    return () => { current = false; };
  }, [name, turn]);
  return <>
    {text === undefined && !error && <InlineLoading description={waiting()} />}
    <ErrorNotice error={error} title="Couldn’t read logs" />
    {text !== undefined && <><p className="description">Recent service and runner diagnostics. Tokens are removed.</p>
      {text && <div className="toolbar"><Button size="sm" kind="tertiary" onClick={() => Clipboard.SetText(text).then(() => setCopied(true), (failure) => setError(message(failure)))}>Copy logs</Button>
        <span role="status" className="cell-detail">{copied && 'Copied.'}</span></div>}
      <pre className="log-view" tabIndex={0}>{text || 'No log lines yet.'}</pre></>}
  </>;
}

const jobName = (job: Job) => (job.workflow_name ? job.workflow_name + ' · ' : '') + job.name;
function took({ started_at, completed_at }: Job) {
  const seconds = Math.round((Date.parse(completed_at ?? '') - Date.parse(started_at ?? '')) / 1000);
  if (!(seconds >= 0)) return ''; // still running, or skipped
  return 'Took ' + (seconds < 60 ? `${seconds} s` : seconds < 3600 ? `${Math.floor(seconds / 60)} min ${seconds % 60} s` : `${Math.floor(seconds / 3600)} h ${Math.floor(seconds % 3600 / 60)} min`);
}

function JobsView({ runner, account, turn }: { runner: LocalRunner; account: string; turn: number }) {
  const [jobs, setJobs] = useState<Job[]>();
  const [error, setError] = useState('');
  const target = runner.record.request.target;
  useEffect(() => {
    let current = true;
    api.runnerJobs(account, target.name, runner.record.request.name).then((jobs) => { if (current) { setJobs(jobs); setError(''); } }, (failure) => { if (current) setError(message(failure)); });
    return () => { current = false; };
  }, [account, target.name, runner.record.request.name, runner.service.busy, turn]);
  return <>
    {!jobs && !error && <InlineLoading description="Reading recent workflow runs…" />}
    <ErrorNotice error={error} title="Couldn’t read jobs" />
    {jobs && (jobs.length ? <Table size="sm" aria-label="Recent jobs"><TableHead><TableRow>
      <TableHeader>Job</TableHeader><TableHeader>Result</TableHeader><TableHeader>Started</TableHeader></TableRow></TableHead>
      <TableBody>{jobs.map((job) => <TableRow key={job.id}><TableCell><LongText>{job.html_url?.startsWith('https://github.com/')
          ? <button type="button" className="link-button" title="Open on GitHub" onClick={() => void Browser.OpenURL(job.html_url!)}>{jobName(job)}</button> : jobName(job)}</LongText>
          {job.head_branch && <LongText className="cell-detail">{job.head_branch}</LongText>}</TableCell>
        <TableCell>{(job.conclusion || job.status).replaceAll('_', ' ')}</TableCell>
        <TableCell>{job.started_at ? new Date(job.started_at).toLocaleString() : '–'}{took(job) && <span className="cell-detail">{took(job)}</span>}</TableCell></TableRow>)}</TableBody>
    </Table> : <p>No jobs ran on this runner in the latest workflow runs of {target.name}.</p>)}
  </>;
}

const newer = (a: string, b: string) => a.localeCompare(b, 'en', { numeric: true }) > 0;

// A runner that updated itself reports its version to GitHub; the record here knows only updates made by this app.
function installedVersion({ record, github }: LocalRunner) {
  const [saved, reported] = [record.runner_version ?? '', github?.version ?? ''];
  return newer(reported, saved) ? reported : saved;
}

// The version to offer, or '' when the runner has it or a newer one.
export function updateFor(runner: LocalRunner, offered = '') {
  const installed = installedVersion(runner);
  return runner.record.installed && installed && newer(offered, installed) ? offered : '';
}

const labelsOf = ({ record, github }: LocalRunner) => github ? github.labels.map((label) => label.name) : ['self-hosted', ...(record.request.labels ?? [])];

// With target, the version is already chosen and reviewed at once.
function RunnerVersion({ runner, rollback, target, onClose }: { runner: LocalRunner; rollback: boolean; target?: string; onClose: (changed: boolean) => void }) {
  const name = runner.record.request.name;
  const [version, setVersion] = useState(target ?? 'latest');
  const [plan, setPlan] = useState<ReviewItem[]>();
  const [policy, setPolicy] = useState<JobPolicy>(jobUnknown(runner) ? '' : 'wait');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const { id: waitID, waiting: waitingForJob, follow, stop } = useWaiting();
  const [refused, setRefused] = useState(false); // a job started after the list was read
  const risky = jobAtRisk(runner) || refused;
  async function review() {
    setBusy(true); setError(''); setPlan(undefined);
    try { setPlan(await api.planRunnerUpdate(name, version.trim(), rollback)); } catch (failure) { setError(message(failure)); } finally { setBusy(false); }
  }
  useEffect(() => { if (rollback || target) void review(); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  async function apply() {
    setBusy(true); setError('');
    try { await follow(api.updateRunner(name, version.trim(), rollback, risky && policy === 'cancel', risky && policy === 'wait' ? waitID : '')); onClose(true); } catch (failure) {
      setError(message(failure));
      setRefused(refused || needsForce(message(failure)));
      setBusy(false);
    }
  }
  const heading = (rollback ? 'Roll back ' + name : target ? `Update ${name} to ${target}` : 'Change the runner version of ' + name) + onComputer();
  return <Dialog modalHeading={heading} primaryButtonText={rollback ? 'Roll back' : target ? 'Update runner' : 'Switch version'} secondaryButtonText={waitingForJob ? 'Stop waiting' : 'Cancel'}
    primaryButtonDisabled={busy || !plan || (risky && !policy)} onRequestClose={() => { stop(); if (waitingForJob || !busy) onClose(false); }} onRequestSubmit={() => void apply()}>
    <div className="stack">
      <p>Current version: {installedVersion(runner) || 'unknown'}{runner.record.runner_version && installedVersion(runner) !== runner.record.runner_version ? ` (it updated itself from ${runner.record.runner_version}, the version saved here)` : ''}. The replaced version stays beside the new one, so you can roll back.</p>
      {!rollback && !target && <div className="toolbar">
        <TextInput id="runner-version" labelText="Version" helperText="latest, an exact version such as 2.338.2, or empty for the version this app pins"
          value={version} disabled={busy} onChange={(event) => { setVersion(event.target.value); setPlan(undefined); }} />
        <div><Button size="md" kind="tertiary" disabled={busy} onClick={() => void review()}>Review</Button></div>
      </div>}
      {busy && <InlineLoading description={waitingForJob ? 'Waiting for the job to finish…' : plan ? 'Switching versions…' : 'Checking the release on GitHub…'} />}
      {plan && <dl className="details-list">{plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
        <dd>{item.detail}{item.risk && <> · <strong className="risk">{item.risk}</strong></>}</dd></div>)}</dl>}
      {risky && <>
        <p>{jobUnknown(runner) ? 'The app couldn’t tell whether a job is running.' : 'A job is running.'}</p>
        <JobChoice id="runner-version-job" value={policy} onChange={setPolicy} canWait={!jobUnknown(runner)} disabled={busy} cancelText="Cancel it and switch now" />
      </>}
      <ErrorNotice error={error} />
      {error && target && !plan && <div><Button size="sm" kind="tertiary" disabled={busy} onClick={() => void review()}>Try again</Button></div>}
    </div>
  </Dialog>;
}

type Verb = 'start' | 'stop' | 'restart' | 'enable' | 'disable' | 'repair' | 'clean';
type Action = { kind: 'remove' | 'rename' | 'register' | 'labels' | 'resume' | 'update' | 'rollback' | 'logs' | 'jobs'; runner: LocalRunner; target?: string }
  | { kind: 'control'; runner: LocalRunner; verb: Verb };

const verbs: Record<Verb, { title: string; button: string; done: string }> = {
  start: { title: 'Start', button: 'Start service', done: 'Started' },
  stop: { title: 'Stop', button: 'Stop service', done: 'Stopped' },
  restart: { title: 'Restart', button: 'Restart service', done: 'Restarted' },
  enable: { title: 'Start at boot', button: 'Start at boot', done: 'Starts at boot' },
  disable: { title: 'Don’t start at boot', button: 'Don’t start at boot', done: 'Won’t start at boot' },
  repair: { title: 'Repair', button: 'Repair runner', done: 'Repaired' },
  clean: { title: 'Clean the work folder of', button: 'Delete job files', done: 'Cleaned' },
};

// Bulk actions add a move to the runner version this app pins.
type BulkAction = Verb | 'update';
const bulkTitles: Record<BulkAction, string> = {
  start: 'Start', stop: 'Stop', restart: 'Restart', enable: 'Start at boot', disable: 'Don’t start at boot', repair: 'Repair', clean: 'Clean work folder',
  update: 'Update runner',
};
const quickActions: BulkAction[] = ['start', 'stop', 'restart', 'update']; // the rest are under More
const interruptsJobs = (action: BulkAction) => ['stop', 'restart', 'repair', 'clean', 'update'].includes(action);

// Every service change shows what it does first; one that can cancel a job needs explicit consent.
function ControlRunner({ runner, verb, onClose }: { runner: LocalRunner; verb: Verb; onClose: (changed: boolean, detail?: string) => void }) {
  const name = runner.record.request.name;
  const [plan, setPlan] = useState<ReviewItem[]>();
  const [policy, setPolicy] = useState<JobPolicy>(jobUnknown(runner) ? '' : 'wait');
  const { id: waitID, waiting: waitingForJob, follow, stop } = useWaiting();
  const [refused, setRefused] = useState(false); // a job started after the list was read
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const risky = interruptsJobs(verb) && (jobAtRisk(runner) || refused);
  useEffect(() => {
    let current = true;
    (verb === 'clean' ? api.planRunnerClean(name) : api.planRunnerControl(name, verb)).then((items) => { if (current) setPlan(items); }, (failure) => { if (current) setError(message(failure)); });
    return () => { current = false; };
  }, [name, verb]);
  async function apply() {
    setBusy(true);
    setError('');
    try {
      const wait = risky && policy === 'wait' ? waitID : '';
      const force = risky && policy === 'cancel';
      const detail = verb === 'clean' ? await follow(api.cleanRunner(name, force, wait)) : undefined;
      if (verb === 'repair') await follow(api.repairRunner(name, force, wait));
      else if (verb !== 'clean') await follow(api.controlRunner(name, verb, force, wait));
      onClose(true, detail);
    } catch (failure) {
      setError(message(failure));
      setRefused(refused || needsForce(message(failure)));
      setBusy(false);
    }
  }
  return <Dialog size="sm" danger={verb === 'clean' || (risky && policy === 'cancel')} modalHeading={verbs[verb].title + ' ' + name + onComputer()} modalLabel={runner.record.request.target.name}
    primaryButtonText={verbs[verb].button} secondaryButtonText={waitingForJob ? 'Stop waiting' : 'Cancel'} primaryButtonDisabled={busy || !plan || (risky && !policy)}
    onRequestClose={() => { stop(); if (waitingForJob || !busy) onClose(false); }} onRequestSubmit={() => void apply()}>
    <div className="stack">
      {!plan && !error && <InlineLoading description="Reading what this changes…" />}
      {plan && <dl className="details-list" aria-label="What this changes">
        {plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
          <dd>{item.detail}{item.risk && <strong className="risk"> {item.risk}</strong>}</dd></div>)}
      </dl>}
      {verb === 'repair' && <p className="helper">Repair reapplies this runner’s saved settings and keeps the GitHub registration. {authorizes()}</p>}
      {risky && <>
        <InlineNotification kind="warning" lowContrast hideCloseButton title={jobUnknown(runner) ? 'The job state is unknown' : 'A job is running'}
          subtitle="Going ahead now cancels a running job, and GitHub marks it as cancelled." />
        <JobChoice id="control-job" value={policy} onChange={setPolicy} canWait={!jobUnknown(runner)} disabled={busy} cancelText="Cancel the running job and continue" />
      </>}
      {busy && <InlineLoading description={waitingForJob ? 'Waiting for the job to finish…' : verb === 'repair' ? waiting() : 'Working…'} />}
      <ErrorNotice error={error} />
    </div>
  </Dialog>;
}

// One action on several runners under one authorization; each runner reports its own result.
function BulkRunners({ runners: selected, action, version, onClose }: { runners: LocalRunner[]; action: BulkAction; version?: string; onClose: (changed: boolean) => void }) {
  const [policy, setPolicy] = useState<JobPolicy>('leave');
  const force = policy === 'cancel';
  const { id: waitID, waiting: waitingForJob, follow, stop } = useWaiting();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [results, setResults] = useState<{ name: string; error: string; text?: string }[]>();
  // An update never takes a runner back to an older version; only its own dialog can do that.
  const ahead = action === 'update' && version ? selected.filter((runner) => newer(installedVersion(runner), version)) : [];
  const runners = selected.filter((runner) => !ahead.includes(runner));
  const names = runners.map((runner) => runner.record.request.name);
  const count = `${names.length} ${names.length === 1 ? 'runner' : 'runners'}`;
  const atRisk = interruptsJobs(action) ? runners.filter(jobAtRisk).map((runner) => runner.record.request.name) : [];
  // Consent covers the jobs shown when it was given; a job that starts later needs it again.
  const risk = atRisk.join('\n');
  useEffect(() => setPolicy((value) => value === 'cancel' ? 'leave' : value), [risk]);
  async function apply() {
    setBusy(true);
    setError('');
    try {
      const reply = await follow(api.bulkRunners(action, names, force, '', policy === 'wait' ? waitID : ''));
      setResults(names.map((name, i) => ({ name, text: reply?.[i]?.text, error: reply?.[i] ? reply[i].error ?? '' : 'No result was reported' })));
    } catch (failure) {
      setError(message(failure) + (policy === 'wait' ? ' Runners changed before that stay changed; the list shows them.' : ''));
    } finally {
      setBusy(false);
    }
  }
  const close = () => { if (waitingForJob) stop(); else if (!busy) onClose(Boolean(results || error)); };
  return <Dialog size="sm" danger={force && !results} modalHeading={`${bulkTitles[action]}: ${count}${onComputer()}`} primaryButtonText={results ? 'Done' : 'Apply to ' + count}
    secondaryButtonText={results ? '' : waitingForJob ? 'Stop waiting' : 'Cancel'} primaryButtonDisabled={busy || !names.length} onRequestClose={close} onRequestSubmit={() => results ? close() : void apply()}>
    <div className="stack">
      {results ? <div role="status" aria-label="Results"><dl className="details-list">
        {results.map((item) => <div key={item.name} className="details-row"><dt>{item.name}</dt>
          <dd>{item.error ? <LongText><strong className="risk">Failed</strong> · {item.error}</LongText> : item.text ? 'Done · ' + item.text : 'Done'}</dd></div>)}
      </dl></div> : <>
        <p>{names.join(', ')}</p>
        {action === 'update' && <p>Installs runner version {version ?? 'pinned by this app'}. The replaced version is kept for rollback.</p>}
        {action === 'clean' && <p>Deletes checkouts, downloaded actions and temporary files that jobs left. Tool caches, registrations and settings stay.</p>}
        {ahead.length > 0 && <p>Left unchanged, because they have a newer version: {ahead.map((runner) => runner.record.request.name).join(', ')}.</p>}
        <p className="helper">{authorizes()} Each runner is changed and recorded on its own, and one failure doesn’t stop the others.</p>
        {atRisk.length > 0 && <InlineNotification kind="warning" lowContrast hideCloseButton title="Jobs may be running"
          subtitle={`${atRisk.join(', ')}: running a job, or the job state is unknown. These are left unchanged unless you choose otherwise.`} />}
        {interruptsJobs(action) && <JobChoice id="bulk-job" value={policy} onChange={setPolicy} disabled={busy} leaveText="Leave runners with a job unchanged" cancelText="Cancel any running job on these runners and continue" />}
      </>}
      {busy && <InlineLoading description={waitingForJob ? 'Changing them one after the other, and waiting for jobs to finish…' : waiting()} />}
      <ErrorNotice error={error} />
    </div>
  </Dialog>;
}

const serviceTag = (runner: LocalRunner) => !runner.service.installed ? <Tag size="sm" type="red">Not installed</Tag>
  : runner.service.running ? (runner.service.busy ? <Tag size="sm" type="blue">Running a job</Tag> : <Tag size="sm" type="green">Running</Tag>)
  : <Tag size="sm" type="gray">Stopped</Tag>;

// One answer to "does this runner take jobs?", from the service here and what GitHub reports.
type RunnerState = { text: string; tag: 'red' | 'gray' | 'blue' | 'green'; detail?: string; attention?: boolean };
// The chosen account has no access to the runner's repository or organization, as for one added with
// a registration token. That says nothing about the runner. Matches githubapi's AccessError texts.
const hiddenFromAccount = ({ problem }: LocalRunner) => /^GitHub: .*(missing or hidden from this credential|policy prevents access)/.test(problem ?? '');
// Why GitHub's side is unknown, in plain words. Matches githubapi's AccessError texts and Go's network errors.
const githubReasons: [RegExp, string][] = [
  [/invalid, expired or revoked/, 'The chosen GitHub account’s sign-in has expired or was revoked. Connect it again under Accounts.'],
  [/rate limited/, 'GitHub is limiting requests from the chosen account for now. Try again in a few minutes.'],
  [/SAML SSO/, 'The organization requires single sign-on. Authorize the chosen account’s token for it on GitHub.'],
  [/organization must approve/, 'The organization has not approved the chosen account’s token yet. Ask one of its owners.'],
  [/dial tcp|no such host|deadline exceeded|timeout|connection re/i, 'GitHub could not be reached. Check this computer’s internet connection.'],
];
export const knownReason = (problem: string) => githubReasons.find(([match]) => match.test(problem))?.[1];
const githubReason = (problem: string) => knownReason(problem) ?? `Its status on GitHub could not be read. ${problem}`;
function statusOf(runner: LocalRunner): RunnerState {
  const hidden = hiddenFromAccount(runner);
  const { record, service, github } = runner;
  if (damaged(runner)) return { text: 'Record damaged', tag: 'red', detail: runner.problem, attention: true };
  if (wasRemoved(runner)) return { text: 'Removed', tag: 'gray', detail: runner.problem };
  const problem = hidden ? undefined : runner.problem;
  // Only GitHub's side is unknown then, such as while GitHub can't be reached.
  const unread = problem?.startsWith('GitHub: ');
  if (record.request.jit && service.installed && !service.running && !problem) return { text: 'Just in time', tag: 'gray', detail: 'Serves jobs while ghrunner runner jit runs.' };
  if (!record.registered && !record.request.jit || !record.installed) return { text: 'Not set up', tag: 'red', detail: problem || 'Setup did not finish.', attention: true };
  if (!service.installed) return { text: 'Service missing', tag: 'red', detail: problem || 'Repair installs its service again.', attention: true };
  if (service.running && service.busy) return { text: 'Running a job', tag: 'blue', detail: problem, attention: !!problem };
  if (droppedByGitHub(runner)) return { text: 'Not on GitHub', tag: 'red', detail: 'GitHub no longer has this runner, so it gets no jobs. Register it again.', attention: true };
  if (problem && !unread) return { text: 'Needs attention', tag: 'red', detail: problem, attention: true };
  if (!service.running) return { text: 'Stopped', tag: 'gray', detail: 'Takes no jobs until you start it.' };
  if (unread) return { text: 'Running', tag: 'green', detail: githubReason(problem!), attention: true };
  if (hidden) return { text: 'Running', tag: 'green', detail: `Runs on this computer. Its status on GitHub is unknown: only an admin of ${record.request.target.name} can see it, and the chosen account isn’t one.` };
  if (!github) return { text: 'Running', tag: 'green', detail: 'Choose a GitHub account to see whether GitHub reaches it.' };
  if (github.status !== 'online') return { text: 'Not connected', tag: 'red', detail: 'It runs here, but GitHub reports it offline.', attention: true };
  return { text: 'Ready', tag: 'green', detail: 'Waiting for jobs.' };
}

function RunnerStatus({ runner }: { runner: LocalRunner }) {
  const { text, tag, detail, attention } = statusOf(runner);
  return <><Tag size="sm" type={tag}>{text}</Tag>
    {detail && <LongText className={'cell-detail' + (attention ? ' cell-detail--warning' : '')}>{detail}</LongText>}
    {runner.service.running && !runner.service.start_at_boot && <span className="cell-detail">Doesn’t start at boot.</span>}</>;
}

export function summary(runners: LocalRunner[]) {
  const states = runners.map(statusOf);
  const count = (text: string, match: (state: RunnerState) => unknown) => { const n = states.filter(match).length; return n ? [`${n} ${text}`] : []; };
  return [...count('running a job', (state) => state.text === 'Running a job'), ...count('ready', (state) => state.text === 'Ready'), ...count('running', (state) => state.text === 'Running'),
    ...count('stopped', (state) => state.text === 'Stopped'), ...count(states.filter((state) => state.attention).length === 1 ? 'needs attention' : 'need attention', (state) => state.attention)].join(' · ');
}

function githubState(runner: LocalRunner, profile: string) {
  if (legacyTarget(runner.record.request.target)) return <Tag size="sm" type="red">Unsupported target</Tag>;
  if (!runner.record.registered) return <Tag size="sm" type="gray">Not registered</Tag>;
  if (!runner.github) return <span className="cell-detail">{profile ? 'Unknown' : 'Choose an account'}</span>;
  return runner.github.busy ? <Tag size="sm" type="blue">Busy</Tag> : runner.github.status === 'online' ? <Tag size="sm" type="green">Online</Tag> : <Tag size="sm" type="gray">Offline</Tag>;
}

// One place for everything about a runner: its state, jobs, logs, access and settings.
function RunnerPage({ runner, all, os, refresh, turn, others, account: chosen, update, onAction, onRenamed }: {
  runner: LocalRunner; all: LocalRunner[]; os: string; refresh: ReactNode; turn: number; others: string[]; account: string; update: string; onAction: (kind: Verb | 'labels' | 'register' | 'resume' | 'update' | 'rollback' | 'rename' | 'remove', target?: string) => void; onRenamed: (to: string, text: string) => void;
}) {
  const { record, service, github } = runner;
  const r = record.request;
  const account = hiddenFromAccount(runner) ? '' : chosen; // it can't act on this runner, so offer tokens instead
  const [tab, setTab] = useState(0);
  const [logs, setLogs] = useState(0); // reading logs asks for administrator authorization, so only on request
  const legacy = legacyTarget(r.target);
  if (damaged(runner)) return <>
    <div className="runner-status" role="group" aria-label="Status"><RunnerStatus runner={runner} /></div>
    <p>Only its name is known, so all the app can do is remove its service and files.</p>
    <div className="toolbar"><Button size="md" kind="danger--tertiary" onClick={() => onAction('remove')}>{'Remove from ' + here() + '…'}</Button>{refresh}</div>
  </>;
  return <>
    {legacy && <InlineNotification kind="warning" lowContrast hideCloseButton title="Registered on a target this version doesn’t manage"
      subtitle="It keeps running and can be stopped, repaired or removed here. Unregister it on that host’s runner settings page." />}
    <div className="runner-status" role="group" aria-label="Status"><RunnerStatus runner={runner} /></div>
    <div className="toolbar">
      {!record.registered && runner.problem && !legacy && <Button size="md" onClick={() => onAction('resume')}>Finish setup…</Button>}
      {droppedByGitHub(runner) && !legacy && <Button size="md" onClick={() => onAction('register')}>Register again…</Button>}
      {update && <Button size="md" onClick={() => onAction('update', update)}>Update runner…</Button>}
      {service.running ? <Button size="md" kind="tertiary" onClick={() => onAction('stop')}>Stop…</Button>
        : <Button size="md" kind="tertiary" disabled={!service.installed} onClick={() => onAction('start')}>Start…</Button>}
      <Button size="md" kind="ghost" disabled={!service.installed} onClick={() => onAction('restart')}>Restart…</Button>
      <Button size="md" kind="ghost" disabled={!account || !github || legacy} onClick={() => onAction('labels')}>Edit labels</Button>
      {refresh}
    </div>
    <Tabs selectedIndex={tab} onChange={({ selectedIndex }) => setTab(selectedIndex)}><TabList aria-label="Runner details">
      <Tab>Overview</Tab><Tab>Jobs</Tab><Tab>Logs</Tab><Tab>Settings</Tab>
    </TabList><TabPanels>
      <TabPanel><dl className="details-list">
        <dt>Registered to</dt><dd>{r.target.scope === 'org' ? 'Organization ' : r.target.scope === 'repo' ? 'Repository ' : 'Enterprise '}{r.target.name}{legacy && ' on ' + r.target.host}</dd>
        <dt>Service</dt><dd>{serviceTag(runner)} {service.start_at_boot ? 'Starts at boot' : 'Doesn’t start at boot'}</dd>
        <dt>On GitHub</dt><dd>{githubState(runner, account)}{github && ' · runner ID ' + github.id}</dd>
        <dt>Labels</dt><dd><LongText>{labelsOf(runner).join(', ') + (github ? '' : ' (as saved here)')}</LongText></dd>
        {!legacy && r.target.scope === 'org' && <><dt>Runner group</dt><dd>{r.group || 'Default'}</dd></>}
        <dt>Runner version</dt><dd>{installedVersion(runner) || 'Unknown'}{update && <> <Tag size="sm" type="blue">Update available: {update}</Tag></>}{record.previous_runner_version && ` · ${record.previous_runner_version} kept for rollback`}{r.disable_update ? ' · automatic updates off' : ''}</dd>
        <dt>Kind</dt><dd>{r.ephemeral ? 'Ephemeral: takes one job, then unregisters' : r.jit ? 'Just-in-time: serve jobs with ghrunner runner jit' : 'Persistent'}</dd>
      </dl>
        <h2 className="section-heading">Access and security</h2>
        <dl className="details-list">
        <dt>Operating-system user</dt><dd>{r.user}{record.user_created ? ' · created by setup' : ' · existed before setup'}{others.length ? ' · shared with ' + others.join(', ') : ''}</dd>
        <dt>Profile</dt><dd>{r.profile === 'standard' ? 'Standard' : 'Restricted: no login, SSH, SFTP or sudo'}</dd>
        <dt>Work folder</dt><dd>{r.workspace || 'Default'}{record.workspace_created ? ' · created by setup' : ''}</dd>
        <dt>Extra folders</dt><dd>{r.folders?.length ? r.folders.map((folder) => `${folder.path} (${folder.access === 'write' ? 'read and write' : 'read only'})`).join(', ') : 'None'}</dd>
        <dt>Docker</dt><dd>{!r.docker ? 'No access' : r.docker_rootful ? 'Rootful (docker group): administrator-equivalent' : 'Rootless: its own daemon as the runner user'}</dd>
        <dt>Outbound network</dt><dd>{r.outbound === 'web' ? 'Ports 53, 80 and 443 only; destinations aren’t filtered' : 'Not limited'}</dd>
        {r.env && <><dt>Variables for jobs</dt><dd><LongText>{Object.keys(r.env).join(', ')}</LongText></dd></>}
        {(r.cpu_percent || r.memory_mb) && <><dt>Limits</dt><dd>{[r.cpu_percent && `${r.cpu_percent / 100} processors`, r.memory_mb && `${r.memory_mb / 1024} GiB of memory`].filter(Boolean).join(' and ')}</dd></>}
        {(record.controls ?? []).map((item) => <div key={item.name} className="details-row"><dt>{item.name}</dt>
          <dd><strong className={item.available && !item.enforced ? 'risk' : undefined}>{!item.available ? 'Not available' : item.enforced ? 'In force' : 'Not in force'}</strong> · {item.detail}</dd></div>)}
        {!record.controls?.length && <><dt>Security controls</dt><dd>Not checked yet. Repair the runner to check them.</dd></>}
      </dl>
      </TabPanel>
      <TabPanel>{tab === 1 && (r.target.scope !== 'repo' || legacy ? <p>GitHub lists recent jobs for repository runners only. This one serves {r.target.name}.</p>
        : !account ? <p>Choose a GitHub account in the bar at the top to read recent jobs.</p> : <JobsView key={account} runner={runner} account={account} turn={turn} />)}</TabPanel>
      <TabPanel><div className="stack">
        <div><Button size="sm" kind="tertiary" onClick={() => setLogs(logs + 1)}>{logs ? 'Read again' : 'Read logs'}</Button></div>
        {/* On this computer each read asks for authorization, so only the button reads again. */}
        {logs ? <LogsView key={logs} name={r.name} turn={here() === 'this computer' ? 0 : turn} /> : <p className="description">{here() === 'this computer' ? 'Reading logs asks for administrator authorization.' : 'Logs are read as an administrator.'}</p>}
      </div></TabPanel>
      <TabPanel>
        <RunnerSettings runner={runner} all={all} linux={os === 'linux'} profile={account} onRenamed={onRenamed} />
        <section className="ops-panel" aria-label="Maintenance">
          <h2 className="section-heading">Maintenance</h2>
          <div className="toolbar">
            <Button size="sm" kind="tertiary" disabled={legacy && !record.registered} onClick={() => record.registered ? onAction('repair') : onAction('resume')}>{record.registered ? 'Repair…' : 'Finish setup…'}</Button>
            <Button size="sm" kind="tertiary" disabled={!service.installed && !service.start_at_boot} onClick={() => onAction(service.start_at_boot ? 'disable' : 'enable')}>{service.start_at_boot ? 'Don’t start at boot…' : 'Start at boot…'}</Button>
            <Button size="sm" kind="tertiary" disabled={legacy} onClick={() => onAction('rename')}>Rename…</Button>
            <Button size="sm" kind="tertiary" disabled={legacy || !record.registered || r.jit} onClick={() => onAction('register')}>Register again…</Button>
            <Button size="sm" kind="tertiary" disabled={!record.workspace_created || !record.installed} onClick={() => onAction('clean')}>Clean work folder…</Button>
            <Button size="sm" kind="tertiary" disabled={!record.installed} onClick={() => onAction('update')}>Change runner version…</Button>
            {record.previous_runner_version && <Button size="sm" kind="tertiary" onClick={() => onAction('rollback')}>Roll back to {record.previous_runner_version}…</Button>}
          </div>
          <p className="helper">Last changed {new Date(record.updated).toLocaleString()}. {record.registered ? 'Registered on GitHub.' : 'Not registered.'} {record.installed ? 'Service installed.' : 'Service not installed.'}</p>
          {record.steps?.length > 0 && <StepList steps={record.steps} label="Last setup or repair" />}
          <h2 className="section-heading">Remove</h2>
          <p>Stops the runner and deletes it from {here()}. You choose what happens to its user, work folder and GitHub registration.</p>
          <Button size="sm" kind="danger--tertiary" onClick={() => onAction('remove')}>{'Remove from ' + here() + '…'}</Button>
        </section>
      </TabPanel>
    </TabPanels></Tabs>
  </>;
}

// Each refresh asks GitHub about every runner, so the wait grows with the list: at most 1,200 lookups an hour.
const refreshDelay = (runners: number, account: string) => Math.max(30, account ? runners * 3 : 0) * 1000;

export function LocalRunners({ profiles, profile, addRequest, connect, name, open }: {
  profiles: Account[]; profile: string; addRequest?: 'default' | 'token'; connect: () => void;
  name: string; open: (name: string) => void; // the runner whose page is shown, or '' for the list
}) {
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
  const [bulk, setBulk] = useState<{ action: BulkAction | 'labels' | 'remove'; names: string[]; runners: LocalRunner[] }>();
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
  useAfterChange(reload);
  const closed = (label?: string) => (changed: boolean, detail?: string) => {
    const runner = action?.runner.record.request.name;
    setAction(undefined);
    if (changed && label && runner) setNotice(label + ': ' + runner + (detail ? '. ' + detail + '.' : ''));
  };
  // Shows the new name at once; the page would say the runner is gone until the list is read again.
  const openPage = useRef(name); // the page now open, for changes that finish after leaving it
  useEffect(() => { openPage.current = name; return () => { openPage.current = ''; }; }, [name]);
  function renamed(from: string, to: string, text: string) {
    setItems((all) => all?.map((item) => item.record.request.name === from ? { ...item, record: { ...item.record, request: { ...item.record.request, name: to } } } : item));
    setSelected((all) => all.filter((item) => item !== from));
    setNotice(text);
    if (openPage.current === from) open(to);
  }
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
  const outdated = (items ?? []).filter((runner) => updateFor(runner, defaults?.runner_version));
  const change = (action: BulkAction | 'labels' | 'remove', runners: LocalRunner[]) => { setNotice(''); setBulk({ action, runners, names: runners.map((runner) => runner.record.request.name) }); };
  const bulkRunners = (items ?? []).filter((runner) => bulk?.names.includes(runner.record.request.name));
  const bulkClosed = (changed: boolean) => { setBulk(undefined); if (changed) setSelected([]); };
  const visibleNames = visible.map((runner) => runner.record.request.name);
  const visibleChosen = visibleNames.filter((name) => selected.includes(name)).length;
  const unsupported = defaults ? !defaults.supported : false;
  const runner = name ? items?.find((item) => item.record.request.name === name) : undefined;
  const refresh = <>
    <Button size="md" kind="ghost" renderIcon={Renew} onClick={reload}>Refresh</Button>
    {updated && <span className="cell-detail">Updated {updated.toLocaleTimeString()}</span>}
  </>;
  const messages = <>
    <ErrorNotice error={error} title={'Couldn’t read the runners on ' + here()} />
    {error && <div><Button size="md" kind="tertiary" onClick={reload}>Try again</Button></div>}
    {notice && <p role="status" className="feedback">{notice}</p>}
    {!items && !error && <InlineLoading description={'Reading runners on ' + here() + '…'} />}
  </>;
  const list = <>
    <div className="toolbar">
      {!(items && items.length === 0) && <Button size="md" renderIcon={Add} disabled={unsupported} onClick={() => setAdding('default')}>Add runner</Button>}
      {outdated.length > 0 && <Button size="md" kind="tertiary" onClick={() => change('update', outdated)}>{`Update all (${outdated.length})…`}</Button>}
      {refresh}
    </div>
    {defaults && !defaults.supported && <InlineNotification kind="info" lowContrast hideCloseButton title={'Setup isn’t available on ' + here()} subtitle={defaults.reason} />}
    {messages}
    {items && items.length === 0 && <EmptyState title={'No runners on ' + here() + ' yet'}>
      <p>A runner registers with a repository or organization on github.com and runs its jobs on {here()}, as a service under its own restricted user.</p>
      <ul className="plain-list">
        <li><strong>Add runner with a token</strong>: copy a one-hour registration token from the runner settings page on GitHub. No account is saved.</li>
        <li><strong>Connect GitHub account</strong>: pick targets from a list, and manage labels, groups and removal from here.</li>
      </ul>
      <div className="toolbar">
        <Button size="md" renderIcon={Add} disabled={unsupported} onClick={() => setAdding('token')}>Add runner with a token</Button>
        {!profiles.length && <Button size="md" kind="tertiary" onClick={connect}>Connect GitHub account</Button>}
      </div>
    </EmptyState>}
    {items && items.length > 0 && <TableContainer title={'Runners on ' + here()} description={summary(items)}>
      <TableToolbar aria-label="runners table toolbar"><TableToolbarContent>
        <TableToolbarSearch persistent labelText="Search runners" placeholder="Search runners" onChange={(_, value) => { setFilter(value ?? ''); setPage(1); }} />
      </TableToolbarContent></TableToolbar>
      <div className="toolbar bulk-bar" role="group" aria-label="Change selected runners">
        <span className="helper">{chosen.length ? `${chosen.length} selected:` : 'Select runners to change them together:'}</span>
        {quickActions.map((name) => <Button key={name} size="sm" kind="ghost" disabled={!chosen.length} onClick={() => change(name, chosen)}>{bulkTitles[name] + '…'}</Button>)}
        <MenuButton label="More" kind="ghost" size="sm" menuAlignment="bottom-end" disabled={!chosen.length}>
          {(Object.keys(bulkTitles) as BulkAction[]).filter((name) => !quickActions.includes(name)).map((name) =>
            <MenuItem key={name} label={bulkTitles[name] + '…'} onClick={() => change(name, chosen)} />)}
          <MenuItem label="Edit labels…" disabled={!profile} onClick={() => change('labels', chosen)} />
          <MenuItemDivider />
          <MenuItem kind="danger" label="Remove…" onClick={() => change('remove', chosen)} />
        </MenuButton>
      </div>
      <Table size="md">
        <TableHead><TableRow>
          <TableSelectAll id="select-page" name="select-page" aria-label="Select all runners on this page" disabled={!visible.length}
            checked={visible.length > 0 && visibleChosen === visible.length} indeterminate={visibleChosen > 0 && visibleChosen < visible.length}
            onSelect={() => setSelected(visibleChosen === visible.length ? selected.filter((name) => !visibleNames.includes(name)) : [...new Set([...selected, ...visibleNames])])} />
          <TableHeader>Runner</TableHeader><TableHeader>Status</TableHeader>
          <TableHeader>Version</TableHeader><TableHeader className="labels-cell">Labels</TableHeader><TableHeader className="setup-cell">Runs as</TableHeader>
          <TableHeader>Actions</TableHeader></TableRow></TableHead>
        <TableBody>{shown.length === 0 && <TableRow><TableCell colSpan={7}>No runners match the search.</TableCell></TableRow>}
          {visible.map((runner) => {
          const r = runner.record.request;
          const legacy = legacyTarget(r.target);
          const canRemote = Boolean(profile && runner.github && !legacy);
          const update = updateFor(runner, defaults?.runner_version);
          return <TableRow key={r.name}>
            <TableSelectRow id={'select-' + r.name} name={'select-' + r.name} aria-label={'Select ' + r.name} checked={selected.includes(r.name)}
              onSelect={() => setSelected(selected.includes(r.name) ? selected.filter((name) => name !== r.name) : [...selected, r.name])} />
            <TableCell><button type="button" id={'runner-' + r.name} className="link-button runner-name" onClick={() => open(r.name)}>{r.name}</button>
              <span className="cell-detail cell-detail--clamped" title={r.target.name}>{legacy ? r.target.host + '/' : ''}{r.target.name}</span>
              {legacy && <button type="button" className="link-button cell-detail" onClick={() => void Browser.OpenURL(migrationGuide)}>How to migrate this runner</button>}</TableCell>
            <TableCell className="status-cell"><RunnerStatus runner={runner} /></TableCell>
            <TableCell className="short-cell">{installedVersion(runner) || 'Unknown'}
              {update && <span className="cell-detail cell-detail--warning">Update available: {update}</span>}</TableCell>
            <TableCell className="labels-cell"><LongText className="cell-detail">{labelsOf(runner).join(', ')}</LongText></TableCell>
            <TableCell className="setup-cell">{r.user}<span className="cell-detail">{!r.docker ? 'No Docker' : r.docker_rootful ? 'Rootful Docker' : 'Rootless Docker'}{' · '}
              {runner.service.start_at_boot ? 'starts at boot' : 'doesn’t start at boot'}</span></TableCell>
            <TableCell className="actions-cell">
              <div className="toolbar" role="group" aria-label={'Actions for ' + r.name}>
              {!runner.record.registered && runner.problem && !legacy && !damaged(runner) &&
                <Button size="sm" kind="tertiary" onClick={() => setAction({ kind: 'resume', runner })}>Finish setup…</Button>}
              {droppedByGitHub(runner) && !legacy && <Button size="sm" kind="tertiary" onClick={() => { setNotice(''); setAction({ kind: 'register', runner }); }}>Register again…</Button>}
              {update && <Button size="sm" kind="tertiary" onClick={() => { setNotice(''); setAction({ kind: 'update', runner, target: update }); }}>Update…</Button>}
              {runner.record.registered && !runner.service.installed && <Button size="sm" kind="tertiary" onClick={() => control(runner, 'repair')}>Repair…</Button>}
              {!update && runner.record.registered && !r.jit && runner.service.installed && !runner.service.running && <Button size="sm" kind="tertiary" onClick={() => control(runner, 'start')}>Start…</Button>}
              {!update && runner.service.running && <Button size="sm" kind="ghost" onClick={() => control(runner, 'stop')}>Stop…</Button>}
              <MenuButton label="Actions" kind="ghost" size="sm" menuAlignment="bottom-end" ref={(element: HTMLDivElement | null) =>
                element?.querySelector('.cds--menu-button__trigger')?.setAttribute('aria-describedby', 'runner-' + r.name)}>
                <MenuItem label="Open" onClick={() => open(r.name)} />
                <MenuItem label="Logs…" disabled={!runner.record.installed} onClick={() => setAction({ kind: 'logs', runner })} />
                <MenuItem label="Recent jobs…" disabled={!canRemote || r.target.scope !== 'repo'} onClick={() => setAction({ kind: 'jobs', runner })} />
                <MenuItemDivider />
                {runner.service.running ? <MenuItem label="Stop…" onClick={() => control(runner, 'stop')} />
                  : <MenuItem label="Start…" disabled={!runner.service.installed} onClick={() => control(runner, 'start')} />}
                <MenuItem label="Restart…" disabled={!runner.service.installed} onClick={() => control(runner, 'restart')} />
                <MenuItem label={runner.service.start_at_boot ? 'Don’t start at boot…' : 'Start at boot…'} disabled={!runner.service.installed && !runner.service.start_at_boot}
                  onClick={() => control(runner, runner.service.start_at_boot ? 'disable' : 'enable')} />
                <MenuItemDivider />
                <MenuItem label="Edit labels" disabled={!canRemote} onClick={() => setAction({ kind: 'labels', runner })} />
                <MenuItem label="Rename…" disabled={legacy || damaged(runner)} onClick={() => { setNotice(''); setAction({ kind: 'rename', runner }); }} />
                <MenuItem label={runner.record.registered ? 'Repair…' : 'Finish setup…'} disabled={!runner.record.registered && (legacy || damaged(runner))} onClick={() => runner.record.registered
                  ? control(runner, 'repair') : setAction({ kind: 'resume', runner })} />
                <MenuItem label="Clean work folder…" disabled={!runner.record.workspace_created || !runner.record.installed} onClick={() => control(runner, 'clean')} />
                <MenuItem label="Change runner version…" disabled={!runner.record.installed} onClick={() => { setNotice(''); setAction({ kind: 'update', runner }); }} />
                {runner.record.previous_runner_version && <MenuItem label={`Roll back to ${runner.record.previous_runner_version}…`} onClick={() => { setNotice(''); setAction({ kind: 'rollback', runner }); }} />}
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
  </>;
  return <section className="stack" aria-label={name ? 'Runner ' + name : 'Runners on ' + here()}>
    {!name ? list : <>
      {messages}
      {runner ? <RunnerPage key={name} runner={runner} all={items ?? []} os={defaults?.os ?? ''} refresh={refresh} turn={request} others={sharedWith(name, runner.record.request.user)} account={profile} update={updateFor(runner, defaults?.runner_version)} onRenamed={(to, text) => renamed(name, to, text)}
        onAction={(kind, target) => kind in verbs ? control(runner, kind as Verb) : setAction({ kind: kind as 'labels' | 'register' | 'resume' | 'update' | 'rollback' | 'rename' | 'remove', runner, target })} />
        : items && <EmptyState title={'This runner isn’t on ' + here()}>
          <p>It may have been removed.</p>
          <div className="toolbar"><Button size="md" kind="tertiary" onClick={() => open('')}>Show all runners</Button></div>
        </EmptyState>}
    </>}
    {adding && !unsupported && <AddRunner profiles={profiles} activeAccount={profile} mode={adding} onClose={() => setAdding(undefined)} />}
    {bulk?.action === 'labels' ? <BulkLabels account={profile} onClose={bulkClosed} skipped={bulkRunners.filter((runner) => !runner.github || legacyTarget(runner.record.request.target)).map((runner) => runner.record.request.name)}
      runners={bulkRunners.flatMap(({ github, record: { request: { name, target } } }) => github && !legacyTarget(target) ? [{ id: String(github.id), name, scope: target.scope, target: target.name, labels: github.labels }] : [])} />
      : bulk?.action === 'remove' ? <BulkRemove runners={bulk.runners} account={profile} onClose={bulkClosed} />
      : bulk && <BulkRunners action={bulk.action} version={defaults?.runner_version} runners={bulkRunners} onClose={bulkClosed} />}
    {(action?.kind === 'logs' || action?.kind === 'jobs') && <Dialog passiveModal hasScrollingContent modalHeading={(action.kind === 'logs' ? 'Logs of ' : 'Recent jobs of ') + action.runner.record.request.name + onComputer()} onRequestClose={() => setAction(undefined)}>
      <div className="stack">{action.kind === 'logs' ? <LogsView name={action.runner.record.request.name} turn={0} /> : <JobsView runner={action.runner} account={profile} turn={request} />}</div>
    </Dialog>}
    {action?.kind === 'control' && <ControlRunner runner={action.runner} verb={action.verb} onClose={closed(verbs[action.verb].done)} />}
    {action?.kind === 'remove' && <RemoveRunner runner={action.runner} profiles={profiles} onClose={(changed, removed) => { closed()(changed); if (removed && name) open(''); }} />}
    {action?.kind === 'rename' && <RenameRunner runner={action.runner} account={hiddenFromAccount(action.runner) ? '' : profile} onClose={(to, problem) => {
      const from = action.runner.record.request.name;
      setAction(undefined);
      if (to && to !== from) renamed(from, to, problem ?? `Renamed ${from} to ${to}.`);
    }} />}
    {action?.kind === 'register' && <RegisterRunner runner={action.runner} account={hiddenFromAccount(action.runner) ? '' : profile} onClose={(done, changed) => closed(done ? 'Registered again' : undefined)(done || Boolean(changed))} />}
    {action?.kind === 'labels' && <Labels runner={action.runner} account={profile} onClose={() => setAction(undefined)} />}
    {action?.kind === 'resume' && <AddRunner profiles={profiles} activeAccount={profile} initial={action.runner.record.request} onClose={closed()} />}
    {(action?.kind === 'update' || action?.kind === 'rollback') && <RunnerVersion runner={action.runner} rollback={action.kind === 'rollback'} target={action.target}
      onClose={closed(action.kind === 'update' ? 'Updated' : 'Rolled back')} />}
  </section>;
}
