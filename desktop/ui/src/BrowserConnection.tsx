import { useEffect, useRef, useState } from 'react';
import { Button, Checkbox, InlineLoading, InlineNotification } from '@carbon/react';
import { Browser, Clipboard } from '@wailsio/runtime';
import { api } from './backend';
import type { Account, DevicePrompt } from './backend';

export function BrowserConnection({ onConnected }: { onConnected: (account: Account) => Promise<void> }) {
  const [privateRepos, setPrivateRepos] = useState(false);
  const [prompt, setPrompt] = useState<DevicePrompt>();
  const [error, setError] = useState('');
  const [copyStatus, setCopyStatus] = useState('');
  const [pending, setPending] = useState(false);
  const request = useRef<{ cancel(): unknown } | undefined>(undefined);

  useEffect(() => () => {
    const active = request.current;
    request.current = undefined;
    void active?.cancel();
  }, []);

  async function authorize() {
    if (request.current) return;
    setPrompt(undefined);
    setError('');
    setCopyStatus('');
    setPending(true);
    const start = api.browserStart(privateRepos);
    request.current = start;
    try {
      const code = await start;
      if (request.current !== start) return;
      setPrompt(code);
      const finish = api.browserFinish(code.id);
      request.current = finish;
      const account = await finish;
      if (request.current !== finish) return;
      await onConnected(account);
    } catch (failure) {
      if (request.current) setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      request.current = undefined;
      setPending(false);
    }
  }

  return <section className="stack" aria-label="GitHub browser authorization">
    <p>Sign in on GitHub in your system browser. The default access lets the app read organization membership.</p>
    <Checkbox id="browser-private-repos" labelText="Request private repository access"
      checked={privateRepos} disabled={pending} onChange={(_, value) => setPrivateRepos(value.checked)} />
    <p>Private repository access uses GitHub’s broad <code>repo</code> scope. For more precise access, connect with a fine-grained personal access token.</p>
    {!pending && <div><Button size="sm" onClick={() => void authorize()}>{error ? 'Start again' : 'Get authorization code'}</Button></div>}
    {pending && <InlineLoading description={prompt ? 'Waiting for authorization on GitHub…' : 'Requesting an authorization code…'} />}
    {prompt && pending && <div className="stack">
      <p>Enter <strong><code>{prompt.user_code}</code></strong> on GitHub before {new Date(prompt.expires_at).toLocaleTimeString()}.</p>
      <div className="toolbar">
        <Button size="sm" onClick={() => void Browser.OpenURL('https://github.com/login/device')}>Open GitHub</Button>
        <Button size="sm" kind="ghost" onClick={() => void Clipboard.SetText(prompt.user_code).then(
          () => setCopyStatus('Device code copied.'), () => setCopyStatus('Select the device code to copy it.'))}>Copy code</Button>
      </div>
      {copyStatus && <p role="status">{copyStatus}</p>}
    </div>}
    {error && <InlineNotification kind="error" lowContrast title="Browser connection failed" subtitle={error} hideCloseButton />}
  </section>;
}
