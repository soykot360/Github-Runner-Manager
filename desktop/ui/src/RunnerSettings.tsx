import { useEffect, useState } from 'react';
import { Button, Checkbox, InlineNotification, NumberInput, PasswordInput, Select, SelectItem, TextInput } from '@carbon/react';
import { api } from './backend';
import type { AdoptCandidate, FolderGrant, LocalRunner, RunnerPlan, RunnerRequest } from './backend';
import { Dialog, Status, StepList, settingsURL, useOperation, useProgress } from './ui';

const labelList = (text: string) => text.split(',').map((label) => label.trim()).filter(Boolean);

// needsToken: a clone without an account registers with a pasted token; busy: adopting cancels a running job.
type Review = { title: string; request: RunnerRequest; plan: RunnerPlan; warning?: string; needsToken?: boolean; busy?: boolean };

// Clone and adopt both review a new runner request, then set it up.
function useSetupReview(profile: string, name: string, op: ReturnType<typeof useOperation>, onChanged?: () => void) {
  const [review, setReview] = useState<Review>();
  const [token, setToken] = useState('');
  const [force, setForce] = useState(false);
  const [done, setDone] = useState('');
  const [target, setTarget] = useState(name);
  const [steps, setSteps] = useProgress(target);
  // Called inside clone and adopt's op.run: a nested op.run would return without running.
  const preview = async (title: string, request: RunnerRequest, extra?: { warning?: string; needsToken?: boolean; busy?: boolean }) => {
    setToken('');
    setForce(false);
    setReview({ title, request, plan: await api.previewRunner(request, profile), ...extra });
  };
  const closeReview = () => { setReview(undefined); setToken(''); setForce(false); };
  const apply = () => review && op.run('Setting up ' + review.request.name + '…', async () => {
    const request = review.request;
    const secret = review.needsToken ? token.trim() : '';
    closeReview();
    setDone('');
    setSteps([]);
    setTarget(request.name);
    await api.addRunner(request, profile, secret);
    setDone(request.name + ' is set up.');
    onChanged?.();
  });
  // Starts following progress for the runner itself again, after a clone followed the new one.
  const follow = () => { setDone(''); setSteps([]); setTarget(name); };
  const outcome = <>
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
  </>;
  return { preview, outcome, setDone, follow };
}

// Serving can run for hours, so it outlives the page: coming back finds it again, with its Stop button.
const servingCalls = new Map<string, ReturnType<typeof api.superviseJIT>>();

