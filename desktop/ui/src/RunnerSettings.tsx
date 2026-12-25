import { useEffect, useState } from 'react';
import { Button, Checkbox, InlineLoading, InlineNotification, NumberInput, PasswordInput, Select, SelectItem } from '@carbon/react';
import { api, here, jobAtRisk, jobUnknown, needsForce, onComputer, renamedTo } from './backend';
import type { AdoptCandidate, FolderGrant, LocalRunner, RunnerPlan, RunnerRequest, RunnerScale } from './backend';
import { JobChoice, JobSettingsFields, jobSettingsOf, jobSettingsRequest, jobSettingsValid, useWaiting, type JobPolicy } from './Care';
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

// NAME-1 is the runner itself and NAME-2, NAME-3… are its copies (older versions left the runner without a number).
// They take the same jobs: same target, group and labels. PlanScale in internal/runners decides what changes.
const sameJobs = ({ record: { request } }: LocalRunner) =>
  JSON.stringify([request.target.host, request.target.scope, request.target.name, request.group ?? '', [...request.labels ?? []].sort()]);
function copiesOf(source: LocalRunner, all: LocalRunner[]) {
  const prefix = source.record.request.name.replace(/-1$/, '') + '-';
  const number = ({ record: { request: { name } } }: LocalRunner) => name.startsWith(prefix) && /^[1-9]\d*$/.test(name.slice(prefix.length)) ? Number(name.slice(prefix.length)) : 0;
  return all.filter((item) => number(item) > 1 && sameJobs(item) === sameJobs(source)).sort((a, b) => number(a) - number(b));
}

// A GitHub runner takes one job at a time, so more jobs at once means more runners with the same settings.
function ConcurrentJobs({ runner, all, profile, onChanged, onRenamed }: {
  runner: LocalRunner; all: LocalRunner[]; profile: string; onChanged: () => void; onRenamed: (to: string, text: string) => void;
}) {
  const op = useOperation();
  const name = runner.record.request.name;
  const copies = copiesOf(runner, all);
  const source = all.find((item) => item !== runner && copiesOf(item, all).includes(runner));
  const now = copies.length + 1;
  const [jobs, setJobs] = useState(now);
  const [plan, setPlan] = useState<RunnerScale & { setup?: RunnerPlan }>();
  const [rename, setRename] = useState(true);
  const [force, setForce] = useState(false);
  const [registration, setRegistration] = useState('');
  const [removal, setRemoval] = useState('');
  const [done, setDone] = useState('');
  useEffect(() => setJobs(now), [now]);
  const valid = Number.isInteger(jobs) && jobs >= 1 && jobs <= maxJobs;
  const close = () => { setPlan(undefined); setRegistration(''); setRemoval(''); };

  const prepare = () => op.run('Checking…', async () => {
    setDone('');
    setForce(false);
    setRename(true);
    const next = await api.planRunnerScale(name, jobs);
    setPlan({ ...next, setup: next.add.length ? await api.previewRunner(next.add[0], profile) : undefined });
  });
  const apply = () => {
    if (!plan) return;
    const tokens = [profile ? '' : registration.trim(), profile ? '' : removal.trim()];
    const to = rename ? plan.rename : undefined;
    close();
    void op.run(plan.add.length ? 'Adding runners…' : plan.remove.length ? 'Removing runners…' : 'Renaming…', async () => {
      let current = '';
      const left: string[] = [];
      try {
        for (const request of plan.add) { current = request.name; await api.addRunner(request, profile, tokens[0]); }
        for (const copy of plan.remove) {
          current = copy;
          const record = all.find((item) => item.record.request.name === copy)?.record;
          const result = await api.removeRunner(copy, { unregister: record?.registered ?? true, delete_workspace: true, delete_user: record?.request.create_user ?? false, force }, profile, tokens[1]);
          left.push(...(result?.left ?? []).map((text) => `${copy}: ${text}`));
        }
        if (to) { current = name; await api.renameRunner(name, to, profile, tokens[0], tokens[1], force); }
        const text = (jobs === 1 ? 'Takes one job at a time.' : `Takes up to ${jobs} jobs at the same time.`) + (left.length ? ` Left behind: ${left.join('; ')}` : '');
        if (to) onRenamed(to, `${text} Renamed ${name} to ${to}.`); else setDone(text);
      } catch (failure) {
        const text = `Stopped at ${current}; changes made before it are kept. ${message(failure)}`;
        const moved = renamedTo(text); // this page is gone with the old name, so the next one says it
        if (!moved) throw new Error(text);
        onRenamed(moved, text);
      } finally {
        onChanged();
      }
    });
  };
  const names = plan ? [...plan.add.map((request) => request.name), ...plan.remove] : [];
  const renaming = Boolean(plan?.rename) && rename;
  const needs = { registration: !profile && (Boolean(plan?.add.length) || renaming), removal: !profile && (Boolean(plan?.remove.length) || renaming) };

  return <>
    <h2 className="section-heading">Jobs at the same time</h2>
    {source ? <p>This runner is one of the copies of {source.record.request.name}. Change the number of jobs there.</p>
      : runner.record.request.jit ? <p>A just-in-time runner takes one job at a time. Clone it to serve more.</p> : <>
        <NumberInput id="life-jobs" label="Jobs at the same time" min={1} max={maxJobs} step={1} value={jobs} disabled={!!op.busy}
          invalid={!valid} invalidText={`Enter a number from 1 to ${maxJobs}.`}
          helperText="A GitHub runner takes one job at a time, so the app adds numbered copies of this runner with the same settings. They share this computer’s processor, memory and disk."
          onChange={(_, { value }) => setJobs(value === '' ? NaN : Number(value))} />
        {copies.length > 0 && <p className="helper">Copies: {copies.map((item) => item.record.request.name).join(', ')}. Later changes to this runner’s settings don’t reach them; one with other labels no longer counts here.</p>}
        <Button size="sm" disabled={!valid || jobs === now || !!op.busy} onClick={prepare}>Review change</Button>
      </>}
    <Status {...op} />
    {done && <InlineNotification kind="success" lowContrast hideCloseButton title={done} />}
    {plan && <Dialog modalHeading={`${jobs === 1 ? 'One job' : `Up to ${jobs} jobs`} at the same time` + onComputer()} danger={plan.remove.length > 0}
      primaryButtonText={plan.add.length && plan.remove.length ? 'Apply' : names.length ? `${plan.add.length ? 'Add' : 'Remove'} ${names.length} runner${names.length === 1 ? '' : 's'}` : 'Rename runner'} secondaryButtonText="Cancel"
      primaryButtonDisabled={plan.setup?.supported === false || (!names.length && !renaming) || (needs.registration && !registration.trim()) || (needs.removal && !removal.trim() && !force)}
      onRequestClose={close} onRequestSubmit={apply}>
      {plan.add.length > 0 && <p>Adds {plan.add.map((request) => request.name).join(', ')}.</p>}
      {plan.remove.length > 0 && <p>Removes {plan.remove.join(', ')}. A runner that is running a job is not removed unless you force it.</p>}
      {plan.setup?.supported === false && <InlineNotification kind="error" lowContrast hideCloseButton title={'Not supported on ' + here()} subtitle={plan.setup.reason} />}
      {plan.rename && <Checkbox id="jobs-rename" labelText={`Rename ${name} to ${plan.rename}`} checked={rename} onChange={(_, { checked }) => setRename(checked)}
        helperText="So that all of them are numbered. GitHub can’t rename a runner: it is registered again and its service restarts." />}
      {(plan.remove.length > 0 || renaming) && <Checkbox id="jobs-force" labelText="Force: cancel running jobs and go on if a step fails" checked={force} onChange={(_, { checked }) => setForce(checked)} />}
      <ul className="review-list">{plan.review.map((item, index) => <li key={index}><strong>{item.title}</strong> {item.detail}{item.risk && <em> {item.risk}</em>}</li>)}</ul>
      {plan.setup && <>
        <p>{plan.add.length > 1 ? `The changes for ${names[0]}; the others are set up the same way, each with its own name and work folder:` : `The changes for ${names[0]}:`}</p>
        <ul className="review-list">{plan.setup.review.map((item) => <li key={item.title}><strong>{item.title}</strong> {item.detail}{item.risk && <em> {item.risk}</em>}</li>)}</ul>
      </>}
      {needs.registration && <PasswordInput id="jobs-token" labelText="Registration token" autoComplete="off" value={registration}
        helperText={'Copy it from ' + settingsURL(runner.record.request.target) + ' (New runner). It is used for these runners and not saved.'} onChange={(event) => setRegistration(event.target.value)} />}
      {needs.removal && <PasswordInput id="jobs-removal-token" labelText="Removal token" autoComplete="off" value={removal}
        helperText={'Copy it from ' + settingsURL(runner.record.request.target) + ' (a runner, then Remove). It is not saved.'} onChange={(event) => setRemoval(event.target.value)} />}
    </Dialog>}
  </>;
}

