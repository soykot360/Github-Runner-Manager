import { Fragment, useEffect, useState, type ReactNode } from 'react';
import {
  Button, Checkbox, InlineNotification, PasswordInput, Tab, TabList, TabPanel, TabPanels, Tabs,
  Table, TableBody, TableCell, TableContainer, TableHead, TableHeader, TableRow, Tag,
} from '@carbon/react';
import { accountLabel, api, currentAddress, here, authorizes, onComputer } from './backend';
import type { Account, Background, Check, Health, RestoreReport } from './backend';
import { AdoptRunner } from './RunnerSettings';
import { Dialog, EmptyState, LongText, Status, TextInput, useAfterChange, useOperation } from './ui';

type Props = { profiles: Account[]; profile: string };

const gib = (bytes: number) => (bytes / 2 ** 30).toFixed(1) + ' GiB';

function SimpleTable({ title, headers, rows, empty }: { title: string; headers: string[]; rows: ReactNode[][]; empty: string }) {
  if (!rows.length) return <EmptyState title={empty} />;
  return <TableContainer title={title}>
    <Table size="sm" aria-label={title}>
      <TableHead><TableRow>{headers.map((header) => <TableHeader key={header}>{header}</TableHeader>)}</TableRow></TableHead>
      <TableBody>{rows.map((row, i) => <TableRow key={i}>{row.map((cell, j) => <TableCell key={j}>{typeof cell === 'string' ? <LongText>{cell}</LongText> : cell}</TableCell>)}</TableRow>)}</TableBody>
    </Table>
  </TableContainer>;
}

function Checks({ checks, label }: { checks: Check[]; label: string }) {
  return <SimpleTable title={label} headers={['Check', 'Result', 'Detail']} empty="Nothing to report."
    rows={checks.map((check) => [check.name, <Tag key="t" size="sm" type={check.ok ? 'green' : 'red'}>{check.ok ? 'OK' : 'Problem'}</Tag>, check.detail])} />;
}

function HealthPanel({ profile }: { profile: string }) {
  const op = useOperation();
  const [health, setHealth] = useState<Health>();
  const [url, setUrl] = useState('');
  const [workspace, setWorkspace] = useState('');
  const [checks, setChecks] = useState<Check[]>();
  const [checked, setChecked] = useState<[string, string]>(); // what the shown preflight was about
  const load = () => op.run('Reading health…', async () => setHealth(await api.hostHealth(profile)));
  useEffect(() => { void load(); }, [profile]);
  useAfterChange(() => {
    api.hostHealth(profile).then(setHealth, () => {});
    if (checked) api.preflight(...checked).then(setChecks, () => {});
  });
  return <section className="ops-panel" aria-labelledby="health-heading">
    <h2 id="health-heading" className="section-heading">{here() === 'this computer' ? 'This computer' : here()}</h2>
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
    {!currentAddress() && <WhileClosed />}
    <h3 className="section-heading">Preflight</h3>
    <p>Check disk space, the workspace mount, GitHub connectivity and dependencies before setting up a runner.</p>
    <TextInput id="preflight-url" labelText="Repository or organization URL" placeholder="https://github.com/OWNER/REPO" value={url} onChange={(event) => setUrl(event.target.value)} />
    <TextInput id="preflight-workspace" labelText="Work folder (optional)" value={workspace} onChange={(event) => setWorkspace(event.target.value)} />
    <Button size="sm" kind="tertiary" disabled={!url || !!op.busy} onClick={() => op.run('Checking…', async () => { setChecks(await api.preflight(url, workspace)); setChecked([url, workspace]); })}>Run preflight</Button>
    {checks && <Checks checks={checks} label="Preflight" />}
    <RunnerLibraries />
  </section>;
}

