import { useEffect, useRef, useState } from 'react';
import {
  Accordion, AccordionItem, Button, Checkbox, CheckboxGroup, InlineLoading, MenuButton, MenuItem, MenuItemDivider, RadioButton, RadioButtonGroup, Table, TableBody, TableCell, TableContainer, TableHead, TableHeader, TableRow, Tag,
} from '@carbon/react';
import { Add, Renew } from '@carbon/icons-react';
import { api, jobAtRisk } from './backend';
import type { LocalRunner, UpdateResult } from './backend';
import { summary, updateFor } from './Runners';
import { Dialog, ErrorNotice, LongText, TextInput, message } from './ui';

const key = 'grm.computers';

// SSH addresses only: keys, passwords and host settings stay with ssh itself.
export function storedComputers(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? '[]');
    return Array.isArray(value) ? value.filter((item) => typeof item === 'string') : [];
  } catch {
    return [];
  }
}

export function storeComputers(computers: string[]) {
  try { localStorage.setItem(key, JSON.stringify(computers)); } catch { /* the list stays for this session */ }
}

// What the backend says about a computer without the app, or with one that can't answer (connectionError in remote.go).
const notInstalled = 'does not have GitHub Runner Manager';
const tooOld = 'is too old to be managed from here';

const nameKey = 'grm.computer-names';

export function storedNames(): Map<string, string> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(nameKey) ?? '{}');
    return new Map(Object.entries(value ?? {}).filter((entry): entry is [string, string] => typeof entry[1] === 'string' && !!entry[1]));
  } catch {
    return new Map();
  }
}

export function storeNames(names: Map<string, string>) {
  try { localStorage.setItem(nameKey, JSON.stringify(Object.fromEntries(names))); } catch { /* the names stay for this session */ }
}

// What the list shows about a computer; each part arrives on its own.
type Info = {
  loading: boolean; version?: string; problem?: string; update?: UpdateResult | null; updateProblem?: string;
  runners?: LocalRunner[]; runnerVersion?: string; runnersProblem?: string;
};

// One line of the update dialog: the app of a computer, or its outdated runners.
type Task = { address: string; text: string } & ({ kind: 'app'; found?: UpdateResult } | { kind: 'runners'; names: string[] });
const taskKey = (task: Task) => task.kind + ' ' + task.address;

const outdatedRunners = (info?: Info) => (info?.runners ?? []).filter((runner) => updateFor(runner, info?.runnerVersion));
const plural = (count: number) => `${count} ${count === 1 ? 'runner' : 'runners'}`;

const focusHeading = () => document.querySelector<HTMLElement>('main h1')?.focus();

