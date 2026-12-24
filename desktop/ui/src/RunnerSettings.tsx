import { useEffect, useState } from 'react';
import { Button, Checkbox, InlineNotification, NumberInput, PasswordInput, Select, SelectItem } from '@carbon/react';
import { api, here, onComputer } from './backend';
import type { AdoptCandidate, FolderGrant, LocalRunner, ReviewItem, RunnerPlan, RunnerRequest } from './backend';
import { Dialog, Status, StepList, TextInput, message, settingsURL, useOperation, useProgress } from './ui';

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
    {review && <Dialog modalHeading={review.title + onComputer()} primaryButtonText="Apply" secondaryButtonText="Cancel" danger={review.busy}
      primaryButtonDisabled={!review.plan.supported || (review.needsToken && !token.trim()) || (review.busy && !force)}
      onRequestClose={closeReview} onRequestSubmit={apply}>
      {review.warning && <InlineNotification kind="warning" lowContrast hideCloseButton title="Check first" subtitle={review.warning} />}
      {review.busy && <Checkbox id="life-force" labelText="Cancel the running job and adopt now" checked={force} onChange={(_, { checked }) => setForce(checked)} />}
      {review.needsToken && <PasswordInput id="life-token" labelText="Registration token" autoComplete="off" value={token}
        helperText={'Copy it from ' + settingsURL(review.request.target) + ' (New runner). It is used once and not saved.'} onChange={(event) => setToken(event.target.value)} />}
      {!review.plan.supported && <InlineNotification kind="error" lowContrast hideCloseButton title={'Not supported on ' + here()} subtitle={review.plan.reason} />}
      <ul className="review-list">{review.plan.review.map((item) => <li key={item.title}><strong>{item.title}</strong> {item.detail}{item.risk && <em> {item.risk}</em>}</li>)}</ul>
    </Dialog>}
  </>;
  return { preview, outcome, setDone, follow };
}

const maxJobs = 16;

// Copies are named NAME-2, NAME-3… and take the same jobs: same target, group and labels.
const sameJobs = ({ record: { request } }: LocalRunner) =>
  JSON.stringify([request.target.host, request.target.scope, request.target.name, request.group ?? '', [...request.labels ?? []].sort()]);
function copiesOf(source: LocalRunner, all: LocalRunner[]) {
  const prefix = source.record.request.name + '-';
  const number = ({ record: { request: { name } } }: LocalRunner) => name.startsWith(prefix) && /^[1-9]\d*$/.test(name.slice(prefix.length)) ? Number(name.slice(prefix.length)) : 0;
  return all.filter((item) => number(item) > 1 && sameJobs(item) === sameJobs(source)).sort((a, b) => number(a) - number(b));
}

