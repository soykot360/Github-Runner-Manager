import { useEffect, useRef, useState } from 'react';
import { Accordion, AccordionItem, Button, InlineLoading, InlineNotification, PasswordInput, Select, SelectItem, Tag, TextInput } from '@carbon/react';
import { Launch } from '@carbon/icons-react';
import { Browser, Clipboard } from '@wailsio/runtime';
import { api } from './backend';
import type { AccessReport } from './backend';

const docs = 'https://docs.github.com/en/rest/actions/';
const creation = {
  fine: '/settings/personal-access-tokens/new',
  classic: '/settings/tokens/new',
};

const status: Record<string, string> = {
  available: 'Available', missing_permission: 'Access denied', missing_or_hidden: 'Missing or hidden',
  unverified: 'Unverified', unsupported: 'Unsupported', organization_approval_required: 'Organization approval required',
  sso_required: 'SAML SSO authorization required', rate_limited: 'Rate limited', invalid_credential: 'Invalid or expired credential',
};

type Permission = {name: string; level: string; classification: string; feature: string; endpoint: string};

export function TokenWizard({ token, onToken, account, onValidated, host = 'github.com' }: {
  token: string; onToken: (value: string) => void; account?: string; onValidated?: (valid: boolean) => void; host?: string;
}) {
  const [method, setMethod] = useState<'fine' | 'classic'>('fine');
  const [scope, setScope] = useState('identity');
  const [guide, setGuide] = useState('repo');
  const [copyStatus, setCopyStatus] = useState('');
  const [owner, setOwner] = useState('');
  const [repo, setRepo] = useState('');
  const [capability, setCapability] = useState('inventory');
  const [result, setResult] = useState<AccessReport>();
  const [error, setError] = useState('');
  const [checking, setChecking] = useState(false);
  const [clears, setClears] = useState(0);
  const attached = useRef(false);
  useEffect(() => { attached.current = true; return () => { attached.current = false; }; }, []);
  const repository = scope === 'repo' || scope === 'org-repo';
  const guideRepository = guide === 'repo' || guide === 'org-repo';
  const effectiveScope = repository ? 'repo' : scope;
  const name = (value: string) => /^[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}$/.test(value);
  const canProbe = (account || token.trim()) && (scope === 'identity' || name(owner) && (!repository || name(repo)));
  const base = guideRepository ? '/repos/{owner}/{repo}' : guide === 'org' ? '/orgs/{org}' : '/enterprises/{enterprise}';
  const inventoryPermission = guideRepository ? 'Administration' : 'Self-hosted runners';
  const classicScope = guideRepository ? 'repo' : guide === 'org' ? 'admin:org' : 'manage_runners:enterprise';

  function reset(update: () => void) {
    onValidated?.(false);
    setResult(undefined);
    setError('');
    update();
  }

  async function probe() {
    setChecking(true);
    onValidated?.(false);
    setResult(undefined);
    setError('');
    try {
      const params = [effectiveScope, owner, repo] as const;
      const report = account ? await api.probeAccount(account, ...params) : await api.probeCredential(token, host, ...params);
      if (!attached.current) return;
      setResult(report);
      onValidated?.(Boolean(report.user.login));
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setChecking(false);
    }
  }

  const permissions: Permission[] = [];
  if (method === 'fine' && guideRepository) permissions.push({
    name: 'Metadata', level: 'Read', classification: 'Required · included by GitHub',
    feature: 'Identify selected repositories. Discovery is limited by your resource owner and repository selection.',
    endpoint: 'GET /repos/{owner}/{repo}',
  });
  if (guide !== 'identity') permissions.push({
    name: method === 'fine' ? guide === 'enterprise' ? 'Classic PAT required' : inventoryPermission : classicScope,
    level: method === 'fine' && guide !== 'enterprise' ? 'Read' : 'Scope',
    classification: method === 'fine' && guide === 'enterprise' ? 'Unsupported with this method' : 'Required for selected inventory',
    feature: 'List and inspect runners. Without this access, GitHub can deny or conceal the resource.' +
      (method === 'classic' ? ' This scope can grant broader access than runner inventory.' : ''),
    endpoint: `GET ${base}/actions/runners`,
  });
  if (capability === 'groups' && !guideRepository && guide !== 'identity') permissions.push({
    name: method === 'classic' ? classicScope : guide === 'org' ? 'Self-hosted runners' : 'Classic PAT required',
    level: method === 'fine' && guide === 'org' ? 'Read' : 'Scope', classification: 'Required for group inventory',
    feature: 'List runner groups on the selected resource. Editing group membership or access is outside the preview.',
    endpoint: `GET ${base}/actions/runner-groups`,
  });
  if (capability === 'lifecycle' && guide !== 'identity') permissions.push({
    name: method === 'classic' ? classicScope : guide === 'enterprise' ? 'Classic PAT required' : inventoryPermission,
    level: method === 'fine' && guide !== 'enterprise' ? 'Write' : 'Scope', classification: 'Unnecessary for this preview',
    feature: 'GitHub uses this for issuing registration/removal tokens and runner changes. The app does not register or remove runners.',
    endpoint: `POST ${base}/actions/runners/registration-token`,
  });
  if ((capability === 'monitor' || capability === 'workflow') && guideRepository) permissions.push({
    name: method === 'fine' ? 'Actions' : capability === 'workflow' ? 'repo' : 'Endpoint-specific classic scope',
    level: capability === 'monitor' ? 'Read' : 'Write', classification: 'Unnecessary for this preview',
    feature: 'Actions permissions control workflow runs and jobs. The classic workflow scope applies to changing workflow files.',
    endpoint: capability === 'monitor' ? 'GET /repos/{owner}/{repo}/actions/runs/{run_id}/jobs' : 'POST /repos/{owner}/{repo}/actions/workflows/{workflow_id}/dispatches',
  });

  return (
    <div className="stack">
      {!account && <>
        <Select id="token-method" labelText="Authentication method" value={method} disabled={checking}
          onChange={(event) => reset(() => setMethod(event.target.value === 'classic' ? 'classic' : 'fine'))}>
          <SelectItem value="fine" text="Fine-grained personal access token (recommended)" />
          <SelectItem value="classic" text="Personal access token (classic)" />
        </Select>
        <Accordion><AccordionItem title="About authentication methods">
          <p>Choose a fine-grained token for selected repositories or an organization. A classic token may be required for enterprise runner endpoints and can cover more resources.</p>
          <p>Short-lived runner registration and removal tokens are separate from account credentials. This token form connects to GitHub.com. Use GitHub CLI for a configured enterprise host.</p>
        </AccordionItem></Accordion>
      </>}
      {(account || scope !== 'identity') && <Select id="token-scope" labelText="Resource to validate" value={scope} disabled={checking}
        onChange={(event) => reset(() => { setScope(event.target.value); setCapability('inventory'); })}>
        <SelectItem value="repo" text="Personal repository" />
        <SelectItem value="org-repo" text="Organization repository" />
        <SelectItem value="org" text="Organization" />
        <SelectItem value="enterprise" text="GitHub Enterprise Cloud on GitHub.com" />
        <SelectItem value="identity" text="GitHub identity only" />
      </Select>}
      {scope !== 'identity' && <TextInput id="token-owner" disabled={checking} labelText={scope === 'enterprise' ? 'Enterprise slug' : scope === 'org' || scope === 'org-repo' ? 'Organization' : 'Resource owner'} value={owner}
        onChange={(event) => reset(() => setOwner(event.target.value))} />}
      {repository && <TextInput id="token-repository" disabled={checking} labelText="Repository name" value={repo}
        onChange={(event) => reset(() => setRepo(event.target.value))} />}
      {!account && <>
        <Accordion><AccordionItem title="Token permission guide"><div className="stack">
          <Select id="permission-resource" labelText="Runner scope" value={guide} onChange={(event) => { setGuide(event.target.value); setCapability('inventory'); setCopyStatus(''); }}>
            <SelectItem value="repo" text="Repository" /><SelectItem value="org" text="Organization" /><SelectItem value="enterprise" text="Enterprise Cloud on GitHub.com" />
          </Select>
          <Select id="token-capability" labelText="Permissions to look up" value={capability} onChange={(event) => setCapability(event.target.value)}>
            <SelectItem value="inventory" text="Read-only runner inventory" />
            {!guideRepository && <SelectItem value="groups" text="Runner group access" />}
            <SelectItem value="lifecycle" text="Runner lifecycle" />
            {guideRepository && <SelectItem value="monitor" text="Workflow and job monitoring" />}
            {guideRepository && <SelectItem value="workflow" text="Workflow management" />}
          </Select>
          <dl className="permission-list">{permissions.map((permission) => <div key={permission.endpoint}>
            <dt>{permission.name} · {permission.level}</dt>
            <dd>{permission.classification}. {permission.feature}</dd>
            <dd><code>{permission.endpoint}</code></dd>
          </div>)}</dl>
          {method === 'classic' && guideRepository &&
            <p>GitHub documents <code>repo</code> for this runner endpoint, including public repositories. Fine-grained Administration read limits exposure.</p>}
          <ol className="instructions">
            <li>In GitHub, open Settings → Developer settings → Personal access tokens.</li>
            <li>Select {method === 'fine' ? 'Fine-grained tokens' : 'Tokens (classic)'} and generate a new token.</li>
            <li>Use an identifiable name and an expiration appropriate for your work.</li>
            {method === 'fine' && <li>Choose the resource owner and select only the required repositories.</li>}
            <li>Grant the permissions recommended above for the features you use.</li>
            <li>Generate the token, enter it below, and validate the connection.</li>
          </ol>
          <p>Organizations can require approval or SAML SSO authorization. Rotate credentials before they expire and revoke unused tokens.</p>
          <p>Leave deletion, GitHub secrets, webhooks, keys, billing, package deletion, Copilot, deployment, issues, pull requests, enterprise administration, and Contents write unselected for ordinary runner inventory.</p>
          <div className="toolbar">
          <Button size="sm" kind="ghost" renderIcon={Launch} onClick={() => void Browser.OpenURL((guide === 'enterprise' ? 'https://docs.github.com/en/enterprise-cloud@latest/rest/actions/' : docs) +
            ({groups: 'self-hosted-runner-groups', monitor: 'workflow-jobs#list-jobs-for-a-workflow-run', workflow: 'workflows#create-a-workflow-dispatch-event'}[capability] ?? 'self-hosted-runners'))}>Official API permissions</Button>
          <Button size="sm" kind="ghost" onClick={() => void Clipboard.SetText(permissions.map((p) =>
            p.name + ' · ' + p.level + ' · ' + p.classification + '\n' + p.endpoint).join('\n')).then(
            () => setCopyStatus('Permission checklist copied.'), () => setCopyStatus('Clipboard unavailable. You can select and copy the checklist.'))}>Copy permission checklist</Button>
          </div>
          {copyStatus && <p role="status">{copyStatus}</p>}
        </div></AccordionItem></Accordion>
        <div><Button size="sm" kind="ghost" renderIcon={Launch} onClick={() => void Browser.OpenURL('https://' + host + creation[method])}>Open GitHub token settings</Button></div>
        <PasswordInput key={clears} value={token} id="token" labelText="Personal access token" showPasswordLabel="Reveal token" hidePasswordLabel="Hide token"
          autoComplete="off" spellCheck={false} disabled={checking} data-modal-primary-focus
          onChange={(event) => reset(() => {
            const value = event.target.value.trim();
            onToken(value);
            if (value.startsWith('github_pat_')) setMethod('fine');
            if (value.startsWith('ghp_')) setMethod('classic');
          })} />
        <div><Button size="sm" kind="ghost" disabled={!token || checking} onClick={() => reset(() => { onToken(''); setClears(clears + 1); })}>Clear token</Button></div>
      </>}
      {account && <p>For permission requirements and SSO troubleshooting, see the <button type="button" className="link-button" onClick={() => void Browser.OpenURL('https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/authentication.md')}>GitHub authentication guide</button>.</p>}
      {!account && <p>Validate the token to discover your account and check basic access. You can check a specific runner scope after connecting.</p>}
      <div className="toolbar">
        <Button size="sm" kind="tertiary" disabled={!canProbe || checking} onClick={() => void probe()}>Validate connection and access</Button>
        {checking && <InlineLoading description="Checking GitHub access…" />}
      </div>
      {error && <InlineNotification kind="error" lowContrast title="GitHub validation failed" subtitle={error} hideCloseButton />}
      {result && <section aria-label="GitHub capability report" aria-live="polite">
        <p>Authenticated as <strong>{result.user.login}</strong>.</p>
        {result.expires_at && <p>Token expires {new Date(result.expires_at).toLocaleString()}.{Date.parse(result.expires_at) - Date.now() < 7 * 86400000 && ' Rotate this token soon.'}</p>}
        <ul className="capability-list">{result.capabilities.map((item) => <li key={item.feature}>
          <strong>{item.feature}</strong> <Tag type={item.status === 'available' ? 'green' : 'gray'}>{status[item.status] ?? item.status}</Tag>
          {item.required && <p>GitHub accepts <code>{item.required}</code></p>}{item.detail && <p>{item.detail}</p>}
        </li>)}</ul>
      </section>}
    </div>
  );
}
