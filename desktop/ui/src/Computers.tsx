import { useState } from 'react';
import {
  Button, InlineLoading, Table, TableBody, TableCell, TableContainer, TableHead, TableHeader, TableRow, Tag, TextInput,
} from '@carbon/react';
import { Add } from '@carbon/icons-react';
import { api } from './backend';
import type { UpdateResult } from './backend';
import { Dialog, ErrorNotice, message } from './ui';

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

const focusHeading = () => document.querySelector<HTMLElement>('main h1')?.focus();

// Stays mounted while hidden, so an update of another computer keeps its result.
export function Computers({ visible, computers, current, changing, change, choose }: {
  visible: boolean; computers: string[]; current: string; changing: boolean; change: (update: (computers: string[]) => string[]) => void; choose: (address: string) => void;
}) {
  const [address, setAddress] = useState('');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [update, setUpdate] = useState<{ address: string; found: UpdateResult }>();
  async function run(label: string, action: () => Promise<void>) {
    if (busy) return;
    setBusy(label);
    setError('');
    setNotice('');
    try {
      await action();
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy('');
    }
  }
  const check = (target: string, add: boolean) => run(`Connecting to ${target}…`, async () => {
    const version = await api.checkComputer(target);
    if (add) { change((list) => list.includes(target) ? list : [...list, target]); setAddress(''); }
    setNotice(`${add ? 'Added' : 'Connected to'} ${target}. It runs GitHub Runner Manager ${version}.`);
  });
  const findUpdate = (target: string) => run(`Checking for an app update on ${target}…`, async () => {
    const found = await api.checkComputerUpdate(target);
    if (found.status === 'available' && found.artifact) setUpdate({ address: target, found });
    else setNotice(found.status === 'up_to_date' ? `${target} has the newest version, ${found.current}.` : `No update for ${target}: there is no package for its system.`);
  });
  function installUpdate() {
    if (!update) return;
    const { address: target, found } = update;
    setUpdate(undefined);
    void run(`Updating ${target}. This can take a few minutes…`, async () => {
      await api.installComputerUpdate(target, found.version ?? '', found.source_commit ?? '', found.artifact?.sha256 ?? '');
      setNotice(`${target} now runs GitHub Runner Manager ${found.version}.`);
    });
  }
  const wanted = address.trim();
  const known = computers.includes(wanted);
  return <section className="stack" aria-label="Computers">
    <form className="stack" onSubmit={(event) => { event.preventDefault(); if (wanted && !known) void check(wanted, true); }}>
      <TextInput id="computer-address" labelText="SSH address" placeholder="laptop or user@host" value={address}
        helperText="A name from your SSH configuration, user@host, or ssh://user@host:2222." invalid={known} invalidText="This computer is already in the list."
        autoCapitalize="none" autoCorrect="off" spellCheck={false} onChange={(event) => setAddress(event.target.value)} />
      <div><Button size="md" type="submit" renderIcon={Add} disabled={!wanted || known}>Add computer</Button></div>
    </form>
    {busy && <InlineLoading description={busy} />}
    <ErrorNotice error={error} title="That didn’t work" />
    {notice && <p role="status" className="feedback">{notice}</p>}
    <TableContainer title="Computers" description="Choose one here or in the bar at the top. Runners and Operations then act on it.">
      <Table size="md" aria-label="Computers">
        <TableHead><TableRow><TableHeader>Computer</TableHeader><TableHeader>Actions</TableHeader></TableRow></TableHead>
        <TableBody>{['', ...computers].map((item) => {
          const name = item || 'This computer';
          return <TableRow key={item}>
            <TableCell>{name} {item === current && <Tag size="sm" type="blue">Current</Tag>}</TableCell>
            <TableCell className="actions-cell"><div className="toolbar" role="group" aria-label={'Actions for ' + name}>
              <Button size="sm" kind="ghost" disabled={item === current || changing} onClick={() => { choose(item); focusHeading(); }}>Use</Button>
              {item && <Button size="sm" kind="ghost" onClick={() => void check(item, false)}>Check connection</Button>}
              {item && <Button size="sm" kind="ghost" onClick={() => void findUpdate(item)}>Update app…</Button>}
              {item && <Button size="sm" kind="danger--ghost" disabled={item === current && changing} onClick={() => { if (item === current) choose(''); change((list) => list.filter((other) => other !== item)); focusHeading(); setError(''); setNotice(`Removed ${item} from the list. Nothing changed on it.`); }}>Remove from list</Button>}
            </div></TableCell>
          </TableRow>;
        })}</TableBody>
      </Table>
    </TableContainer>
    <h2 className="section-heading">What the other computer needs</h2>
    <ul className="plain-list">
      <li>Linux or macOS with GitHub Runner Manager installed: the <code>ghrunner</code> command or the desktop app, in the same version as here. After that, update it with Update app.</li>
      <li>SSH sign-in with a key, so <code>ssh</code> with this address works in a terminal without asking anything.</li>
      <li>Root, or an account that can run <code>sudo</code> without a password, to change runners. Without it you can only look.</li>
    </ul>
    <p className="helper">Your GitHub accounts stay on this computer. Adding or removing a runner sends the other computer one token for that step, valid for an hour. Only add computers you trust.</p>
    {visible && update && <Dialog size="sm" modalHeading={'Update the app on ' + update.address} primaryButtonText="Install update" secondaryButtonText="Cancel"
      onRequestClose={() => setUpdate(undefined)} onRequestSubmit={installUpdate}>
      <p>Installs GitHub Runner Manager {update.found.version} over {update.found.current}. The release signature is verified on that computer. Its runners and settings are not changed, and running jobs continue.</p>
    </Dialog>}
  </section>;
}
