import { Browser, Events } from '@wailsio/runtime';
import { useEffect, useId, useRef, useState } from 'react';
import { Button, Checkbox, InlineLoading, PasswordInput, RadioButton, RadioButtonGroup } from '@carbon/react';
import { api, authorizes, jobAtRisk, needsForce, onComputer } from './backend';
import type { LocalRunner, ReviewItem, RunnerRequest, SetupStep } from './backend';
import { Dialog, ErrorNotice, StepList, TextInput, message, settingsURL, useProgress } from './ui';

// What a change does about a running job: leave the runner as it is, wait for the job, or cancel it.
export type JobPolicy = 'leave' | 'wait' | 'cancel' | '';

export function JobChoice({ id, value, onChange, cancelText, leaveText, canWait = true, disabled }: {
  id: string; value: JobPolicy; onChange: (value: JobPolicy) => void; cancelText: string; leaveText?: string; canWait?: boolean; disabled?: boolean;
}) {
  return <RadioButtonGroup legendText="If a job is running" name={id} orientation="vertical" valueSelected={value} disabled={disabled}
    onChange={(next) => onChange(next as JobPolicy)}>
    {leaveText && <RadioButton id={id + '-leave'} value="leave" labelText={leaveText} />}
    <RadioButton id={id + '-wait'} value="wait" labelText="Wait until the job finishes, then go ahead" disabled={disabled || !canWait} />
    <RadioButton id={id + '-cancel'} value="cancel" labelText={cancelText} />
  </RadioButtonGroup>;
}

// Follows a call that first waits for a job. Only while it waits can the person stop it: the change
// itself runs to its end. Give id to the call; leaving the page stops waiting too.
export function useWaiting() {
  const id = useId();
  const call = useRef<{ cancel: () => void } | undefined>(undefined);
  const stopped = useRef(false);
  const [waiting, setWaiting] = useState(false);
  const now = useRef(false);
  const show = (value: boolean) => { now.current = value; setWaiting(value); };
  const stop = () => { if (now.current) { stopped.current = true; call.current?.cancel(); } };
  useEffect(() => {
    const off = Events.On('runner:progress', (event: { data: { runner: string; step: SetupStep } }) => {
      if (event.data?.runner === id && event.data.step.name === 'wait') show(event.data.step.status === 'running');
    });
    return () => { off(); stop(); };
  }, [id]);
  async function follow<T>(pending: Promise<T> & { cancel: () => void }) {
    call.current = pending;
    stopped.current = false;
    try { return await pending; } catch (failure) {
      if (stopped.current) throw new Error('Stopped waiting for the job.');
      throw failure;
    } finally { show(false); }
  }
  return { id, waiting, follow, stop };
}

// Variables and limits as they are typed.
export type JobSettings = { env: { name: string; value: string }[]; cpus: string; memory: string };
export const jobSettingsOf = (request?: RunnerRequest): JobSettings => ({
  env: Object.entries(request?.env ?? {}).map(([name, value]) => ({ name, value })),
  cpus: request?.cpu_percent ? String(request.cpu_percent / 100) : '',
  memory: request?.memory_mb ? String(request.memory_mb / 1024) : '',
});
export const jobSettingsRequest = ({ env, cpus, memory }: JobSettings) => ({
  env: env.length ? Object.fromEntries(env.map(({ name, value }) => [name.trim(), value])) : undefined,
  cpu_percent: Math.round(Number(cpus) * 100) || undefined,
  memory_mb: Math.round(Number(memory) * 1024) || undefined,
});
// The same rules as checkEnv in internal/runners.
const maxEnv = 50;
const envProblem = (env: JobSettings['env'], index: number) => {
  const name = env[index].name.trim();
  if (/^(PATH$|GITHUB_|RUNNER_|ACTIONS_RUNNER_INPUT_)/i.test(name)) return 'The runner sets this one itself.';
  if (name && !/^[A-Za-z_][A-Za-z0-9_]*$/.test(name)) return 'Use letters, digits and underscores, not starting with a digit.';
  return name && env.findIndex((item) => item.name.trim() === name) !== index ? 'This name is already in the list.' : '';
};
const limitProblem = (text: string, least: number) => text.trim() && !(Number(text) >= least) ? `Enter a number from ${least}, or leave it empty.` : '';
export const jobSettingsValid = ({ env, cpus, memory }: JobSettings) =>
  env.every((item, index) => item.name.trim() && !envProblem(env, index)) && !limitProblem(cpus, 0.1) && !limitProblem(memory, 0.5);