// A GitHub runner takes one job at a time, so more jobs at once means more runners with the same settings.
function ConcurrentJobs({ runner, all, profile, onChanged }: { runner: LocalRunner; all: LocalRunner[]; profile: string; onChanged: () => void }) {
  const op = useOperation();
  const name = runner.record.request.name;
  const copies = copiesOf(runner, all);
  const source = all.find((item) => item !== runner && copiesOf(item, all).includes(runner));
  const now = copies.length + 1;
  const [jobs, setJobs] = useState(now);
  const [review, setReview] = useState<{ add: RunnerRequest[]; remove: LocalRunner[]; items: ReviewItem[]; problem?: string }>();
  const [token, setToken] = useState('');
  const [done, setDone] = useState('');
  useEffect(() => setJobs(now), [now]);
  const valid = Number.isInteger(jobs) && jobs >= 1 && jobs <= maxJobs;
  const lowerNeedsAccount = jobs < now && !profile;

  const prepare = () => op.run('Checking…', async () => {
    setDone('');
    setToken('');
    if (jobs > now) {
      const taken = new Set(all.map((item) => item.record.request.name));
      const names: string[] = [];
      for (let i = 2; names.length < jobs - now; i++) if (!taken.has(`${name}-${i}`)) names.push(`${name}-${i}`);
      const add = await Promise.all(names.map((copy) => api.cloneRunnerRequest(name, copy)));
      const plan = await api.previewRunner(add[0], profile);
      setReview({ add, remove: [], items: plan.review, problem: plan.supported ? undefined : plan.reason });
    } else {
      const remove = copies.slice(jobs - 1).reverse();
      const plans = await Promise.all(remove.map((item) => api.planRunnerRemoval(item.record.request.name, removal(item))));
      setReview({ add: [], remove, items: plans.flatMap((items, i) => items.map((item) => ({ ...item, title: remove[i].record.request.name + ': ' + item.title }))) });
    }
  });
  const removal = (item: LocalRunner) => ({ unregister: item.record.registered, delete_workspace: true, delete_user: item.record.request.create_user, force: false });
  const apply = () => {
    if (!review) return;
    const secret = token.trim();
    setReview(undefined);
    setToken('');
    void op.run(review.add.length ? 'Adding runners…' : 'Removing runners…', async () => {
      let current = '';
      try {
        for (const request of review.add) { current = request.name; await api.addRunner(request, profile, profile ? '' : secret); }
        for (const item of review.remove) { current = item.record.request.name; await api.removeRunner(current, removal(item), profile, ''); }
        setDone(jobs === 1 ? 'Takes one job at a time.' : `Takes up to ${jobs} jobs at the same time.`);
      } catch (failure) {
        throw new Error(`Stopped at ${current}; changes made before it are kept. ${message(failure)}`);
      } finally {
        onChanged();
      }
    });
  };
  const names = review ? [...review.add.map((request) => request.name), ...review.remove.map((item) => item.record.request.name)] : [];

  return <>
    <h2 className="section-heading">Jobs at the same time</h2>
    {source ? <p>This runner is one of the copies of {source.record.request.name}. Change the number of jobs there.</p>
      : runner.record.request.jit ? <p>A just-in-time runner takes one job at a time. Clone it to serve more.</p> : <>
        <NumberInput id="life-jobs" label="Jobs at the same time" min={1} max={maxJobs} step={1} value={jobs} disabled={!!op.busy}
          invalid={!valid} invalidText={`Enter a number from 1 to ${maxJobs}.`}
          helperText="A GitHub runner takes one job at a time, so the app adds copies of this runner with the same settings. They share this computer’s processor, memory and disk."
          onChange={(_, { value }) => setJobs(value === '' ? NaN : Number(value))} />
        {copies.length > 0 && <p className="helper">Copies: {copies.map((item) => item.record.request.name).join(', ')}. Later changes to this runner’s settings don’t reach them; one with other labels no longer counts here.</p>}
        {lowerNeedsAccount && <p className="helper">Choose a GitHub account with access to this runner in the top bar to remove copies.</p>}
        <Button size="sm" disabled={!valid || jobs === now || lowerNeedsAccount || !!op.busy} onClick={prepare}>Review change</Button>
      </>}
    <Status {...op} />
    {done && <InlineNotification kind="success" lowContrast hideCloseButton title={done} />}
    {review && <Dialog modalHeading={`${jobs === 1 ? 'One job' : `Up to ${jobs} jobs`} at the same time` + onComputer()} danger={review.remove.length > 0}
      primaryButtonText={`${review.add.length ? 'Add' : 'Remove'} ${names.length} runner${names.length === 1 ? '' : 's'}`} secondaryButtonText="Cancel"
      primaryButtonDisabled={!!review.problem || (review.add.length > 0 && !profile && !token.trim())}
      onRequestClose={() => { setReview(undefined); setToken(''); }} onRequestSubmit={apply}>
      <p>{review.add.length ? 'Adds' : 'Removes'} {names.join(', ')}.{review.remove.length > 0 && ' A runner that is running a job is not removed.'}</p>
      {review.problem && <InlineNotification kind="error" lowContrast hideCloseButton title={'Not supported on ' + here()} subtitle={review.problem} />}
      {review.add.length > 1 && <p>The changes for {names[0]}; the others are set up the same way, each with its own name and work folder:</p>}
      <ul className="review-list">{review.items.map((item) => <li key={item.title}><strong>{item.title}</strong> {item.detail}{item.risk && <em> {item.risk}</em>}</li>)}</ul>
      {review.add.length > 0 && !profile && <PasswordInput id="jobs-token" labelText="Registration token" autoComplete="off" value={token}
        helperText={'Copy it from ' + settingsURL(runner.record.request.target) + ' (New runner). It is used for these runners and not saved.'} onChange={(event) => setToken(event.target.value)} />}
    </Dialog>}
  </>;
}

// What can change on a runner that is already set up, and what starts from its settings.
export function RunnerSettings({ runner, all, profile, onChanged }: { runner: LocalRunner; all: LocalRunner[]; profile: string; onChanged: () => void }) {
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
    const user = cloneUser.trim();
    if (user && user !== request.user) { request.user = user; request.create_user = current.create_user; }
    if (request.jit && !profile) throw new Error('A just-in-time runner registers through an account for each job: choose an account in the top bar.');
    await preview('Clone ' + name + ' as ' + cloneName, request, { needsToken: !profile && !request.jit });
  });
  return <section className="ops-panel" aria-label="Settings">
    <ConcurrentJobs runner={runner} all={all} profile={profile} onChanged={onChanged} />
    <h2 className="section-heading">Labels and access</h2>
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
    <Button size="sm" disabled={!!op.busy || folders.some((folder) => !folder.path.trim())} onClick={reconfigure}>Save changes</Button>
    <h2 className="section-heading">Clone</h2>
    <p>Sets up another runner with these settings under a name of your choice.</p>
    <TextInput id="life-clone" labelText="New runner name" value={cloneName} onChange={(event) => setCloneName(event.target.value.trim())} />
    <TextInput id="life-clone-user" labelText="Run the clone as this user (optional)" helperText="Leave empty to follow the source runner’s user choice."
      value={cloneUser} onChange={(event) => setCloneUser(event.target.value)} />
    <Button size="sm" kind="secondary" disabled={!cloneName || !!op.busy} onClick={clone}>Review clone</Button>
    {!profile && <p className="helper">Without an account, the review asks for a registration token copied from GitHub.</p>}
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
    <p>To reconfigure or clone a runner, open it in Runners and choose Settings.</p>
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