// What can change on a runner that is already set up, and what starts from its settings.
export function RunnerSettings({ runner, profile, onChanged }: { runner: LocalRunner; profile: string; onChanged: () => void }) {
  const op = useOperation();
  const current = runner.record.request;
  const name = current.name;
  const { preview, outcome, setDone, follow } = useSetupReview(profile, name, op, onChanged);
  const [labels, setLabels] = useState('');
  const [group, setGroup] = useState('');
  const [boot, setBoot] = useState(false);
  const [docker, setDocker] = useState(false);
  const [web, setWeb] = useState(false);
  const [folders, setFolders] = useState<FolderGrant[]>([]);
  const [cloneName, setCloneName] = useState('');
  const [cloneUser, setCloneUser] = useState('');
  const [jobs, setJobs] = useState(1);
  const [serving, setServing] = useState(() => servingCalls.get(name));
  // Follows the saved settings, not each refresh of the list: that would discard what is being typed.
  const saved = JSON.stringify(current);
  useEffect(() => {
    const request = JSON.parse(saved) as RunnerRequest;
    setLabels((request.labels ?? []).join(', '));
    setGroup(request.group ?? '');
    setBoot(!!request.start_at_boot);
    setDocker(!!request.docker);
    setWeb(request.outbound === 'web');
    setFolders(request.folders ?? []);
  }, [saved]);
  const reconfigure = () => op.run('Reconfiguring…', async () => {
    follow();
    const want = { ...current, labels: labelList(labels), group, start_at_boot: boot, docker, docker_rootful: docker && !!current.docker_rootful,
      folders: folders.map((grant) => ({ ...grant, path: grant.path.trim() })), outbound: web ? 'web' as const : '' as const };
    await api.reconfigureRunner(want, profile, false);
    setDone(name + ' was reconfigured.');
    onChanged();
  });
  const clone = () => op.run('Copying settings…', async () => {
    const request = await api.cloneRunnerRequest(name, cloneName);
    if (cloneUser.trim()) request.user = cloneUser.trim();
    if (request.jit && !profile) throw new Error('A just-in-time runner registers through an account for each job: choose an account in the top bar.');
    await preview('Clone ' + name + ' as ' + cloneName, request, { needsToken: !profile && !request.jit });
  });
  const supervise = () => {
    follow();
    const call = api.superviseJIT(name, profile, jobs);
    servingCalls.set(name, call);
    const ended = () => { servingCalls.delete(name); };
    call.then(ended, ended);
    setServing(call);
  };
  useEffect(() => {
    if (serving) void op.run('Serving jobs as ' + name + '…', async () => {
      try {
        await serving;
        setDone(name + ' finished its jobs.');
      } finally {
        setServing(undefined);
      }
    });
  }, [serving]); // eslint-disable-line react-hooks/exhaustive-deps
  return <section className="ops-panel" aria-label="Settings">
    <h2 className="section-heading">Reconfigure in place</h2>
    <TextInput id="life-labels" labelText="Custom labels (comma-separated)" value={labels} onChange={(event) => setLabels(event.target.value)} />
    {current.target.scope !== 'repo' && <TextInput id="life-group" labelText="Runner group" value={group} onChange={(event) => setGroup(event.target.value)} />}
    <Checkbox id="life-boot" labelText="Start when the computer starts" checked={boot} disabled={current.jit} onChange={(_, { checked }) => setBoot(checked)} />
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
    <h2 className="section-heading">Clone</h2>
    <TextInput id="life-clone" labelText="New runner name" value={cloneName} onChange={(event) => setCloneName(event.target.value.trim())} />
    <TextInput id="life-clone-user" labelText="Run the clone as this user (optional)" helperText="Leave empty to follow the source runner’s user choice."
      value={cloneUser} onChange={(event) => setCloneUser(event.target.value)} />
    <Button size="sm" kind="secondary" disabled={!cloneName || !!op.busy} onClick={clone}>Review clone</Button>
    {!profile && <p className="helper">Without an account, the review asks for a registration token copied from GitHub.</p>}
    {current.jit && <>
      <h2 className="section-heading">Serve jobs just in time</h2>
      <NumberInput id="life-jobs" label="Jobs (0: until stopped)" min={0} max={1000} value={jobs} onChange={(_, { value }) => setJobs(Number(value) || 0)} />
      <div className="button-row">
        <Button size="sm" disabled={!profile || !!op.busy} onClick={supervise}>Start</Button>
        <Button size="sm" kind="secondary" disabled={!serving} onClick={() => serving?.cancel()}>Stop</Button>
      </div>
    </>}
    {outcome}
  </section>;
}

export function AdoptRunner({ profile }: { profile: string }) {
  const op = useOperation();
  const { preview, outcome } = useSetupReview(profile, '', op);
  const [folder, setFolder] = useState('');
  const [adoptUser, setAdoptUser] = useState('');
  const [adoptProfile, setAdoptProfile] = useState<'restricted' | 'standard'>('restricted');
  const [adoptDocker, setAdoptDocker] = useState(false);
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
  return <section className="ops-panel" aria-labelledby="adopt-heading">
    <h2 id="adopt-heading" className="section-heading">Adopt a runner set up by hand</h2>
    <p>To reconfigure or clone a runner, or serve just-in-time jobs, open it in Runners and choose Settings.</p>
    <TextInput id="life-adopt" labelText="Runner folder (absolute path)" value={folder} onChange={(event) => setFolder(event.target.value)} />
    <TextInput id="life-adopt-user" labelText="Run it as this existing user (optional)" helperText="Leave empty to create a dedicated non-admin user."
      value={adoptUser} onChange={(event) => setAdoptUser(event.target.value)} />
    <Select id="life-adopt-profile" labelText="Profile" value={adoptProfile} onChange={(event) => setAdoptProfile(event.target.value as 'restricted' | 'standard')}>
      <SelectItem value="restricted" text="Restricted (no login, SSH or sudo)" /><SelectItem value="standard" text="Standard" />
    </Select>
    <Checkbox id="life-adopt-docker" labelText="Let jobs use rootless Docker" checked={adoptDocker} onChange={(_, { checked }) => setAdoptDocker(checked)} />
    <Button size="sm" kind="secondary" disabled={!folder.trim() || !!op.busy} onClick={adopt}>Review adoption</Button>
    {outcome}
  </section>;
}