export function JobSettingsFields({ id, value, onChange, linux }: { id: string; value: JobSettings; onChange: (value: JobSettings) => void; linux: boolean }) {
  const setEnv = (index: number, part: Partial<JobSettings['env'][number]>) =>
    onChange({ ...value, env: value.env.map((item, i) => i === index ? { ...item, ...part } : item) });
  const add = useRef<HTMLButtonElement>(null); // takes the focus of a removed row
  const limitHelp = (text: string) => linux ? text : 'Needs Linux.';
  return <>
    <fieldset className="stack-tight"><legend className="cds--label">Variables for every job, such as a proxy</legend>
      {value.env.map((item, index) => <div className="form-row" key={index}>
        <div className="field"><TextInput id={`${id}-env-name-${index}`} labelText={`Variable ${index + 1} name`} placeholder="HTTPS_PROXY" value={item.name}
          maxLength={100}
          helperText={item.name.trim() ? '' : 'Enter a name, or remove this variable.'} invalid={!!envProblem(value.env, index)} invalidText={envProblem(value.env, index)} onChange={(event) => setEnv(index, { name: event.target.value })} /></div>
        <div className="field"><TextInput id={`${id}-env-value-${index}`} labelText={`Variable ${index + 1} value`} placeholder="http://proxy.example:3128" value={item.value} maxLength={4096}
          onChange={(event) => setEnv(index, { value: event.target.value })} /></div>
        <Button kind="ghost" size="md" onClick={() => { onChange({ ...value, env: value.env.filter((_, i) => i !== index) }); add.current?.focus(); }}>Remove variable {index + 1}</Button>
      </div>)}
      <div><Button ref={add} kind="tertiary" size="sm" disabled={value.env.length >= maxEnv} onClick={() => onChange({ ...value, env: [...value.env, { name: '', value: '' }] })}>Add variable</Button></div>
      <p className="description">HTTPS_PROXY, HTTP_PROXY and NO_PROXY are also used by the runner itself. Values are kept in plain text and every job can read them: put secrets in GitHub’s secrets.</p>
    </fieldset>
    <fieldset className="stack-tight"><legend className="cds--label">Limits for the runner and its jobs together</legend>
      <div className="form-row">
        <div className="field"><TextInput id={id + '-cpus'} labelText="Most processors" inputMode="decimal" placeholder="No limit" value={value.cpus} disabled={!linux}
          helperText={limitHelp('Such as 1.5.')} invalid={!!limitProblem(value.cpus, 0.1)} invalidText={limitProblem(value.cpus, 0.1)} onChange={(event) => onChange({ ...value, cpus: event.target.value })} /></div>
        <div className="field"><TextInput id={id + '-memory'} labelText="Most memory in GiB" inputMode="decimal" placeholder="No limit" value={value.memory} disabled={!linux}
          helperText={limitHelp('A job that needs more is ended.')} invalid={!!limitProblem(value.memory, 0.5)} invalidText={limitProblem(value.memory, 0.5)} onChange={(event) => onChange({ ...value, memory: event.target.value })} /></div>
      </div>
      {linux && <p className="description">Docker containers run outside the runner’s service and are not limited.</p>}
    </fieldset>
  </>;
}

// GitHub deletes a runner that stays offline for long; this registers it again and keeps everything else.
export function RegisterRunner({ runner, account, onClose }: { runner: LocalRunner; account: string; onClose: (done: boolean, changed?: boolean) => void }) {
  const { name, target } = runner.record.request;
  const [plan, setPlan] = useState<ReviewItem[]>();
  const [token, setToken] = useState('');
  const [force, setForce] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [steps, setSteps] = useProgress(name);
  const risky = jobAtRisk(runner) || needsForce(error) || force;
  const url = settingsURL(target);
  useEffect(() => {
    let current = true;
    api.planRunnerRegister(name).then((items) => { if (current) setPlan(items); }, (failure) => { if (current) setError(message(failure)); });
    return () => { current = false; };
  }, [name]);
  async function submit() {
    const secret = token.trim();
    setToken('');
    setBusy(true);
    setError('');
    setSteps([]);
    try {
      await api.registerRunner(name, account, account ? '' : secret, force);
      onClose(true);
    } catch (failure) {
      setError(message(failure));
      setBusy(false);
    }
  }
  return <Dialog hasScrollingContent danger={force} modalHeading={'Register ' + name + ' again' + onComputer()} modalLabel={target.name}
    primaryButtonText="Register again" secondaryButtonText="Cancel" primaryButtonDisabled={busy || !plan || (!account && !token.trim()) || (risky && !force)}
    onRequestClose={() => { if (!busy) onClose(false, steps.length > 0); }} onRequestSubmit={() => void submit()}>
    <div className="stack">
      <p>For a runner GitHub no longer has. GitHub deletes one that stays offline for long, and an administrator can delete it there. {authorizes()}</p>
      {plan && <dl className="details-list" aria-label="What this changes">
        {plan.map((item) => <div key={item.title} className="details-row"><dt>{item.title}</dt>
          <dd>{item.detail}{item.risk && <strong className="risk"> {item.risk}</strong>}</dd></div>)}
      </dl>}
      {!account && <>
        <p>Open <button type="button" className="link-button" onClick={() => void Browser.OpenURL(url + '/new')}>{url + '/new'}</button> and copy the value after <code>--token</code>. It works for one hour and is never saved.</p>
        <PasswordInput id="register-token" labelText="Registration token" autoComplete="off" value={token} disabled={busy} onChange={(event) => setToken(event.target.value)} data-modal-primary-focus />
      </>}
      {risky && <Checkbox id="register-force" labelText="Cancel a running job and register now" checked={force} disabled={busy} onChange={(_, { checked }) => setForce(checked)} />}
      {busy && steps.length === 0 && <InlineLoading description="Working…" />}
      <StepList steps={steps} label="Registration progress" />
      <ErrorNotice error={error} title="It isn’t registered yet" />
    </div>
  </Dialog>;
}
