import { useEffect, useState } from 'react';
import { Button, InlineLoading, Select, SelectItem, TextInput } from '@carbon/react';
import { api } from './backend';
import type { Account, AppChoice } from './backend';
import { ErrorNotice, message } from './ui';

// Connects a GitHub App installation. The private key is read by the backend
// from the file the person picks; only its file name reaches this window.
export function AppConnection({ onConnected, rotate }: { onConnected: (account?: Account) => Promise<void>; rotate?: Account }) {
  const [host, setHost] = useState(rotate?.host || 'github.com');
  const [appID, setAppID] = useState('');
  const [keyName, setKeyName] = useState('');
  const [choice, setChoice] = useState<AppChoice>();
  const [installation, setInstallation] = useState('');
  const [busy, setBusy] = useState('');
  const [error, setError] = useState('');
  useEffect(() => () => { void api.forgetAppKey(); }, []);
  const id = Number(appID);
  const validID = Number.isInteger(id) && id > 0;

  async function step(label: string, action: () => Promise<void>) {
    setBusy(label);
    setError('');
    try {
      await action();
    } catch (failure) {
      setError(message(failure));
    } finally {
      setBusy('');
    }
  }

  const chooseKey = () => step('Reading the key…', async () => {
    const key = await api.chooseAppKey();
    if (key.name) { setKeyName(key.name); setChoice(undefined); setInstallation(''); }
  });
  const find = () => step('Asking GitHub where the App is installed…', async () => {
    const found = await api.appInstallations(host, id);
    setChoice(found);
    setInstallation(found.installations.length === 1 ? String(found.installations[0].id) : '');
  });
  const connect = () => step(rotate ? 'Checking the new key…' : 'Saving the App…', async () => {
    if (rotate) {
      await api.rotateAppKey(rotate.id);
      await onConnected();
    } else {
      await onConnected(await api.addApp(host, id, Number(installation)));
    }
  });

  return <section className="stack" aria-label="GitHub App connection">
    <p>{rotate ? 'Choose the new private key. GitHub must accept it before the old one is replaced.'
      : 'The app acts as the GitHub App installation you choose and requests short-lived tokens itself. The private key is kept in the operating system vault.'}</p>
    {!rotate && <>
      <TextInput id="app-host" labelText="GitHub host" value={host} disabled={Boolean(busy)}
        helperText="github.com, a GitHub Enterprise Server hostname, or SUBDOMAIN.ghe.com" onChange={(event) => { setHost(event.target.value.trim()); setChoice(undefined); }} />
      <TextInput id="app-id" labelText="App ID" inputMode="numeric" value={appID} disabled={Boolean(busy)}
        helperText="On the App's settings page, under About" invalid={appID !== '' && !validID} invalidText="Enter the numeric App ID"
        onChange={(event) => { setAppID(event.target.value.trim()); setChoice(undefined); }} />
    </>}
    <div className="toolbar">
      <Button size="sm" kind="tertiary" disabled={Boolean(busy)} onClick={() => void chooseKey()}>{keyName ? 'Choose another key' : 'Choose private key…'}</Button>
      {keyName && <span className="cell-detail" aria-live="polite">Key: {keyName}</span>}
    </div>
    {!rotate && keyName && validID && !choice && <div><Button size="sm" disabled={Boolean(busy)} onClick={() => void find()}>Find installations</Button></div>}
    {choice && (choice.installations.length ? <Select id="app-installation" labelText={'Where ' + choice.app.name + ' acts'} value={installation}
      disabled={Boolean(busy)} onChange={(event) => setInstallation(event.target.value)}>
      <SelectItem value="" text="Choose an installation" />
      {choice.installations.map((item) => <SelectItem key={item.id} value={String(item.id)}
        text={item.account.login + (item.target_type === 'Organization' ? ' (organization)' : ' (user)') + (item.repository_selection === 'selected' ? ', selected repositories' : ', all repositories')} />)}
    </Select> : <p>{choice.app.name} isn’t installed anywhere yet. Install it from the App’s settings page on GitHub, then find installations again.</p>)}
    {busy && <InlineLoading description={busy} />}
    <ErrorNotice error={error} title="GitHub App connection failed" />
    <div><Button size="md" disabled={Boolean(busy) || !keyName || (!rotate && !installation)} onClick={() => void connect()}>
      {rotate ? 'Replace key' : 'Connect GitHub App'}</Button></div>
  </section>;
}