// Stays mounted while hidden, so an update of another computer keeps its result.
export function Computers({ visible, computers, nameOf, rename, current, changing, change, choose, account, openUpdates, showRunners }: {
  visible: boolean; computers: string[]; nameOf: (address: string) => string; rename: (address: string, name: string) => void; current: string; changing: boolean; change: (update: (computers: string[]) => string[]) => void; choose: (address: string) => void;
  account: string; openUpdates: () => void; showRunners: (address: string) => void;
}) {
  const [address, setAddress] = useState('');
  const [name, setName] = useState('');
  const [adding, setAdding] = useState(false); // the Add dialog; it stays open until the computer answers
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [update, setUpdate] = useState<{ address: string; found: UpdateResult }>();
  const [renaming, setRenaming] = useState<{ address: string; name: string }>();
  const [missing, setMissing] = useState<{ address: string; label: string; add: boolean; product: 'cli' | 'desktop' | 'installed' }>();
  const [found, setFound] = useState<{ all: string[]; chosen: string[] }>();
  const [infos, setInfos] = useState<ReadonlyMap<string, Info>>(new Map());
  const [updating, setUpdating] = useState<{ targets: string[]; skipped: string[]; forced?: string }>(); // forced: the busy runners the user agreed to interrupt
  const [results, setResults] = useState<{ name: string; done: string; error: string }[]>([]);
  const reads = useRef(new Map<string, number>()); // the newest read of each computer; older answers are dropped
  const readAs = useRef(account); // a ref, so a read after a long update uses the account chosen by then
  const shownBefore = useRef(false);
  async function read(target: string) {
    const id = (reads.current.get(target) ?? 0) + 1;
    reads.current.set(target, id);
    const put = (next: Partial<Info>) => {
      if (reads.current.get(target) === id) setInfos((all) => new Map(all).set(target, { loading: true, ...all.get(target), ...next }));
    };
    put({ loading: true });
    try {
      put({ version: await (target ? api.checkComputer(target) : api.version()), problem: '' });
      await Promise.all([
        (target ? api.checkComputerUpdate(target) : api.checkUpdate()).then(
          (update) => put({ update, updateProblem: '' }), (failure) => put({ update: undefined, updateProblem: message(failure) })),
        Promise.all([api.runnersOf(target, readAs.current), api.runnerDefaultsOf(target)]).then(
          ([runners, defaults]) => put({ runners: runners ?? [], runnerVersion: defaults?.runner_version, runnersProblem: '' }),
          (failure) => put({ runners: undefined, runnersProblem: message(failure) })),
      ]);
    } catch (failure) {
      put({ version: '', problem: message(failure), update: undefined, updateProblem: '', runners: undefined, runnersProblem: '' });
    }
    put({ loading: false });
  }
  // An updated runner needs a few seconds to connect to GitHub again.
  function readAfterChange(target: string) {
    void read(target);
    window.setTimeout(() => { if (reads.current.has(target)) void read(target); }, 10_000);
  }
  // Read whenever the page is shown, because runners change on other pages, and when a computer is added.
  // The account tells which version a runner that updated itself has.
  useEffect(() => {
    const again = !shownBefore.current || readAs.current !== account;
    shownBefore.current = visible;
    if (!visible) return;
    readAs.current = account;
    for (const target of ['', ...computers]) if (again || !reads.current.has(target)) void read(target);
  }, [visible, computers, account]); // eslint-disable-line react-hooks/exhaustive-deps
  function forget(target: string) {
    reads.current.delete(target);
    setInfos((all) => { const next = new Map(all); next.delete(target); return next; });
  }
  // This computer's own app restarts to update, so that stays under Application updates.
  function tasksFor(target: string): Task[] {
    const info = infos.get(target);
    const { update } = info ?? {};
    const tasks: Task[] = [];
    const shown = nameOf(target) || 'This computer';
    if (target && info?.problem?.includes(tooOld)) tasks.push({ kind: 'app', address: target, text: `${shown}: app, too old → the version used here` });
    else if (target && update?.status === 'available' && update.artifact) tasks.push({ kind: 'app', address: target, found: update, text: `${shown}: app ${update.current} → ${update.version}` });
    const names = outdatedRunners(info).map((runner) => runner.record.request.name);
    if (names.length) tasks.push({ kind: 'runners', address: target, names, text: `${shown}: ${plural(names.length)} → ${info?.runnerVersion} (${names.join(', ')})` });
    return tasks;
  }
  const allTasks = ['', ...computers].flatMap(tasksFor);
  // The dialog follows what the computers answer now, so a runner that started a job since shows there.
  function openTasks(targets: string[]) {
    setUpdating({ targets, skipped: [] });
    targets.forEach((target) => void read(target));
  }
  const offered = updating?.targets.flatMap(tasksFor) ?? [];
  const chosenTasks = offered.filter((task) => !updating?.skipped.includes(taskKey(task)));
  const busyRunners = chosenTasks.flatMap((task) => task.kind === 'runners' ? outdatedRunners(infos.get(task.address)).filter((runner) => jobAtRisk(runner))
    .map((runner) => `${nameOf(task.address) || 'This computer'} · ${runner.record.request.name}`) : []).join(', ');
  const force = updating?.forced === busyRunners; // asked again when other runners are busy
  async function perform(task: Task, force: boolean) {
    const shown = nameOf(task.address) || 'This computer';
    try {
      if (task.kind === 'app') {
        const { found } = task;
        const version = found ? (await api.installComputerUpdate(task.address, found.version ?? '', found.source_commit ?? '', found.artifact?.sha256 ?? ''), found.version)
          : await api.installOnComputer(task.address, 'installed');
        return [{ name: shown, done: `App updated to ${version}`, error: '' }];
      }
      // Read again, so a runner that got a newer version meanwhile is not put back.
      const [runners, defaults] = await Promise.all([api.runnersOf(task.address, readAs.current), api.runnerDefaultsOf(task.address)]);
      const old = outdatedRunners({ loading: false, runners: runners ?? [], runnerVersion: defaults?.runner_version }).map((runner) => runner.record.request.name);
      const names = task.names.filter((name) => old.includes(name));
      const reply = names.length ? await api.updateRunnersOf(task.address, names, force) : [];
      return task.names.map((name) => {
        const i = names.indexOf(name);
        return { name: `${shown} · ${name}`, done: i < 0 ? 'Nothing to update' : 'Runner updated', error: i < 0 ? '' : reply?.[i] ? reply[i].error ?? '' : 'No result was reported' };
      });
    } catch (failure) {
      return [{ name: shown + (task.kind === 'app' ? ' · app' : ' · runners'), done: '', error: message(failure) }];
    }
  }
  function applyUpdates() {
    if (!updating) return;
    const tasks = chosenTasks;
    const targets = [...new Set(tasks.map((task) => task.address))];
    setUpdating(undefined);
    void run('Updating. This can take a few minutes…', async () => {
      // Computers side by side; on each one the app first, because it brings the runner version.
      const done = await Promise.all(targets.map(async (target) => {
        const lines = [];
        for (const task of tasks.filter((item) => item.address === target)) lines.push(...await perform(task, force));
        readAfterChange(target);
        return lines;
      }));
      setResults(done.flat());
    });
  }
  async function run(label: string, action: () => Promise<void>) {
    if (busy) return;
    setBusy(label);
    setError('');
    setNotice('');
    setResults([]);
    try {
      await action();
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy('');
    }
  }
  function addToList(target: string, label: string) {
    change((list) => list.includes(target) ? list : [...list, target]);
    if (label) rename(target, label);
    setAddress('');
    setName('');
    setAdding(false);
  }
  function installMissing() {
    if (!missing) return;
    const { address: target, label, add, product } = missing;
    setMissing(undefined);
    void run(`${product === 'installed' ? 'Updating' : 'Installing'} GitHub Runner Manager on ${nameOf(target)}. This can take a few minutes…`, async () => {
      const version = await api.installOnComputer(target, product);
      if (add) addToList(target, label); else readAfterChange(target);
      setNotice(`${product === 'installed' ? 'Updated GitHub Runner Manager to' : 'Installed GitHub Runner Manager'} ${version} on ${label || nameOf(target)}${add ? ' and added it' : ''}.`);
    });
  }
  // Offers to put the app right from here when that is what the failure is about.
  function offerInstall(failure: unknown, target: string, add: boolean, label = '') {
    const outdated = message(failure).includes(tooOld);
    if (!outdated && !message(failure).includes(notInstalled)) throw failure;
    setAdding(false);
    setMissing({ address: target, label, add, product: outdated ? 'installed' : 'cli' });
  }
  const check = (target: string, add: boolean, label = '') => run(`Connecting to ${nameOf(target)}…`, async () => {
    let version: string;
    try {
      version = await api.checkComputer(target);
    } catch (failure) {
      offerInstall(failure, target, add, label);
      return;
    }
    if (add) addToList(target, label); else void read(target);
    setNotice(`${add ? 'Added' : 'Connected to'} ${label || nameOf(target)}. It runs GitHub Runner Manager ${version}.`);
  });
  // Only names are read, and nothing connects to a computer that isn't added.
  const findComputers = () => run('Reading your SSH configuration…', async () => {
    const all = (await api.sshComputers()).filter((item) => !taken(item));
    if (all.length) setFound({ all, chosen: [] });
    else setNotice('Your SSH configuration (~/.ssh/config) names no other computers to add.');
  });
  function importFound() {
    if (!found?.chosen.length) return;
    const chosen = found.chosen;
    change((list) => [...list, ...chosen.filter((item) => !list.includes(item))]);
    setError('');
    setNotice(`Added ${chosen.join(', ')}.`);
    setFound(undefined);
  }
  const findUpdate = (target: string) => run(`Checking for an app update on ${nameOf(target)}…`, async () => {
    let found: UpdateResult;
    try {
      found = await api.checkComputerUpdate(target);
    } catch (failure) {
      offerInstall(failure, target, false);
      return;
    }
    if (found.status === 'available' && found.artifact) setUpdate({ address: target, found });
    else setNotice(found.status === 'up_to_date' ? `${nameOf(target)} has the newest version, ${found.current}.` : `No update for ${nameOf(target)}: there is no package for its system.`);
  });
  function installUpdate() {
    if (!update) return;
    const { address: target, found } = update;
    setUpdate(undefined);
    void run(`Updating ${nameOf(target)}. This can take a few minutes…`, async () => {
      await api.installComputerUpdate(target, found.version ?? '', found.source_commit ?? '', found.artifact?.sha256 ?? '');
      readAfterChange(target);
      setNotice(`${nameOf(target)} now runs GitHub Runner Manager ${found.version}.`);
    });
  }
  const wanted = address.trim();
  // Confirmations tell computers apart by name, so no two may read the same.
  const taken = (name: string, except?: string) => ['', ...computers].some((item) => item !== except
    && [item || 'This computer', nameOf(item)].some((other) => other.toLowerCase() === name.toLowerCase()));
  const known = computers.includes(wanted) || (!!wanted && taken(wanted));
  const label = name.trim();
  const labelTaken = !!label && taken(label);
  const newName = renaming?.name.trim() ?? '';
  const nameTaken = !!renaming && !!newName && taken(newName, renaming.address);
  return <section className="stack" aria-label="Computers">
    <div className="toolbar">
      <Button size="md" renderIcon={Add} disabled={!!busy} onClick={() => { setError(''); setNotice(''); setAdding(true); }}>Add computer</Button>
      <Button size="md" kind="tertiary" disabled={!!busy} onClick={() => void findComputers()}>Import from SSH configuration…</Button>
      {allTasks.length > 0 && <Button size="md" kind="tertiary" disabled={!!busy} onClick={() => openTasks(['', ...computers])}>Update all…</Button>}
      <Button size="md" kind="ghost" renderIcon={Renew} onClick={() => ['', ...computers].forEach((target) => void read(target))}>Refresh</Button>
    </div>
    {busy && !adding && <InlineLoading description={busy} />}
    {!adding && <ErrorNotice error={error} title="That didn’t work" />}
    {notice && <p role="status" className="feedback">{notice}</p>}
    {results.length > 0 && <dl className="details-list" role="status" aria-label="Update results">
      {results.map((item) => <div key={item.name} className="details-row"><dt>{item.name}</dt>
        <dd>{item.error ? <LongText><strong className="risk">Not updated</strong> · {item.error}</LongText> : item.done}</dd></div>)}
    </dl>}
    <TableContainer title="Computers" description="Choose Use, or the number of runners, to manage a computer’s runners. The bar at the top always shows the chosen one.">
      <Table size="md" aria-label="Computers">
        <TableHead><TableRow><TableHeader>Computer</TableHeader><TableHeader>App version</TableHeader><TableHeader>Runners</TableHeader><TableHeader>Actions</TableHeader></TableRow></TableHead>
        <TableBody>{['', ...computers].map((item) => {
          const shown = nameOf(item) || 'This computer';
          const info = infos.get(item);
          const tasks = tasksFor(item);
          return <TableRow key={item}>
            <TableCell>{shown} {item === current && <Tag size="sm" type="blue">Current</Tag>}{shown !== item && item && <span className="cell-detail">{item}</span>}</TableCell>
            <TableCell><AppVersion info={info} openUpdates={item ? undefined : openUpdates} /></TableCell>
            <TableCell className="runners-cell">{info?.runners ? <>
              <button type="button" className="link-button" aria-label={`${plural(info.runners.length)} on ${shown}`} disabled={item !== current && changing}
                onClick={() => { showRunners(item); focusHeading(); }}>{plural(info.runners.length)}</button>
              <LongText className="cell-detail">{summary(info.runners)}</LongText>
              {outdatedRunners(info).length > 0 && <span className="cell-detail cell-detail--warning">{outdatedRunners(info).length} can update to {info.runnerVersion}</span>}
            </> : info?.runnersProblem ? <LongText className="cell-detail">Couldn’t read them: {info.runnersProblem}</LongText>
              : info?.loading && !info.problem ? <span className="cell-detail">Reading…</span> : '–'}</TableCell>
            <TableCell className="actions-cell"><div className="toolbar" role="group" aria-label={'Actions for ' + shown}>
              {tasks.length > 0 && <Button size="sm" kind="tertiary" disabled={!!busy} onClick={() => openTasks([item])}>Update…</Button>}
              {info?.problem?.includes(notInstalled) && <Button size="sm" kind="tertiary" disabled={!!busy} onClick={() => setMissing({ address: item, label: '', add: false, product: 'cli' })}>Install…</Button>}
              <Button size="sm" kind="ghost" disabled={item === current || changing} onClick={() => { choose(item); focusHeading(); }}>Use</Button>
              {item && <MenuButton label="Actions" kind="ghost" size="sm" menuAlignment="bottom-end">
                {/* Disabled while adding, so a new name can't become a duplicate. */}
                <MenuItem label="Rename…" disabled={!!busy} onClick={() => setRenaming({ address: item, name: nameOf(item) })} />
                <MenuItem label="Check connection" onClick={() => void check(item, false)} />
                <MenuItem label="Update app…" onClick={() => void findUpdate(item)} />
                <MenuItemDivider />
                <MenuItem kind="danger" label="Remove from list" disabled={item === current && changing} onClick={() => { rename(item, ''); if (item === current) choose(''); change((list) => list.filter((other) => other !== item)); forget(item); focusHeading(); setError(''); setNotice(`Removed ${shown} from the list. Nothing changed on it.`); }} />
              </MenuButton>}
            </div></TableCell>
          </TableRow>;
        })}</TableBody>
      </Table>
    </TableContainer>
    <Accordion>
      <AccordionItem title="What another computer needs">
        <ul className="plain-list">
          <li>Linux or macOS with GitHub Runner Manager in the same version as here. On Ubuntu 24.04 and 26.04 it is installed or updated from here if it is missing or too old; on other systems install the <code>ghrunner</code> command or the desktop app there yourself. After that, update it with Update app.</li>
          <li>SSH sign-in with a key, so <code>ssh</code> with this address works in a terminal without asking anything.</li>
          <li>Root, or an account that can run <code>sudo</code> without a password, to change runners. Without it you can only look.</li>
        </ul>
        <p className="helper">Your GitHub accounts stay on this computer. Adding or removing a runner sends the other computer one token for that step, valid for an hour. Only add computers you trust.</p>
      </AccordionItem>
    </Accordion>
    {visible && adding && <Dialog size="sm" modalHeading="Add a computer" primaryButtonText="Add" secondaryButtonText={busy ? 'Continue in background' : 'Cancel'} shouldSubmitOnEnter
      primaryButtonDisabled={!!busy || !wanted || known || labelTaken} onRequestClose={() => setAdding(false)}
      onRequestSubmit={() => { if (!busy && wanted && !known && !labelTaken) void check(wanted, true, label); }}>
      <div className="stack">
        <TextInput id="computer-address" labelText="SSH address" placeholder="laptop or user@host" value={address} data-modal-primary-focus
          helperText="A name from your SSH configuration, user@host, or ssh://user@host:2222." invalid={known} invalidText={computers.includes(wanted) ? 'This computer is already in the list.' : 'Another computer already uses this name.'}
          onChange={(event) => setAddress(event.target.value)} />
        <TextInput id="computer-label" labelText="Name (optional)" placeholder="Build server" maxLength={40} value={name}
          helperText="Shown only in this app. Leave empty to show the address." invalid={labelTaken} invalidText="Another computer already uses this name."
          onChange={(event) => setName(event.target.value)} />
        {busy && <InlineLoading description={busy} />}
        <ErrorNotice error={error} title="That didn’t work" />
      </div>
    </Dialog>}
    {visible && renaming && <Dialog size="sm" modalHeading={'Rename ' + nameOf(renaming.address)} primaryButtonText="Save" secondaryButtonText="Cancel"
      primaryButtonDisabled={nameTaken} shouldSubmitOnEnter onRequestClose={() => setRenaming(undefined)}
      onRequestSubmit={() => { if (nameTaken) return; rename(renaming.address, newName); setRenaming(undefined); }}>
      <TextInput id="computer-name" labelText="Name" maxLength={40} value={renaming.name} placeholder={renaming.address}
        helperText={`Shown only in this app. Leave empty to show the address, ${renaming.address}.`} invalid={nameTaken} invalidText="Another computer already uses this name."
        onChange={(event) => setRenaming({ ...renaming, name: event.target.value })} data-modal-primary-focus />
    </Dialog>}
    {visible && missing?.product === 'installed' && <Dialog size="sm" modalHeading={'Update the app on ' + nameOf(missing.address)} primaryButtonText="Install update" secondaryButtonText="Cancel"
      onRequestClose={() => setMissing(undefined)} onRequestSubmit={installMissing}>
      <div className="stack">
        <p>GitHub Runner Manager there is too old to be managed from here. This installs the version you use here over it. Its runners and settings are not changed, and running jobs continue.</p>
        <p className="helper">For Ubuntu 24.04 and 26.04. The release is verified on this computer, sent over SSH and installed with APT, as root or with sudo without a password.</p>
      </div>
    </Dialog>}
    {visible && missing && missing.product !== 'installed' && <Dialog size="sm" modalHeading={'Install GitHub Runner Manager on ' + nameOf(missing.address)} primaryButtonText="Install" secondaryButtonText="Cancel"
      onRequestClose={() => setMissing(undefined)} onRequestSubmit={installMissing}>
      <div className="stack">
        <p>The SSH connection works, but the app is not installed there yet. Choose what to install:</p>
        <RadioButtonGroup legendText="Install" name="install-product" valueSelected={missing.product} orientation="vertical"
          onChange={(value) => setMissing({ ...missing, product: value as 'cli' | 'desktop' })}>
          <RadioButton id="install-cli" value="cli" labelText="Command-line tool, for servers" data-modal-primary-focus />
          <RadioButton id="install-desktop" value="desktop" labelText="Desktop app, for computers with a screen" />
        </RadioButtonGroup>
        <p className="helper">For Ubuntu 24.04 and 26.04. The release is verified on this computer, sent over SSH and installed with APT, as root or with sudo without a password. You can manage its runners from here with either one.</p>
      </div>
    </Dialog>}
    {visible && updating && <Dialog size="sm" danger={force} hasScrollingContent={offered.length > 6} modalHeading="Update" primaryButtonText="Update selected" secondaryButtonText="Cancel"
      primaryButtonDisabled={!chosenTasks.length} onRequestClose={() => setUpdating(undefined)} onRequestSubmit={applyUpdates}>
      <div className="stack">
        <CheckboxGroup legendText="Choose what to update">
          {offered.map((task, index) => <Checkbox key={taskKey(task)} id={'update-task-' + index} labelText={task.text} checked={!updating.skipped.includes(taskKey(task))}
            data-modal-primary-focus={index === 0 || undefined}
            onChange={(_, { checked }) => setUpdating({ ...updating, skipped: checked ? updating.skipped.filter((other) => other !== taskKey(task)) : [...updating.skipped, taskKey(task)] })} />)}
        </CheckboxGroup>
        {!offered.length && <p>Everything is up to date.</p>}
        {updating.targets.some((target) => infos.get(target)?.loading) && <InlineLoading description="Checking what runs there now…" />}
        <p className="helper">Updating the app leaves its runners and their jobs running. A runner restarts to update; one that is running a job is left unchanged unless you cancel its job below. Where both are chosen, the app goes first and the runners get the version it brings.</p>
        {offered.some((task) => task.kind === 'runners') && <Checkbox id="update-force" labelText="Cancel any running job on these runners and update anyway"
          helperText={busyRunners ? `Running a job now: ${busyRunners}.` : 'None of them runs a job now.'}
          checked={force} onChange={(_, { checked }) => setUpdating({ ...updating, forced: checked ? busyRunners : undefined })} />}
        {offered.some((task) => !task.address) && <p className="helper">This computer asks for administrator authorization.</p>}
      </div>
    </Dialog>}
    {visible && found && <Dialog size="sm" hasScrollingContent={found.all.length > 8} modalHeading="Import from SSH configuration" primaryButtonText="Add selected" secondaryButtonText="Cancel"
      primaryButtonDisabled={!found.chosen.length} onRequestClose={() => setFound(undefined)} onRequestSubmit={importFound}>
      <CheckboxGroup legendText="Computers in ~/.ssh/config that are not in the list yet">
        {found.all.map((item, index) => <Checkbox key={item} id={'found-computer-' + index} labelText={item} checked={found.chosen.includes(item)}
          data-modal-primary-focus={index === 0 || undefined}
          onChange={(_, { checked }) => setFound({ ...found, chosen: checked ? [...found.chosen, item] : found.chosen.filter((other) => other !== item) })} />)}
      </CheckboxGroup>
    </Dialog>}
    {visible && update && <Dialog size="sm" modalHeading={'Update the app on ' + nameOf(update.address)} primaryButtonText="Install update" secondaryButtonText="Cancel"
      onRequestClose={() => setUpdate(undefined)} onRequestSubmit={installUpdate}>
      <p>Installs GitHub Runner Manager {update.found.version} over {update.found.current}. The release signature is verified on that computer. Its runners and settings are not changed, and running jobs continue.</p>
    </Dialog>}
  </section>;
}

function AppVersion({ info, openUpdates }: { info?: Info; openUpdates?: () => void }) {
  if (info?.problem) {
    const known = info.problem.includes(tooOld) ? 'Too old to be managed' : info.problem.includes(notInstalled) ? 'Not installed' : '';
    return known ? <Tag size="sm" type="red">{known}</Tag> : <><Tag size="sm" type="red">No connection</Tag>
      <LongText className="cell-detail">{info.problem}</LongText></>;
  }
  if (!info?.version) return <span className="cell-detail">Connecting…</span>;
  const { update, updateProblem } = info;
  return <>{info.version}
    {update?.status === 'available' ? <span className="cell-detail cell-detail--warning">Update available: {update.version}</span>
      : update?.status === 'up_to_date' ? <span className="cell-detail">Up to date</span>
      : updateProblem ? <LongText className="cell-detail">Couldn’t check for updates: {updateProblem}</LongText>
      : info.loading && <span className="cell-detail">Checking for updates…</span>}
    {update?.status === 'available' && openUpdates && <button type="button" className="link-button cell-detail" onClick={openUpdates}>Open Application updates</button>}
  </>;
}
