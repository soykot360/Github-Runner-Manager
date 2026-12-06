import { Browser, Events } from '@wailsio/runtime';
import { useEffect, useRef, useState } from 'react';
import {
  Button, Checkbox, InlineLoading, InlineNotification, MenuButton, MenuItem, MenuItemDivider, PasswordInput, RadioButton,
  RadioButtonGroup, Select, SelectItem, Table, TableBody, TableCell, TableContainer, TableHead, TableHeader, TableRow, Tag, TextInput,
} from '@carbon/react';
import { Add, Renew } from '@carbon/icons-react';
import { api } from './backend';
import type {
  Account, FolderGrant, Job, LocalRunner, RemoveOptions, ReviewItem, RunnerDefaults, RunnerPlan, RunnerRequest, SetupStep, TargetInfo,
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
  <li><strong>Registration token</strong>: lets one runner join this repository, organization or enterprise for one hour. It can’t read code or change settings.</li>
  <li><strong>Removal token</strong>: only removes runners from the same place, also for one hour.</li>
  <li><strong>Saved account</strong>: requests those tokens for you and can also change labels, groups and remove runners on GitHub. It needs administrator-level runner permission.</li>
</ul>;

function accountLabel(account: Account) {
  return (account.display_name ? account.display_name + ' (' + account.login + ')' : account.login) + ' · ' + (account.host ?? 'github.com');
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

type Wizard = 'target' | 'runner' | 'access' | 'review' | 'progress';
const wizardSteps: Wizard[] = ['target', 'runner', 'access', 'review'];
const wizardTitles: Record<Wizard, string> = {
  target: 'Where the runner registers', runner: 'Runner settings', access: 'User and permissions', review: 'Review changes', progress: 'Setting up',
};

// initial resumes an unfinished setup with its saved settings; retry needs the same settings.
export function AddRunner({ profiles, initial, onClose }: { profiles: Account[]; initial?: RunnerRequest; onClose: (changed: boolean) => void }) {
  const [page, setPage] = useState<Wizard>('target');
  const [defaults, setDefaults] = useState<RunnerDefaults>();
  const [credential, setCredential] = useState<'token' | 'account'>(profiles.length ? 'account' : 'token');
  const [chosen, setAccount] = useState('');
  // Accounts can arrive after the dialog opens: until one is chosen, use the default.
  const account = profiles.some((item) => item.id === chosen) ? chosen : profiles.find((item) => item.default)?.id ?? profiles[0]?.id ?? '';
  const initialURL = initial ? 'https://' + initial.target.host + (initial.target.scope === 'enterprise' ? '/enterprises/' : '/') + initial.target.name : '';
  const [url, setURL] = useState(initialURL);
  const [info, setInfo] = useState<TargetInfo>();
  const [choices, setChoices] = useState<Resource[]>([]);
  const [discovering, setDiscovering] = useState(false);
  const [name, setName] = useState(initial?.name ?? '');
  const [labels, setLabels] = useState(initial?.labels?.join(', ') ?? '');
  const [group, setGroup] = useState(initial?.group ?? '');
  const [groups, setGroups] = useState<string[]>();
  const [ephemeral, setEphemeral] = useState(initial?.ephemeral ?? false);
  const [disableUpdate, setDisableUpdate] = useState(initial?.disable_update ?? false);
  const [startAtBoot, setStartAtBoot] = useState(initial?.start_at_boot ?? true);
  const [existing, setExisting] = useState(initial ? !initial.create_user : false);
  const [user, setUser] = useState(initial?.user ?? '');
  const [workspace, setWorkspace] = useState(initial?.workspace ?? '');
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
  const host = profiles.find((item) => item.id === account)?.host ?? 'github.com';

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
      group: info.target.scope === 'repo' ? '' : group.trim(), ephemeral, disable_update: disableUpdate,
      user: user.trim() || (existing ? '' : info.default_user ?? ''), create_user: !existing,
      workspace: workspace.trim(), folders: folders.filter((folder) => folder.path.trim()), start_at_boot: startAtBoot,
      profile, docker: docker !== 'none', docker_rootful: docker === 'rootful', outbound: outbound ? 'web' : '',
    };
  }

  async function next() {
    setError('');
    try {
      if (page === 'target') {
        const parsed = await api.parseRunnerTarget(url, runnerName);
        if (credential === 'account' && parsed.target.host !== host) throw new Error(`The selected account is for ${host}. Choose an account for ${parsed.target.host} or use a registration token.`);
        setInfo(parsed);
        setPage('runner');
      } else if (page === 'runner') {
        setInfo(await api.parseRunnerTarget(url, runnerName));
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
    const secret = token;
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
  const needsToken = credential === 'token' && !registered;
  const canContinue = page === 'target' ? Boolean(url.trim()) && (credential === 'token' || Boolean(account))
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
          onChange={(value) => setCredential(value as 'token' | 'account')}>
          <RadioButton id="credential-account" value="account" labelText="Use a saved account" disabled={!profiles.length} />
          <RadioButton id="credential-token" value="token" labelText="Paste a registration token from GitHub (no account needed)" />
        </RadioButtonGroup>
        {credential === 'account' && <Select id="runner-account" labelText="Account" value={account} onChange={(event) => setAccount(event.target.value)}>
          {profiles.map((item) => <SelectItem key={item.id} value={item.id} text={accountLabel(item) + (item.default ? ' · default' : '')} />)}
        </Select>}
        {credential === 'account' && <ResourcePicker id="runner-target-picker" label="Choose a repository or organization"
          kind="repositories and organizations" resources={choices} loading={discovering}
          value={choices.some((choice) => url === `https://${host}/${choice.name}`) ? url.replace(`https://${host}/`, '') : ''}
          onChange={(value) => { if (value) setURL(`https://${host}/${value}`); }} />}
        <TextInput id="runner-url" labelText="Repository, organization or enterprise URL" value={url} placeholder="https://github.com/OWNER/REPO"
          helperText="Or enter it here, e.g. https://github.com/OWNER/REPO, https://github.com/ORG or https://HOST/enterprises/NAME."
          onChange={(event) => setURL(event.target.value)} data-modal-primary-focus />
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
          <Checkbox id="runner-boot" labelText="Start when the computer starts" checked={startAtBoot} onChange={(_, { checked }) => setStartAtBoot(checked)} />
          <Checkbox id="runner-ephemeral" labelText="Ephemeral: take one job, then unregister" checked={ephemeral} onChange={(_, { checked }) => setEphemeral(checked)} />
          <Checkbox id="runner-update" labelText="Turn off the runner’s automatic updates" checked={disableUpdate} onChange={(_, { checked }) => setDisableUpdate(checked)}
            helperText={disableUpdate ? 'GitHub only sends jobs to runners within its supported versions; you then update by removing and adding the runner.' : undefined} />
        </fieldset>
        <p className="description">Just-in-time runners aren’t offered: GitHub issues their one-time configuration only through an account, and this app’s services use the standard registration.</p>
      </>}
      {page === 'access' && info && <>
        <RadioButtonGroup legendText="Profile" name="runner-profile" valueSelected={profile} orientation="vertical"
          onChange={(value) => { setProfile(value as 'restricted' | 'standard'); if (value === 'restricted' && docker === 'rootful') setDocker('none'); }}>
          <RadioButton id="runner-profile-restricted" value="restricted" labelText="Restricted service user (recommended): no login, SSH, SFTP or sudo; sandboxed service; rootless Docker only" />
          <RadioButton id="runner-profile-standard" value="standard" labelText="Standard: no SSH denial or service sandbox; allows rootful Docker" />
        </RadioButtonGroup>
        <RadioButtonGroup legendText="Run jobs as" name="runner-user" valueSelected={existing ? 'existing' : 'new'} orientation="vertical"
          onChange={(value) => { setExisting(value === 'existing'); setUser(''); }}>
          <RadioButton id="runner-user-new" value="new" labelText="A new dedicated user (recommended)" />
          <RadioButton id="runner-user-existing" value="existing" labelText="An existing user: checked first for administrator rights, a login shell, a password and sudo rules" />
        </RadioButtonGroup>
        {existing && <p className="description">Runners that share a user share its folder access, Docker access and login and outbound policies. Use separate users for different policies, and separate virtual machines for jobs that must be isolated from each other.</p>}
        <TextInput id="runner-user-name" labelText={existing ? 'Existing user name' : 'New user name'} value={user}
          placeholder={existing ? '' : info.default_user} onChange={(event) => setUser(event.target.value)} />
        <TextInput id="runner-workspace" labelText="Work folder (optional)" value={workspace} placeholder={`${defaults?.base ?? ''}/work/${runnerName}`}
          helperText="Any folder outside home folders and system locations, including another drive. It becomes private to the runner user."
          onChange={(event) => setWorkspace(event.target.value)} />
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
        <Checkbox id="runner-outbound" labelText="Only allow DNS, HTTP and HTTPS ports out (any host)" checked={outbound} disabled={defaults?.os === 'darwin'}
          onChange={(_, { checked }) => setOutbound(checked)}
          helperText={defaults?.os === 'darwin' ? 'Available on Linux and Windows.' : 'Blocks SSH and every other port for the runner user. Hosts aren’t filtered.'} />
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
        {result === 'done' && <p role="status" className="feedback">The runner is set up and connected to GitHub.</p>}
        {result && result !== 'done' && <p>{result === 'cancelled' ? 'Setup stopped.' : 'Setup stopped at the failed step.'} Steps already done are kept. Choose Retry to continue from where it stopped{needsToken ? ' (you’ll need a fresh registration token)' : ''}, or remove the runner to undo them.</p>}
      </>}
      {working && page !== 'progress' && <InlineLoading description="Checking…" />}
      <ErrorNotice error={error} title={page === 'progress' ? 'Setup didn’t finish' : 'Check this step'} />
    </div>
  </Dialog>;
}

function RemoveRunner({ runner, profiles, onClose }: { runner: LocalRunner; profiles: Account[]; onClose: (changed: boolean) => void }) {
  const record = runner.record;
  const host = record.request.target.host;
  const eligible = profiles.filter((item) => (item.host ?? 'github.com') === host);
  const [options, setOptions] = useState<RemoveOptions>({ unregister: record.registered, delete_workspace: false, delete_user: false, force: false });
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
  const url = 'https://' + host + (record.request.target.scope === 'org' ? '/organizations/' + record.request.target.name
    : record.request.target.scope === 'enterprise' ? '/enterprises/' + record.request.target.name : '/' + record.request.target.name) + '/settings/actions/runners';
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
  return <Dialog danger hasScrollingContent modalHeading={'Remove ' + record.request.name} modalLabel={record.request.target.host + '/' + record.request.target.name}
    primaryButtonText={done ? 'Done' : 'Remove runner'} primaryButtonDisabled={working || (!done && !ready)}
    secondaryButtonText={done || working ? '' : 'Cancel'}
    onRequestClose={() => !working && onClose(done || steps.length > 0)}
    onRequestSubmit={() => done ? onClose(true) : void remove()}>
    <div className="stack">
      {!done && <>
        <p>This stops the service, revokes the folder and Docker access setup added and deletes the runner files. To pause instead, close this and choose Stop or Don’t start at boot.</p>
        {runner.service.busy && <InlineNotification kind="warning" lowContrast hideCloseButton title="A job is running" subtitle="Removing now cancels it." />}
        {runner.service.busy && <Checkbox id="remove-force" labelText="Remove anyway and cancel the job" checked={options.force} onChange={(_, { checked }) => setOptions({ ...options, force: checked })} />}
        <Checkbox id="remove-unregister" labelText="Also remove it from GitHub" disabled={!record.registered} checked={options.unregister}
          helperText={record.registered ? 'If you don’t, GitHub keeps listing it as offline until you delete it there.' : 'It isn’t registered.'}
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
      await api.setRunnerLabels(account, target.host, target.scope, target.name, String(github.id), value.split(',').map((label) => label.trim()).filter(Boolean));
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
    void api.runnerJobs(account, target.host, target.name, runner.record.request.name).then(setJobs, (failure) => setError(message(failure)));
  }, [account, target.host, target.name, runner.record.request.name]);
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

type Action = { kind: 'remove' | 'labels' | 'logs' | 'jobs' | 'resume' | 'controls' | 'update' | 'rollback'; runner: LocalRunner }
  | { kind: 'force'; runner: LocalRunner; verb: 'stop' | 'restart' | 'repair'; label: string };

export function LocalRunners({ profiles, profile, addRequest }: { profiles: Account[]; profile: string; addRequest: number }) {
  const [items, setItems] = useState<LocalRunner[]>();
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [working, setWorking] = useState('');
  const [adding, setAdding] = useState(false);
  const [action, setAction] = useState<Action>();
  const [defaults, setDefaults] = useState<RunnerDefaults>();
  const [request, setRequest] = useState(0);
  useEffect(() => { if (addRequest) setAdding(true); }, [addRequest]);
  useEffect(() => { void api.runnerDefaults().then(setDefaults, () => {}); }, []);
  useEffect(() => {
    let active = true;
    setError('');
    api.localRunners(profile).then((result) => { if (active) setItems(result); }, (failure) => { if (active) setError(message(failure)); });
    return () => { active = false; };
  }, [profile, request]);
  const reload = () => setRequest((value) => value + 1);

  async function run(runner: LocalRunner, label: string, operation: () => Promise<unknown>) {
    setWorking(runner.record.request.name);
    setError('');
    setNotice('');
    try {
      await operation();
      setNotice(label + ': ' + runner.record.request.name);
      reload();
    } catch (failure) {
      setError(message(failure));
    } finally {
      setWorking('');
    }
  }
  function control(runner: LocalRunner, verb: string, label: string, force = false) {
    const unknown = Boolean(runner.problem?.startsWith('Could not tell'));
    if (!force && (verb === 'stop' || verb === 'restart' || verb === 'repair') && (runner.service.busy || unknown)) {
      setAction({ kind: 'force', runner, verb, label });
      return;
    }
    void run(runner, label, () => verb === 'repair' ? api.repairRunner(runner.record.request.name, force)
      : api.controlRunner(runner.record.request.name, verb, force));
  }

  const sharedWith = (name: string, user: string) => {
    const others = (items ?? []).filter((item) => item.record.request.user === user && item.record.request.name !== name).map((item) => item.record.request.name);
    return others.length ? ' · user shared with ' + others.join(', ') : '';
  };
  const github = (runner: LocalRunner) => runner.github ? (runner.github.busy ? 'Busy' : runner.github.status === 'online' ? 'Online' : 'Offline')
    : profile ? 'Unknown' : 'Choose an account';
  const accountHost = profiles.find((item) => item.id === profile)?.host ?? 'github.com';
  return <section className="stack" aria-labelledby="local-runners-heading">
    <h2 id="local-runners-heading" className="section-heading">On this computer</h2>
    <div className="toolbar">
      <Button size="md" renderIcon={Add} disabled={defaults ? !defaults.supported : false} onClick={() => setAdding(true)}>Add runner</Button>
      <Button size="md" kind="ghost" renderIcon={Renew} onClick={reload}>Refresh</Button>
      {working && <InlineLoading description={'Working on ' + working + '…'} />}
    </div>
    {defaults && !defaults.supported && <InlineNotification kind="info" lowContrast hideCloseButton title="Local setup isn’t available here" subtitle={defaults.reason} />}
    <ErrorNotice error={error} />
    {notice && <p role="status" className="feedback">{notice}</p>}
    {items && items.length === 0 && <EmptyState title="No runners on this computer yet">
      <p>Add a runner with a saved account or with a registration token from the repository, organization or enterprise settings on GitHub.</p>
      <div><Button size="md" kind="tertiary" renderIcon={Add} disabled={defaults ? !defaults.supported : false} onClick={() => setAdding(true)}>Add runner</Button></div>
    </EmptyState>}
    {items && items.length > 0 && <TableContainer>
      <Table size="md" aria-label="Runners on this computer">
        <TableHead><TableRow><TableHeader>Runner</TableHeader><TableHeader>Service</TableHeader><TableHeader>At startup</TableHeader>
          <TableHeader>GitHub</TableHeader><TableHeader>Actions</TableHeader></TableRow></TableHead>
        <TableBody>{items.map((runner) => {
          const r = runner.record.request;
          const canRemote = Boolean(profile && runner.github && accountHost === r.target.host);
          return <TableRow key={r.name}>
            <TableCell><strong>{r.name}</strong><span className="cell-detail">{r.target.host}/{r.target.name} · runs as {r.user}
              {r.profile === 'standard' ? ' · standard profile' : ' · restricted'}{sharedWith(r.name, r.user)}</span>
              {runner.problem && <span className="cell-detail cell-detail--warning">{runner.problem}</span>}</TableCell>
            <TableCell>{!runner.service.installed ? 'Not installed' : runner.service.running ? (runner.service.busy ? 'Running a job' : 'Running') : 'Stopped'}</TableCell>
            <TableCell>{runner.service.start_at_boot ? 'Starts automatically' : 'Doesn’t start'}</TableCell>
            <TableCell>{github(runner)}</TableCell>
            <TableCell className="actions-cell">
              <div className="toolbar" role="group" aria-label={'Actions for ' + r.name}>
              <MenuButton label="Actions" kind="ghost" size="sm" menuAlignment="bottom-end" disabled={Boolean(working)}>
                {runner.service.running ? <MenuItem label="Stop" onClick={() => control(runner, 'stop', 'Stopped')} />
                  : <MenuItem label="Start" onClick={() => control(runner, 'start', 'Started')} />}
                <MenuItem label="Restart" onClick={() => control(runner, 'restart', 'Restarted')} />
                {runner.service.start_at_boot ? <MenuItem label="Don’t start at boot" onClick={() => control(runner, 'disable', 'Won’t start at boot')} />
                  : <MenuItem label="Start at boot" onClick={() => control(runner, 'enable', 'Starts at boot')} />}
                <MenuItemDivider />
                <MenuItem label="Edit labels" disabled={!canRemote} onClick={() => setAction({ kind: 'labels', runner })} />
                <MenuItem label="Recent jobs" disabled={!canRemote || r.target.scope !== 'repo'} onClick={() => setAction({ kind: 'jobs', runner })} />
                <MenuItem label="Logs" onClick={() => setAction({ kind: 'logs', runner })} />
                <MenuItem label="Security controls" onClick={() => setAction({ kind: 'controls', runner })} />
                <MenuItem label="Change runner version…" disabled={!runner.record.installed} onClick={() => setAction({ kind: 'update', runner })} />
                {runner.record.previous_runner_version && <MenuItem label={'Roll back to ' + runner.record.previous_runner_version + '…'}
                  onClick={() => setAction({ kind: 'rollback', runner })} />}
                <MenuItem label={runner.record.registered ? 'Repair' : 'Finish setup'} onClick={() => runner.record.registered
                  ? control(runner, 'repair', 'Repaired') : setAction({ kind: 'resume', runner })} />
                <MenuItemDivider />
                <MenuItem kind="danger" label="Remove…" onClick={() => setAction({ kind: 'remove', runner })} />
              </MenuButton>
              </div>
            </TableCell>
          </TableRow>;
        })}</TableBody>
      </Table>
    </TableContainer>}
    {!items && !error && <InlineLoading description="Reading runners on this computer…" />}
    {adding && <AddRunner profiles={profiles} onClose={(changed) => { setAdding(false); if (changed) reload(); }} />}
    {action?.kind === 'remove' && <RemoveRunner runner={action.runner} profiles={profiles} onClose={(changed) => { setAction(undefined); if (changed) reload(); }} />}
    {action?.kind === 'labels' && <Labels runner={action.runner} account={profile} onClose={() => { setAction(undefined); reload(); }} />}
    {action?.kind === 'logs' && <Logs name={action.runner.record.request.name} onClose={() => setAction(undefined)} />}
    {action?.kind === 'jobs' && <Jobs runner={action.runner} account={profile} onClose={() => setAction(undefined)} />}
    {action?.kind === 'resume' && <AddRunner profiles={profiles} initial={action.runner.record.request} onClose={(changed) => { setAction(undefined); if (changed) reload(); }} />}
    {action?.kind === 'force' && <Dialog danger size="sm" modalHeading={'A job is running on ' + action.runner.record.request.name}
      primaryButtonText={{ stop: 'Stop', restart: 'Restart', repair: 'Repair' }[action.verb] + ' anyway'} secondaryButtonText="Keep it running"
      onRequestClose={() => setAction(undefined)}
      onRequestSubmit={() => { const { runner, verb, label } = action; setAction(undefined); control(runner, verb, label, true); }}>
      <p>{action.runner.service.busy ? 'A job is running.' : 'The app couldn’t tell whether a job is running.'} {{ stop: 'Stopping', restart: 'Restarting', repair: 'Repairing' }[action.verb]} now cancels a running job, and GitHub marks it as cancelled.</p>
    </Dialog>}
    {(action?.kind === 'update' || action?.kind === 'rollback') && <RunnerVersion runner={action.runner} rollback={action.kind === 'rollback'}
      onClose={(changed) => { setAction(undefined); if (changed) reload(); }} />}
    {action?.kind === 'controls' && <Dialog passiveModal modalHeading={'Security controls of ' + action.runner.record.request.name}
      modalLabel={'Runs as ' + action.runner.record.request.user} onRequestClose={() => setAction(undefined)}>
      {action.runner.record.controls?.length ? <dl className="details-list">
        {action.runner.record.controls.map((item) => <div key={item.name} className="details-row"><dt>{item.name}</dt>
          <dd><strong className={item.available && !item.enforced ? 'risk' : undefined}>{!item.available ? 'Not available' : item.enforced ? 'In force' : 'Not in force'}</strong> · {item.detail}</dd></div>)}
      </dl> : <p>Not checked yet. Repair the runner to check its controls.</p>}
    </Dialog>}
  </section>;
}
