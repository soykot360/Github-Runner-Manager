import { useCallback, useEffect, useRef, useState } from 'react';
import { Accordion, AccordionItem, Button, InlineLoading, InlineNotification, Select, SelectItem } from '@carbon/react';
import { Application, Browser } from '@wailsio/runtime';
import { api } from './backend';
import type { UpdatePreferences, UpdateResult } from './backend';

const install = 'https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/installation.md';

export function Updates({ current, request, onAvailable }: { current: string; request: number; onAvailable: (value: boolean) => void }) {
  const [prefs, setPrefs] = useState<UpdatePreferences>();
  const [result, setResult] = useState<UpdateResult>();
  const [failure, setFailure] = useState('');
  const [operation, setOperation] = useState('');
  const [failedAction, setFailedAction] = useState<'check' | 'install' | 'download' | 'verify'>();
  const running = useRef(false);
  const reportError = (value: unknown) => setFailure(value instanceof Error ? value.message : String(value));
  const loadPreferences = useCallback(async () => {
    setFailure('');
    setOperation('Loading preferences…');
    try {
      setPrefs(await api.updatePreferences());
    } catch (error) {
      reportError(error);
    } finally {
      setOperation('');
    }
  }, []);

  useEffect(() => { void loadPreferences(); }, [loadPreferences]);

  const run = useCallback(async (action: 'check' | 'install' | 'download' | 'verify', reviewed?: UpdateResult) => {
    if (running.current) return;
    running.current = true;
    setFailure('');
    setFailedAction(undefined);
    setOperation(action === 'install' ? 'Downloading, verifying and installing. The app restarts when it finishes…' :
      action === 'download' ? 'Downloading and verifying package…' :
      action === 'verify' ? 'Verifying selected package…' : 'Checking and authenticating releases…');
    try {
      const reply = action === 'check' ? await api.checkUpdate() :
        action === 'install' ? await api.installUpdate(reviewed?.version ?? '', reviewed?.source_commit ?? '', reviewed?.artifact?.sha256 ?? '') : await api.updatePackage(action === 'download');
      if (reply.status) {
        setResult(reply);
        if (action !== 'verify') onAvailable(reply.status === 'available' && !reply.artifact_verified);
        if (reply.status === 'installed') await Application.Quit();
      }
    } catch (error) {
      setFailedAction(action);
      if (action === 'check' || action === 'install') {
        setResult(undefined);
        onAvailable(false);
      }
      reportError(error);
    } finally {
      setOperation('');
      running.current = false;
    }
  }, [onAvailable]);

  useEffect(() => {
    if (request > 0) void run('check');
  }, [request, run]);

  useEffect(() => {
    if (!prefs?.hours || !current) return;
    void run('check');
    const timer = window.setInterval(() => void run('check'), prefs.hours * 60 * 60 * 1000);
    return () => window.clearInterval(timer);
  }, [prefs?.hours, prefs?.channel, current, run]);

  async function save(next: UpdatePreferences) {
    if (running.current) return;
    running.current = true;
    setFailure('');
    setFailedAction(undefined);
    setOperation('Saving preferences…');
    try {
      await api.saveUpdatePreferences(next.channel, next.hours);
      setResult(undefined);
      onAvailable(false);
      setPrefs(next);
    } catch (error) {
      reportError(error);
    } finally {
      setOperation('');
      running.current = false;
    }
  }

  const installable = result?.artifact && result.status === 'available' && !result.artifact_verified;
  return <section className="stack" aria-label="Application update settings">
    <p className="description">Installed application version {current || 'unknown'}. Update checks query public GitHub Releases and Sigstore without using your GitHub account.</p>
    {prefs && <div className="form-row">
      <div className="field"><Select id="update-channel" labelText="Release channel" value={prefs.channel} disabled={!!operation}
        onChange={(event) => void save({ ...prefs, channel: event.target.value })}>
        <SelectItem value="stable" text="Stable only" /><SelectItem value="beta" text="Beta and other prereleases" />
      </Select></div>
      <div className="field"><Select id="update-interval" labelText="Automatic checks while Desktop is open" value={String(prefs.hours)} disabled={!!operation}
        onChange={(event) => void save({ ...prefs, hours: Number(event.target.value) })}>
        <SelectItem value="0" text="Manual only" /><SelectItem value="6" text="Every 6 hours" /><SelectItem value="24" text="Every day" />
      </Select></div>
    </div>}
    <div className="toolbar">
      {installable && <Button size="md" disabled={!!operation} onClick={() => void run('install', result)}>Install update</Button>}
      <Button size="md" kind={installable ? 'secondary' : 'primary'} disabled={!current || !!operation} onClick={() => prefs ? void run('check') : void loadPreferences()}>{prefs ? 'Check now' : 'Retry loading preferences'}</Button>
      {prefs && <Button size="md" kind="ghost" disabled={!!operation} onClick={() => void run('verify')}>Verify downloaded package</Button>}
      {failedAction && failedAction !== 'install' && <Button size="md" kind="tertiary" disabled={!!operation} onClick={() => void run(failedAction)}>Retry {failedAction}</Button>}
      {result?.artifact && <>
        {result.status === 'available' && !result.artifact_verified && !failedAction &&
          <Button size="md" kind="ghost" disabled={!!operation} onClick={() => void run('download')}>Download only</Button>}
        <Button size="md" kind="ghost" onClick={() => void Browser.OpenURL(result.release_url ?? install)}>View release notes</Button>
      </>}
      {operation && <InlineLoading description={operation} />}
    </div>
    {failure && <InlineNotification kind="error" lowContrast title="Update operation failed" subtitle={failure} hideCloseButton />}
    {result && <section className="stack" aria-label="Update result" aria-live="polite">
      <p>Last successful check {new Date(result.checked).toLocaleString()}</p>
      {result.status === 'up_to_date' && <p>No newer version is available on this channel.{prefs?.channel === 'stable' && current.includes('-') && ' You have a prerelease: choose Beta and other prereleases to get the next one.'}</p>}
      {result.status === 'unsupported_platform' && <p>Package selection is unavailable for this operating system or architecture.</p>}
      {result.status === 'no_compatible_package' && <p>The selected channel has newer releases without a compatible package.</p>}
      {result.artifact && <>
        <h2>{result.status === 'installed' ? 'Update installed' : result.artifact_verified ? 'Verified package' : 'Update available'} · {result.version}</h2>
        <p>{result.artifact.platform} · {(result.artifact.size / 1024 / 1024).toFixed(1)} MiB{result.published && Date.parse(result.published) > 0 && ' · Published ' + new Date(result.published).toLocaleDateString()}</p>
        <p>Release signatures and build provenance verified. {result.native_signing && ' ' + result.native_signing + '.'}</p>
        {result.path && <p>Verified file <code>{result.path}</code>.</p>}
        <div><Button size="sm" kind="ghost" onClick={() => void Browser.OpenURL(install)}>Installation instructions</Button></div>
        {result.notes && <Accordion><AccordionItem title="Release notes"><p className="release-notes">{result.notes}</p></AccordionItem></Accordion>}
      </>}
    </section>}
  </section>;
}
