import { Fragment, useCallback, useEffect, useState, type ReactNode } from 'react';
import {
  Button, Checkbox, InlineNotification, PasswordInput, Select, SelectItem, Tab, TabList, TabPanel, TabPanels, Tabs,
  Table, TableBody, TableCell, TableContainer, TableHead, TableHeader, TableRow, Tag, TextArea, TextInput,
} from '@carbon/react';
import { accountLabel, api } from './backend';
import type {
  Account, AccessView, Check, FleetChange, Health, LocalRunner, RestoreReport, ToolState, WorkflowRun,
} from './backend';
import { AdoptRunner } from './RunnerSettings';
import { Dialog, EmptyState, Status, StepList, useOperation, useProgress } from './ui';

type Props = { profiles: Account[]; profile: string };

const gib = (bytes: number) => (bytes / 2 ** 30).toFixed(1) + ' GiB';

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
  const [url, setUrl] = useState('');
  const [workspace, setWorkspace] = useState('');
  const [checks, setChecks] = useState<Check[]>();
  const load = () => op.run('Reading health…', async () => setHealth(await api.hostHealth(profile)));
  useEffect(() => { void load(); }, [profile]);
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
      <p className="helper">To change several runners at once, select them in Runners.</p>
    </>}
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
        <TabPanel><AdoptRunner profile={profile} /></TabPanel>
        <TabPanel><ToolchainPanel profile={profile} /></TabPanel>
        <TabPanel><FleetPanel profile={profile} /></TabPanel>
        <TabPanel><WorkflowPanel profiles={profiles} profile={profile} /></TabPanel>
        <TabPanel><AuditPanel /></TabPanel>
      </TabPanels>
    </Tabs>
  </>;
}
