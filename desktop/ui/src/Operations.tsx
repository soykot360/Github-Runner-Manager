import { Fragment, useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import {
  Button, Checkbox, InlineLoading, InlineNotification, NumberInput, PasswordInput, Select, SelectItem, Tab, TabList, TabPanel, TabPanels, Tabs,
  Table, TableBody, TableCell, TableContainer, TableHead, TableHeader, TableRow, Tag, TextArea, TextInput,
} from '@carbon/react';
import { accountLabel, api } from './backend';
import type {
  Account, AccessView, AdoptCandidate, Check, FleetChange, FolderGrant, Health, LocalRunner, RestoreReport, RunnerPlan, RunnerRequest, ToolState, WorkflowRun,
} from './backend';
import { StepList, settingsURL, useProgress } from './Runners';
import { Dialog, EmptyState, ErrorNotice, message } from './ui';

type Props = { profiles: Account[]; profile: string };

const gib = (bytes: number) => (bytes / 2 ** 30).toFixed(1) + ' GiB';
const labelList = (text: string) => text.split(',').map((label) => label.trim()).filter(Boolean);

// One operation at a time per panel, with its error.
function useOperation() {
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const running = useRef(false);
  const run = useCallback(async (label: string, action: () => Promise<unknown>) => {
    if (running.current) return false;
    running.current = true;
    setBusy(label);
    setError('');
    try {
      await action();
      return true;
    } catch (failure) {
      setError(message(failure));
      return false;
    } finally {
      running.current = false;
      setBusy('');
    }
  }, []);
  return { busy, error, run, setError };
}

function Status({ busy, error }: { busy: string; error: string }) {
  return <>
    {busy && <InlineLoading description={busy} />}
    <ErrorNotice error={error} />
  </>;
}

function SimpleTable({ title, headers, rows, empty }: { title: string; headers: string[]; rows: ReactNode[][]; empty: string }) {
  if (!rows.length) return <EmptyState title={empty} />;
  return <TableContainer title={title}>
    <Table size="sm" aria-label={title}>
      <TableHead><TableRow>{headers.map((header) => <TableHeader key={header}>{header}</TableHeader>)}</TableRow></TableHead>
      <TableBody>{rows.map((row, i) => <TableRow key={i}>{row.map((cell, j) => <TableCell key={j}>{cell}</TableCell>)}</TableRow>)}</TableBody>
    </Table>
  </TableContainer>;
}

function Checks({ checks, label }: { checks: Check[]; label: string }) {
  return <SimpleTable title={label} headers={['Check', 'Result', 'Detail']} empty="Nothing to report."
    rows={checks.map((check) => [check.name, <Tag key="t" size="sm" type={check.ok ? 'green' : 'red'}>{check.ok ? 'OK' : 'Problem'}</Tag>, check.detail])} />;
}

function useRunners(profile: string) {
  const [runners, setRunners] = useState<LocalRunner[]>([]);
  const reload = useCallback(async () => setRunners(await api.localRunners(profile)), [profile]);
  return { runners, reload };
}

function RunnerChoices({ runners, chosen, setChosen, legend }: { runners: LocalRunner[]; chosen: string[]; setChosen: (names: string[]) => void; legend: string }) {
  if (!runners.length) return <EmptyState title="No runners are set up on this computer." />;
  return <fieldset className="field">
    <legend className="cds--label">{legend}</legend>
    {runners.map(({ record }) => {
      const name = record.request.name;
      return <Checkbox key={name} id={'pick-' + name} labelText={name} checked={chosen.includes(name)}
        onChange={(_, { checked }) => setChosen(checked ? [...chosen, name] : chosen.filter((item) => item !== name))} />;
    })}
  </fieldset>;
}

function HealthPanel({ profile }: { profile: string }) {
  const op = useOperation();
  const [health, setHealth] = useState<Health>();
  const [chosen, setChosen] = useState<string[]>([]);
  const [action, setAction] = useState('restart');
  const [force, setForce] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [results, setResults] = useState<{runner: string; result: string}[]>([]);
  const [url, setUrl] = useState('');
  const [workspace, setWorkspace] = useState('');
  const [checks, setChecks] = useState<Check[]>();
  const load = () => op.run('Reading health…', async () => setHealth(await api.hostHealth(profile)));
  useEffect(() => { void load(); }, [profile]);
  const bulk = async () => {
    setConfirming(false);
    await op.run('Applying to ' + chosen.length + ' runners…', async () => {
      try {
        const reply = await api.bulkRunners(action, chosen, force, '');
        setResults(chosen.map((runner, i) => ({ runner, result: reply[i]?.error || 'Done' })));
      } finally {
        setHealth(await api.hostHealth(profile));
      }
    });
  };
  return <section className="ops-panel" aria-labelledby="health-heading">
    <h2 id="health-heading" className="section-heading">This computer</h2>
    <Button size="sm" kind="tertiary" onClick={load} disabled={!!op.busy}>Refresh</Button>
    <Status {...op} />
    {health && <>
      <dl className="facts">
        <dt>Memory available</dt><dd>{health.memory.unavailable ? 'Not available: ' + health.memory.unavailable : gib(health.memory.available_bytes) + ' of ' + gib(health.memory.total_bytes)}</dd>
        <dt>Load (1 minute)</dt><dd>{health.load_1m < 0 ? 'Not reported on this system' : health.load_1m.toFixed(2) + ' on ' + health.cpus + ' CPUs'}</dd>
        {health.disks.map((disk) => <Fragment key={disk.path}><dt>Free at {disk.path}</dt><dd>{gib(disk.free_bytes)} of {gib(disk.total_bytes)}</dd></Fragment>)}
      </dl>
      {health.alerts.length ? health.alerts.map((alert, i) => <InlineNotification key={i} kind="warning" lowContrast hideCloseButton title={alert.name} subtitle={alert.detail} />)
        : <InlineNotification kind="success" lowContrast hideCloseButton title="No alerts" subtitle={profile ? 'GitHub state included.' : 'Choose an account to include GitHub state.'} />}
      <h3 className="section-heading">Change several runners</h3>
      <RunnerChoices runners={health.runners} chosen={chosen} setChosen={setChosen} legend="Runners" />
      <Select id="bulk-action" labelText="Action" value={action} onChange={(event) => setAction(event.target.value)}>
        {['start', 'stop', 'restart', 'enable', 'disable', 'repair', 'update'].map((item) => <SelectItem key={item} value={item} text={item[0].toUpperCase() + item.slice(1)} />)}
      </Select>
      <Checkbox id="bulk-force" labelText="Go ahead while a job is running (the job is cancelled)" checked={force} onChange={(_, { checked }) => setForce(checked)} />
      <Button size="sm" disabled={!chosen.length || !!op.busy} onClick={() => setConfirming(true)}>Apply to {chosen.length} runners</Button>
      {results.length > 0 && <SimpleTable title="Results" headers={['Runner', 'Result']} empty="" rows={results.map((item) => [item.runner, item.result])} />}
    </>}
    {confirming && <Dialog modalHeading={`${action[0].toUpperCase() + action.slice(1)} ${chosen.length} runners?`} primaryButtonText="Apply" secondaryButtonText="Cancel"
      onRequestClose={() => setConfirming(false)} onRequestSubmit={bulk} danger={force}>
      <p>{chosen.join(', ')}. You authorize once; each runner is checked and recorded on its own.{force ? ' Running jobs are cancelled.' : ''}</p>
    </Dialog>}
    <h3 className="section-heading">Preflight</h3>
    <p>Check disk space, the workspace mount, GitHub connectivity and dependencies before setting up a runner.</p>
    <TextInput id="preflight-url" labelText="Repository or organization URL" placeholder="https://github.com/OWNER/REPO" value={url} onChange={(event) => setUrl(event.target.value)} />
    <TextInput id="preflight-workspace" labelText="Work folder (optional)" value={workspace} onChange={(event) => setWorkspace(event.target.value)} />
    <Button size="sm" kind="tertiary" disabled={!url || !!op.busy} onClick={() => op.run('Checking…', async () => setChecks(await api.preflight(url, workspace)))}>Run preflight</Button>
    {checks && <Checks checks={checks} label="Preflight" />}
    <RunnerLibraries />
  </section>;
}

// Lists the libraries runners still need, then installs them after consent.
function RunnerLibraries() {
  const op = useOperation();
  const [missing, setMissing] = useState<string[]>();
  const [confirming, setConfirming] = useState(false);
  const [done, setDone] = useState('');
  const check = () => op.run('Checking runner libraries…', async () => { setDone(''); setMissing((await api.runnerDependencies()) ?? []); });
  const install = () => {
    setConfirming(false);
    void op.run('Installing runner libraries…', async () => {
      setDone((await api.installRunnerDependencies()) || 'All runner libraries are present.');
      setMissing((await api.runnerDependencies()) ?? []);
    });
  };
  return <>
    <h3 className="section-heading">Runner libraries</h3>
    <p>Setup installs the libraries a runner needs. Check this computer, then install the missing ones from the system’s package sources without setting up a runner.</p>
    <div className="button-row">
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={check}>Check runner libraries</Button>
      <Button size="sm" disabled={!missing?.length || !!op.busy} onClick={() => setConfirming(true)}>Install missing libraries…</Button>
    </div>
    {missing && (missing.length ? <SimpleTable title="Missing runner libraries" headers={['Package']} empty="" rows={missing.map((item) => [item])} />
      : <InlineNotification kind="success" lowContrast hideCloseButton title="All runner libraries are present" subtitle="macOS and Windows need none." />)}
    {done && <p role="status" className="feedback">{done}</p>}
    {confirming && missing && <Dialog size="sm" modalHeading="Install runner libraries?" primaryButtonText="Install" secondaryButtonText="Cancel"
      onRequestClose={() => setConfirming(false)} onRequestSubmit={install}>
      <p>Installs the packages that provide {missing.join(', ')} with apt-get from this computer’s configured package sources. You authorize as an administrator; no runner changes.</p>
    </Dialog>}
    <Status {...op} />
  </>;
}

const tools = [['node', 'Node.js'], ['python', 'Python'], ['go', 'Go'], ['java', 'Java (Temurin)'], ['dotnet', '.NET SDK']];

function ToolchainPanel({ profile }: { profile: string }) {
  const op = useOperation();
  const { runners, reload } = useRunners(profile);
  const [state, setState] = useState<ToolState>();
  const [tool, setTool] = useState('node');
  const [versions, setVersions] = useState<string[]>([]);
  const [spec, setSpec] = useState('lts');
  const [chosen, setChosen] = useState<string[]>([]);
  const [copy, setCopy] = useState(false);
  const [purge, setPurge] = useState(false);
  const [steps, setSteps] = useProgress('toolchain');
  useEffect(() => { void op.run('Loading…', async () => { await reload(); setState(await api.toolchainState()); }); }, [reload]);
  const change = (action: string) => {
    setSteps([]);
    void op.run(action[0].toUpperCase() + action.slice(1) + '…', async () => {
      setState(await api.changeToolchain({ action, tool, spec: action === 'rollback' ? '' : spec, runners: chosen, copy, purge }));
    });
  };
  const needsVersion = !spec;
  return <section className="ops-panel" aria-labelledby="tools-heading">
    <h2 id="tools-heading" className="section-heading">Toolchains</h2>
    <p>Builds come from their publishers and are checked against the publisher’s digest. Runners get a link to one read-only copy, or a writable copy.</p>
    <Select id="tool" labelText="Tool" value={tool} onChange={(event) => { setTool(event.target.value); setVersions([]); setSpec(event.target.value === 'node' || event.target.value === 'java' ? 'lts' : 'latest'); }}>
      {tools.map(([id, name]) => <SelectItem key={id} value={id} text={name} />)}
    </Select>
    <TextInput id="tool-spec" labelText="Version" helperText="Exact (22.11.0), a prefix (22), latest, or lts for Node.js and Java" value={spec} onChange={(event) => setSpec(event.target.value.trim())} />
    <Button size="sm" kind="ghost" disabled={!!op.busy} onClick={() => op.run('Reading the publisher’s versions…', async () => setVersions(await api.toolchainVersions(tool)))}>Show available versions</Button>
    {versions.length > 0 && <Select id="tool-version" labelText="Available versions" value={spec} onChange={(event) => setSpec(event.target.value)}>
      {versions.slice(0, 200).map((version) => <SelectItem key={version} value={version} text={version} />)}
    </Select>}
    <RunnerChoices runners={runners} chosen={chosen} setChosen={setChosen} legend="Runners (none chosen: every runner, administrators only)" />
    <Checkbox id="tool-copy" labelText="Give each runner a writable copy instead of a link" checked={copy} onChange={(_, { checked }) => setCopy(checked)} />
    <Checkbox id="tool-purge" labelText="When removing, also delete the shared copy if no runner uses it" checked={purge} onChange={(_, { checked }) => setPurge(checked)} />
    <div className="button-row">
      <Button size="sm" disabled={needsVersion || !!op.busy} onClick={() => change('install')}>Install</Button>
      <Button size="sm" kind="secondary" disabled={!!op.busy} onClick={() => change('update')}>Update</Button>
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={() => change('pin')}>Pin to this version</Button>
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={() => change('rollback')}>Roll back</Button>
      <Button size="sm" kind="tertiary" disabled={needsVersion || !!op.busy} onClick={() => change('repair')}>Repair</Button>
      <Button size="sm" kind="danger--tertiary" disabled={needsVersion || !!op.busy} onClick={() => change('remove')}>Remove</Button>
    </div>
    <Status {...op} />
    {steps.length > 0 && <StepList steps={steps} label="Toolchain progress" />}
    {state && <>
      <SimpleTable title="On runners" headers={['Runner', 'Tool', 'Version', 'Mode', 'Proven']} empty="No toolchains are installed on runners."
        rows={(state.attached ?? []).map((item) => [item.runner, item.tool, item.version + ' ' + item.arch, item.mode, item.verified])} />
      <SimpleTable title="Pins" headers={['Runner', 'Tool', 'Allowed']} empty="No pins."
        rows={(state.pins ?? []).map((pin) => [pin.runner, pin.tool, pin.spec])} />
      <SimpleTable title="History" headers={['When', 'Action', 'Runner', 'Tool', 'Change']} empty="No changes yet."
        rows={(state.history ?? []).slice(-50).reverse().map((event) => [new Date(event.time).toLocaleString(), event.action, event.runner ?? 'shared', event.tool, [event.from, event.to].filter(Boolean).join(' → ') || event.detail || ''])} />
    </>}
  </section>;
}

function LifecyclePanel({ profile }: { profile: string }) {
  const op = useOperation();
  const { runners, reload } = useRunners(profile);
  const [name, setName] = useState('');
  const runner = runners.find((item) => item.record.request.name === name);
  const [labels, setLabels] = useState('');
  const [group, setGroup] = useState('');
  const [boot, setBoot] = useState(false);
  const [docker, setDocker] = useState(false);
  const [web, setWeb] = useState(false);
  const [folders, setFolders] = useState<FolderGrant[]>([]);
  const [cloneName, setCloneName] = useState('');
  const [cloneUser, setCloneUser] = useState('');
  const [token, setToken] = useState('');
  const [folder, setFolder] = useState('');
  const [adoptUser, setAdoptUser] = useState('');
  const [adoptProfile, setAdoptProfile] = useState<'restricted' | 'standard'>('restricted');
  const [adoptDocker, setAdoptDocker] = useState(false);
  const [force, setForce] = useState(false);
  const [jobs, setJobs] = useState(1);
  // needsToken: a clone without an account registers with a pasted token; busy: adopting cancels a running job.
  const [review, setReview] = useState<{title: string; request: RunnerRequest; plan: RunnerPlan; warning?: string; needsToken?: boolean; busy?: boolean}>();
  const [done, setDone] = useState('');
  const supervising = useRef<ReturnType<typeof api.superviseJIT> | undefined>(undefined);
  const [steps, setSteps] = useProgress(review?.request.name ?? name);
  useEffect(() => { void op.run('Loading runners…', reload); }, [reload]);
  useEffect(() => {
    const request = runner?.record.request;
    setLabels((request?.labels ?? []).join(', '));
    setGroup(request?.group ?? '');
    setBoot(!!request?.start_at_boot);
    setDocker(!!request?.docker);
    setWeb(request?.outbound === 'web');
    setFolders(request?.folders ?? []);
  }, [runner]);
  const reconfigure = () => runner && op.run('Reconfiguring…', async () => {
    setSteps([]);
    const want = { ...runner.record.request, labels: labelList(labels), group, start_at_boot: boot, docker, docker_rootful: docker && !!runner.record.request.docker_rootful,
      folders: folders.map((grant) => ({ ...grant, path: grant.path.trim() })), outbound: web ? 'web' as const : '' as const };
    await api.reconfigureRunner(want, profile, false);
    setDone(name + ' was reconfigured.');
    await reload();
  });
  // Called inside clone and adopt's op.run: a nested op.run would return without running.
  const preview = async (title: string, request: RunnerRequest, extra?: {warning?: string; needsToken?: boolean; busy?: boolean}) => {
    setToken('');
    setForce(false);
    setReview({ title, request, plan: await api.previewRunner(request, profile), ...extra });
  };
  const closeReview = () => { setReview(undefined); setToken(''); setForce(false); };
  const apply = () => review && op.run('Setting up ' + review.request.name + '…', async () => {
    const request = review.request;
    const secret = review.needsToken ? token.trim() : '';
    closeReview();
    setSteps([]);
    await api.addRunner(request, profile, secret);
    setDone(request.name + ' is set up.');
    await reload();
  });
  const clone = () => op.run('Copying settings…', async () => {
    const request = await api.cloneRunnerRequest(name, cloneName);
    if (cloneUser.trim()) request.user = cloneUser.trim();
    if (request.jit && !profile) throw new Error('A just-in-time runner registers through an account for each job: choose an account in the top bar.');
    await preview('Clone ' + name + ' as ' + cloneName, request, { needsToken: !profile && !request.jit });
  });
  // Same choices as ghrunner runner adopt --user, --profile and --docker; without an account it runs as --offline.
  const adopt = () => op.run('Reading the runner folder…', async () => {
    const found: AdoptCandidate = await api.adoptRunnerRequest(folder.trim(), profile);
    const request = { ...found.request, profile: adoptProfile, docker: adoptDocker, docker_rootful: false,
      ...(adoptUser.trim() ? { user: adoptUser.trim(), create_user: false } : {}) };
    await preview('Adopt ' + found.request.name, request, {
      busy: found.busy,
      warning: found.busy ? 'This runner is running a job; adopting it now cancels the job.' : found.checked ? undefined : 'No account is chosen: custom labels aren’t kept and GitHub isn’t asked whether the runner is idle.',
    });
  });
  const supervise = async () => {
    setSteps([]);
    await op.run('Serving jobs as ' + name + '…', async () => {
      const call = api.superviseJIT(name, profile, jobs);
      supervising.current = call;
      try {
        await call;
        setDone(name + ' finished its jobs.');
      } finally {
        supervising.current = undefined;
      }
    });
  };
  return <section className="ops-panel" aria-labelledby="life-heading">
    <h2 id="life-heading" className="section-heading">Change a runner</h2>
    <Select id="life-runner" labelText="Runner" value={name} onChange={(event) => { setName(event.target.value); setDone(''); }}>
      <SelectItem value="" text="Choose a runner" />
      {runners.map(({ record }) => <SelectItem key={record.request.name} value={record.request.name} text={record.request.name + (record.request.jit ? ' (JIT)' : '')} />)}
    </Select>
    {runner && <>
      <h3 className="section-heading">Reconfigure in place</h3>
      <TextInput id="life-labels" labelText="Custom labels (comma-separated)" value={labels} onChange={(event) => setLabels(event.target.value)} />
      {runner.record.request.target.scope !== 'repo' && <TextInput id="life-group" labelText="Runner group" value={group} onChange={(event) => setGroup(event.target.value)} />}
      <Checkbox id="life-boot" labelText="Start when the computer starts" checked={boot} disabled={runner.record.request.jit} onChange={(_, { checked }) => setBoot(checked)} />
      <Checkbox id="life-docker" labelText="Let jobs use Docker" checked={docker} onChange={(_, { checked }) => setDocker(checked)} />
      <Checkbox id="life-web" labelText="Only allow DNS, HTTP and HTTPS ports out (any host)" checked={web} onChange={(_, { checked }) => setWeb(checked)} />
      <fieldset className="stack-tight"><legend className="cds--label">Extra folders the runner can use</legend>
        {folders.map((folder, index) => <div className="form-row" key={index}>
          <div className="field"><TextInput id={'life-folder-' + index} labelText={`Folder ${index + 1}`} value={folder.path}
            onChange={(event) => setFolders(folders.map((item, i) => i === index ? { ...item, path: event.target.value } : item))} /></div>
          <div className="field field--narrow"><Select id={'life-access-' + index} labelText="Access" value={folder.access}
            onChange={(event) => setFolders(folders.map((item, i) => i === index ? { ...item, access: event.target.value as FolderGrant['access'] } : item))}>
            <SelectItem value="read" text="Read only" /><SelectItem value="write" text="Read and write" />
          </Select></div>
          <Button kind="ghost" size="md" onClick={() => setFolders(folders.filter((_, i) => i !== index))}>Remove folder {index + 1}</Button>
        </div>)}
        <div><Button kind="tertiary" size="sm" onClick={() => setFolders([...folders, { path: '', access: 'read' }])}>Add folder</Button></div>
      </fieldset>
      <Button size="sm" disabled={!!op.busy || folders.some((folder) => !folder.path.trim())} onClick={reconfigure}>Reconfigure</Button>
      <h3 className="section-heading">Clone</h3>
      <TextInput id="life-clone" labelText="New runner name" value={cloneName} onChange={(event) => setCloneName(event.target.value.trim())} />
      <TextInput id="life-clone-user" labelText="Run the clone as this user (optional)" helperText="Leave empty to follow the source runner’s user choice."
        value={cloneUser} onChange={(event) => setCloneUser(event.target.value)} />
      <Button size="sm" kind="secondary" disabled={!cloneName || !!op.busy} onClick={clone}>Review clone</Button>
      {!profile && <p className="helper">Without an account, the review asks for a registration token copied from GitHub.</p>}
      {runner.record.request.jit && <>
        <h3 className="section-heading">Serve jobs just in time</h3>
        <NumberInput id="life-jobs" label="Jobs (0: until stopped)" min={0} max={1000} value={jobs} onChange={(_, { value }) => setJobs(Number(value) || 0)} />
        <div className="button-row">
          <Button size="sm" disabled={!profile || !!op.busy} onClick={supervise}>Start</Button>
          <Button size="sm" kind="secondary" disabled={!op.busy.startsWith('Serving')} onClick={() => supervising.current?.cancel()}>Stop</Button>
        </div>
      </>}
    </>}
    <h3 className="section-heading">Adopt a runner set up by hand</h3>
    <TextInput id="life-adopt" labelText="Runner folder (absolute path)" value={folder} onChange={(event) => setFolder(event.target.value)} />
    <TextInput id="life-adopt-user" labelText="Run it as this existing user (optional)" helperText="Leave empty to create a dedicated non-admin user."
      value={adoptUser} onChange={(event) => setAdoptUser(event.target.value)} />
    <Select id="life-adopt-profile" labelText="Profile" value={adoptProfile} onChange={(event) => setAdoptProfile(event.target.value as 'restricted' | 'standard')}>
      <SelectItem value="restricted" text="Restricted (no login, SSH or sudo)" /><SelectItem value="standard" text="Standard" />
    </Select>
    <Checkbox id="life-adopt-docker" labelText="Let jobs use rootless Docker" checked={adoptDocker} onChange={(_, { checked }) => setAdoptDocker(checked)} />
    <Button size="sm" kind="secondary" disabled={!folder.trim() || !!op.busy} onClick={adopt}>Review adoption</Button>
    <Status {...op} />
    {done && <InlineNotification kind="success" lowContrast hideCloseButton title={done} />}
    {steps.length > 0 && <StepList steps={steps} label="Progress" />}
    {review && <Dialog modalHeading={review.title} primaryButtonText="Apply" secondaryButtonText="Cancel" danger={review.busy}
      primaryButtonDisabled={!review.plan.supported || (review.needsToken && !token.trim()) || (review.busy && !force)}
      onRequestClose={closeReview} onRequestSubmit={apply}>
      {review.warning && <InlineNotification kind="warning" lowContrast hideCloseButton title="Check first" subtitle={review.warning} />}
      {review.busy && <Checkbox id="life-force" labelText="Cancel the running job and adopt now" checked={force} onChange={(_, { checked }) => setForce(checked)} />}
      {review.needsToken && <PasswordInput id="life-token" labelText="Registration token" autoComplete="off" value={token}
        helperText={'Copy it from ' + settingsURL(review.request.target) + ' (New runner). It is used once and not saved.'} onChange={(event) => setToken(event.target.value)} />}
      {!review.plan.supported && <InlineNotification kind="error" lowContrast hideCloseButton title="Not supported here" subtitle={review.plan.reason} />}
      <ul className="review-list">{review.plan.review.map((item) => <li key={item.title}><strong>{item.title}</strong> {item.detail}{item.risk && <em> {item.risk}</em>}</li>)}</ul>
    </Dialog>}
  </section>;
}

const fleetExample = `{
  "defaults": {"url": "https://github.com/acme", "labels": ["build"], "docker": true},
  "runners": [{"name": "build-01"}, {"name": "build-02", "labels": ["build", "gpu"]}],
  "prune": false
}`;

function FleetPanel({ profile }: { profile: string }) {
  const op = useOperation();
  const [text, setText] = useState(fleetExample);
  const [plan, setPlan] = useState<FleetChange[]>();
  const [confirming, setConfirming] = useState(false);
  const [steps, setSteps] = useProgress('fleet');
  const pending = (plan ?? []).filter((change) => change.action !== 'unchanged');
  const conflicts = pending.some((change) => change.action === 'conflict');
  const apply = async () => {
    setConfirming(false);
    setSteps([]);
    await op.run('Applying the fleet…', async () => {
      try {
        setPlan(await api.applyFleet(text, profile, false));
      } catch (failure) {
        setPlan(await api.planFleet(text).catch(() => plan));
        throw failure;
      }
    });
  };
  return <section className="ops-panel" aria-labelledby="fleet-heading">
    <h2 id="fleet-heading" className="section-heading">Fleet</h2>
    <p>Describe this computer’s runners: <code>defaults</code> is a template every runner starts from and each entry overrides it. Plan shows the difference; nothing changes until you apply.</p>
    <TextArea id="fleet-text" labelText="Fleet file (JSON or YAML)" rows={10} value={text} onChange={(event) => { setText(event.target.value); setPlan(undefined); }} />
    <div className="button-row">
      <Button size="sm" kind="secondary" disabled={!!op.busy} onClick={() => op.run('Planning…', async () => setPlan(await api.planFleet(text)))}>Plan</Button>
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={() => op.run('Reading runners…', async () => { setText(await api.exportFleet()); setPlan(undefined); })}>Load this computer’s runners</Button>
      <Button size="sm" disabled={!plan || !pending.length || conflicts || !profile || !!op.busy} onClick={() => setConfirming(true)}>Apply {pending.length} changes</Button>
    </div>
    {plan && !profile && pending.length > 0 && <p className="helper">Choose an account: it registers, relabels and unregisters runners.</p>}
    {conflicts && <InlineNotification kind="error" lowContrast hideCloseButton title="Resolve the conflicts first" subtitle="These runners need to be set up again; apply changes nothing until the file or the runners match." />}
    <Status {...op} />
    {steps.length > 0 && <StepList steps={steps} label="Fleet progress" />}
    {plan && <SimpleTable title="Plan" headers={['Runner', 'Action', 'Detail']} empty="The file lists no runners."
      rows={plan.map((change) => [change.runner, <Tag key="a" size="sm" type={change.action === 'conflict' || change.action === 'remove' ? 'red' : change.action === 'unchanged' ? 'gray' : 'blue'}>{change.action}</Tag>, change.detail ?? ''])} />}
    {confirming && <Dialog modalHeading={`Apply ${pending.length} changes?`} primaryButtonText="Apply" secondaryButtonText="Cancel" danger={pending.some((change) => change.action === 'remove')}
      onRequestClose={() => setConfirming(false)} onRequestSubmit={apply}>
      <ul className="review-list">{pending.map((change) => <li key={change.runner}><strong>{change.action}</strong> {change.runner}</li>)}</ul>
    </Dialog>}
  </section>;
}

function WorkflowPanel({ profile }: Props) {
  const op = useOperation();
  const [repository, setRepository] = useState('');
  const [status, setStatus] = useState('');
  const [runs, setRuns] = useState<WorkflowRun[]>();
  const [workflow, setWorkflow] = useState('');
  const [ref, setRef] = useState('main');
  const [inputs, setInputs] = useState('');
  const [done, setDone] = useState('');
  if (!profile) return <EmptyState title="Choose an account to manage workflow runs." />;
  const load = () => op.run('Loading runs…', async () => setRuns(await api.workflowRuns(profile, repository.trim(), status)));
  const act = (run: WorkflowRun, action: string) => op.run('Working…', async () => {
    await api.workflowRunAction(profile, repository.trim(), run.id, action);
    setDone(`${action === 'cancel' ? 'Cancelled' : 'Re-ran'} run ${run.id}.`);
    await load();
  });
  const dispatch = () => op.run('Starting the workflow…', async () => {
    const values: Record<string, string> = {};
    for (const line of inputs.split('\n').map((item) => item.trim()).filter(Boolean)) {
      const at = line.indexOf('=');
      if (at < 1) throw new Error('Write each input as NAME=VALUE on its own line.');
      values[line.slice(0, at)] = line.slice(at + 1);
    }
    const run = await api.dispatchWorkflow(profile, repository.trim(), workflow.trim(), ref.trim(), values);
    setDone(run ? `Started ${workflow} on ${ref}: run ${run}.` : `Started ${workflow} on ${ref}.`);
  });
  return <section className="ops-panel" aria-labelledby="wf-heading">
    <h2 id="wf-heading" className="section-heading">Workflow runs</h2>
    <TextInput id="wf-repo" labelText="Repository (OWNER/NAME)" value={repository} onChange={(event) => setRepository(event.target.value)} />
    <Select id="wf-status" labelText="Status" value={status} onChange={(event) => setStatus(event.target.value)}>
      {[['', 'Any'], ['queued', 'Queued'], ['in_progress', 'In progress'], ['completed', 'Completed'], ['failure', 'Failed']].map(([value, text]) => <SelectItem key={value} value={value} text={text} />)}
    </Select>
    <Button size="sm" kind="secondary" disabled={!repository.includes('/') || !!op.busy} onClick={load}>Show runs</Button>
    <Status {...op} />
    {done && <InlineNotification kind="success" lowContrast hideCloseButton title={done} />}
    {runs && <SimpleTable title="Runs" headers={['Workflow', 'Branch', 'Status', 'Started', 'Actions']} empty="No runs."
      rows={runs.map((run) => [<a key="l" href={run.html_url} target="_blank" rel="noreferrer">{run.name} #{run.id}</a>, run.head_branch, run.conclusion || run.status,
        new Date(run.created_at).toLocaleString(),
        <span key="b" className="button-row">
          {run.status !== 'completed' ? <Button size="sm" kind="ghost" onClick={() => act(run, 'cancel')}>Cancel</Button> : <>
            <Button size="sm" kind="ghost" onClick={() => act(run, 'rerun')}>Re-run</Button>
            {run.conclusion === 'failure' && <Button size="sm" kind="ghost" onClick={() => act(run, 'rerun-failed')}>Re-run failed jobs</Button>}
          </>}
        </span>])} />}
    <h3 className="section-heading">Start a workflow</h3>
    <TextInput id="wf-file" labelText="Workflow file or ID" placeholder="build.yml" value={workflow} onChange={(event) => setWorkflow(event.target.value)} />
    <TextInput id="wf-ref" labelText="Branch or tag" value={ref} onChange={(event) => setRef(event.target.value)} />
    <TextArea id="wf-inputs" labelText="Inputs (NAME=VALUE, one per line)" rows={3} value={inputs} onChange={(event) => setInputs(event.target.value)} />
    <Button size="sm" disabled={!repository.includes('/') || !workflow.trim() || !!op.busy} onClick={dispatch}>Start workflow</Button>
  </section>;
}

function AuditPanel() {
  const op = useOperation();
  const [text, setText] = useState('');
  const [access, setAccess] = useState<AccessView>();
  const [role, setRole] = useState('operator');
  const [kind, setKind] = useState('user');
  const [who, setWho] = useState('');
  const read = (action: string) => op.run(action === 'verify' ? 'Verifying…' : 'Reading…', async () => setText(await api.audit(action, 200)));
  const change = (action: string, grant?: {role: string; kind: string; name: string}) => op.run('Updating roles…', async () => {
    setAccess(await api.access(action, grant?.role ?? role, grant?.kind ?? kind, grant?.name ?? who.trim()));
  });
  return <section className="ops-panel" aria-labelledby="audit-heading">
    <h2 id="audit-heading" className="section-heading">Audit trail</h2>
    <p>Every privileged change is recorded in a hash-chained trail that only administrators can read. Reading it asks for authorization.</p>
    <div className="button-row">
      <Button size="sm" kind="secondary" disabled={!!op.busy} onClick={() => read('list')}>Show recent entries</Button>
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={() => read('verify')}>Verify the chain</Button>
    </div>
    {text && <pre className="log-view" tabIndex={0} aria-label="Audit trail">{text}</pre>}
    <h3 className="section-heading">Roles</h3>
    <p>Administrators of this computer can do everything. Grant others a role: operator (change runners), auditor (read the trail) or viewer.</p>
    <Button size="sm" kind="secondary" disabled={!!op.busy} onClick={() => change('list')}>Show roles</Button>
    {access && <SimpleTable title="Granted roles" headers={['Role', 'Kind', 'Name', '']} empty="No roles are granted."
      rows={(access.grants ?? []).map((grant) => [grant.role, grant.kind, grant.name,
        <Button key="r" size="sm" kind="ghost" onClick={() => change('revoke', grant)}>Revoke</Button>])} />}
    <Select id="role" labelText="Role" value={role} onChange={(event) => setRole(event.target.value)}>
      {['admin', 'operator', 'auditor', 'viewer'].map((item) => <SelectItem key={item} value={item} text={item} />)}
    </Select>
    <Select id="role-kind" labelText="Grant to" value={kind} onChange={(event) => setKind(event.target.value)}>
      <SelectItem value="user" text="A user" /><SelectItem value="group" text="A group" />
    </Select>
    <TextInput id="role-name" labelText="User or group name" value={who} onChange={(event) => setWho(event.target.value)} />
    <Button size="sm" disabled={!who.trim() || !!op.busy} onClick={() => change('grant')}>Grant role</Button>
    <Status {...op} />
    <RunnerStateBackup />
  </section>;
}

// Saves or restores the runner journals, roles and saved folder permissions
// as an encrypted file; restoring fills in only journals missing here.
function RunnerStateBackup() {
  const op = useOperation();
  const [mode, setMode] = useState<'save' | 'restore'>();
  const [passphrase, setPassphrase] = useState('');
  const [confirm, setConfirm] = useState('');
  const [notice, setNotice] = useState('');
  const [report, setReport] = useState<RestoreReport>();
  const restore = mode === 'restore';
  const bytes = new TextEncoder().encode(passphrase).length;
  const valid = bytes >= 14 && bytes <= 1024;
  const ready = restore ? bytes === 0 || valid : valid && passphrase === confirm;
  const close = () => { setMode(undefined); setPassphrase(''); setConfirm(''); };
  const submit = () => {
    const secret = passphrase;
    close();
    setNotice('');
    setReport(undefined);
    void op.run(restore ? 'Restoring runner state…' : 'Saving runner state…', async () => {
      const result = await api.runnerState(secret, restore);
      if (!result.path) return;
      if (restore) setReport(result.report);
      else setNotice(`Saved an encrypted backup of ${result.runners ?? 0} runners to ${result.path}.`);
    });
  };
  return <>
    <h3 className="section-heading">Runner state backup</h3>
    <p>Saves the runner journals, roles, the folder permissions setup replaced and the rights it added, encrypted with a passphrase. No registration credentials are included. Restoring brings back only journals that are missing here, for runners still installed, so removal can undo exactly what setup changed.</p>
    <div className="button-row">
      <Button size="sm" kind="secondary" disabled={!!op.busy} onClick={() => setMode('save')}>Back up runner state</Button>
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={() => setMode('restore')}>Restore runner state</Button>
    </div>
    {notice && <p role="status" className="feedback">{notice}</p>}
    {report && <SimpleTable title="Restore result" headers={['Runner', 'Result']} empty="The backup holds no runners."
      rows={[...(report.restored ?? []).map((name) => [name, 'Restored']), ...Object.entries(report.skipped ?? {}).map(([name, why]) => [name, 'Skipped: ' + why])]} />}
    {report && <p role="status" className="feedback">Roles: {report.access_policy}.{report.format === 'ghrunner-state/1' ? ' This was a version 1 backup; make a new one.' : ''}</p>}
    {mode && <Dialog size="sm" modalHeading={restore ? 'Restore runner state' : 'Back up runner state'} primaryButtonText="Choose file"
      secondaryButtonText="Cancel" primaryButtonDisabled={!ready} onRequestClose={close} onRequestSubmit={submit}>
      <div className="stack">
        <PasswordInput id="state-passphrase" labelText="Backup passphrase" data-modal-primary-focus
          helperText={restore ? 'Leave empty only for a version 1 backup, which was not encrypted.' : 'Use 14 to 1,024 UTF-8 bytes.'}
          autoComplete={restore ? 'current-password' : 'new-password'} value={passphrase} onChange={(event) => setPassphrase(event.target.value)} />
        {!restore && <PasswordInput id="state-confirm" labelText="Confirm passphrase" autoComplete="new-password" value={confirm}
          invalid={confirm !== '' && confirm !== passphrase} invalidText="Passphrases don’t match." onChange={(event) => setConfirm(event.target.value)} />}
      </div>
    </Dialog>}
    <Status {...op} />
  </>;
}

export function Operations({ profiles, profile }: Props) {
  const account = profiles.find((item) => item.id === profile);
  return <>
    <p className="helper">{account ? `GitHub state, registration tokens and workflow runs use ${accountLabel(account)}. Change it in the bar at the top.`
      : 'No GitHub account is chosen: local operations work, and GitHub state and workflows are unavailable.'}</p>
    <Tabs>
      <TabList aria-label="Operations">
        <Tab>Health</Tab><Tab>Runners</Tab><Tab>Toolchains</Tab><Tab>Fleet</Tab><Tab>Workflows</Tab><Tab>Audit and roles</Tab>
      </TabList>
      <TabPanels>
        <TabPanel><HealthPanel profile={profile} /></TabPanel>
        <TabPanel><LifecyclePanel profile={profile} /></TabPanel>
        <TabPanel><ToolchainPanel profile={profile} /></TabPanel>
        <TabPanel><FleetPanel profile={profile} /></TabPanel>
        <TabPanel><WorkflowPanel profiles={profiles} profile={profile} /></TabPanel>
        <TabPanel><AuditPanel /></TabPanel>
      </TabPanels>
    </Tabs>
  </>;
}