// The app keeps watching this computer's runners from the menu bar or notification area.
function WhileClosed() {
  const op = useOperation();
  const [value, setValue] = useState<Background>();
  useEffect(() => { void op.run('Reading settings…', async () => setValue(await api.background())); }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const save = (next: Background) => op.run('Saving…', async () => { await api.setBackground(next); setValue(next); });
  return <>
    <h3 className="section-heading">While the window is closed</h3>
    <p>The app checks this computer’s runners every minute and shows their state in the menu bar or notification area. Other computers are not checked.</p>
    {value && <fieldset className="stack-tight"><legend className="cds--label">Background</legend>
      <Checkbox id="background-notify" labelText="Notify me when a runner stops, or disk space or memory runs low" checked={value.notify}
        onChange={(_, { checked }) => void save({ ...value, notify: checked })} />
      <Checkbox id="background-login" labelText="Start the app when I sign in" checked={value.at_login}
        helperText="So that it can notify you. Runners start with the computer either way." onChange={(_, { checked }) => void save({ ...value, at_login: checked })} />
    </fieldset>}
    <Status {...op} />
  </>;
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
    <p>Setup installs the libraries a runner needs. Check {here()}, then install the missing ones from the system’s package sources without setting up a runner.</p>
    <div className="button-row">
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={check}>Check runner libraries</Button>
      <Button size="sm" disabled={!missing?.length || !!op.busy} onClick={() => setConfirming(true)}>Install missing libraries…</Button>
    </div>
    {missing && (missing.length ? <SimpleTable title="Missing runner libraries" headers={['Package']} empty="" rows={missing.map((item) => [item])} />
      : <InlineNotification kind="success" lowContrast hideCloseButton title="All runner libraries are present" subtitle="macOS and Windows need none." />)}
    {done && <p role="status" className="feedback">{done}</p>}
    {confirming && missing && <Dialog size="sm" modalHeading="Install runner libraries?" primaryButtonText="Install" secondaryButtonText="Cancel"
      onRequestClose={() => setConfirming(false)} onRequestSubmit={install}>
      <p>Installs the packages that provide {missing.join(', ')} with apt-get from the package sources configured on {here()}. {authorizes()} No runner changes.</p>
    </Dialog>}
    <Status {...op} />
  </>;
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
  return <section className="ops-panel" aria-labelledby="backup-heading">
    <h2 id="backup-heading" className="section-heading">Runner state backup</h2>
    <p>Saves the runner journals, roles, the folder permissions setup replaced and the rights it added, encrypted with a passphrase. No registration credentials are included. Restoring brings back only journals that are missing here, for runners still installed, so removal can undo exactly what setup changed.</p>
    <div className="button-row">
      <Button size="sm" kind="secondary" disabled={!!op.busy} onClick={() => setMode('save')}>Back up runner state</Button>
      <Button size="sm" kind="tertiary" disabled={!!op.busy} onClick={() => setMode('restore')}>Restore runner state</Button>
    </div>
    {notice && <p role="status" className="feedback">{notice}</p>}
    {report && <SimpleTable title="Restore result" headers={['Runner', 'Result']} empty="The backup holds no runners."
      rows={[...(report.restored ?? []).map((name) => [name, 'Restored']), ...Object.entries(report.skipped ?? {}).map(([name, why]) => [name, 'Skipped: ' + why])]} />}
    {report && <p role="status" className="feedback">Roles: {report.access_policy}.{report.format === 'ghrunner-state/1' ? ' This was a version 1 backup; make a new one.' : ''}</p>}
    {mode && <Dialog size="sm" modalHeading={(restore ? 'Restore runner state' : 'Back up runner state') + onComputer()} primaryButtonText="Choose file"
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
  </section>;
}

export function Operations({ profiles, profile }: Props) {
  const account = profiles.find((item) => item.id === profile);
  return <>
    <p className="helper">{account ? `GitHub state and registration tokens use ${accountLabel(account)}. Change it in the bar at the top.`
      : 'No GitHub account is chosen: local operations work, and GitHub state is unavailable.'}</p>
    <Tabs>
      <TabList aria-label="Operations">
        <Tab>Health</Tab><Tab>Adopt a runner</Tab><Tab>Backup</Tab>
      </TabList>
      <TabPanels>
        <TabPanel><HealthPanel profile={profile} /></TabPanel>
        <TabPanel><AdoptRunner profile={profile} /></TabPanel>
        <TabPanel><RunnerStateBackup /></TabPanel>
      </TabPanels>
    </Tabs>
  </>;
}