// What can change on a runner that is already set up, and what starts from its settings.
export function RunnerSettings({ runner, all, linux, profile, onChanged, onRenamed }: {
  runner: LocalRunner; all: LocalRunner[]; linux: boolean; profile: string; onChanged: () => void; onRenamed: (to: string, text: string) => void;
}) {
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
  const [jobSettings, setJobSettings] = useState(() => jobSettingsOf(current));
  const [policy, setPolicy] = useState<JobPolicy>('wait');
  const { id: waitID, waiting, follow: followJob, stop } = useWaiting();
  // Consent to cancel covers the job it was given for, not a later one.
  useEffect(() => setPolicy('wait'), [runner.service.busy]);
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
    setJobSettings(jobSettingsOf(request));
  }, [saved]);
  const risky = jobAtRisk(runner) || needsForce(op.error);
  const choice = jobUnknown(runner) && policy === 'wait' ? '' : policy;
  const reconfigure = () => op.run('Reconfiguring…', async () => {
    follow();
    const want = { ...current, labels: labelList(labels), group, start_at_boot: boot, docker, docker_rootful: docker && !!current.docker_rootful,
      folders: folders.map((grant) => ({ ...grant, path: grant.path.trim() })), outbound: web ? 'web' as const : '' as const, ...jobSettingsRequest(jobSettings) };
    await followJob(api.reconfigureRunner(want, profile, risky && choice === 'cancel', risky && choice === 'wait' ? waitID : ''));
    setPolicy('wait');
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
    <ConcurrentJobs runner={runner} all={all} profile={profile} onChanged={onChanged} onRenamed={onRenamed} />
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
    <JobSettingsFields id="life" value={jobSettings} onChange={setJobSettings} linux={linux} />
    {risky && <><p className="helper">Saving restarts the service. New labels and the runner group apply on GitHub at once, also when the rest waits.</p>
      <JobChoice id="life-job" value={choice} onChange={setPolicy} canWait={!jobUnknown(runner)} disabled={!!op.busy} cancelText="Cancel a running job and save now" /></>}
    <div className="toolbar">
      <Button size="sm" disabled={!!op.busy || folders.some((folder) => !folder.path.trim()) || !jobSettingsValid(jobSettings) || (risky && !choice)} onClick={reconfigure}>Save changes</Button>
      {waiting && <><InlineLoading description="Waiting for the job to finish… Leaving this page stops waiting." /><Button size="sm" kind="tertiary" onClick={stop}>Stop waiting</Button></>}
    </div>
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
