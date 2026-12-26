import { axe, test, expect, fixtures, layoutProblems, legacyAccount, mockBackend, openView, viewports, withinViewport } from './fixtures';

const app = { id: 123456, slug: 'runner-app', name: 'Runner App' };
const installations = [
  { id: 77, account: { login: 'octo-org', id: 9 }, target_type: 'Organization', repository_selection: 'all' },
  { id: 78, account: { login: 'octocat', id: 1 }, target_type: 'User', repository_selection: 'selected' },
];

test('a GitHub App connects through a chosen installation without the key reaching the window', async ({ page }) => {
  const calls: { name: string; args: unknown[] }[] = [];
  const record = (name: string, result: unknown) => (args: unknown[]) => { calls.push({ name, args }); return result; };
  await mockBackend(page, {
    ChooseAppKey: record('ChooseAppKey', { name: 'runner-app.private-key.pem' }),
    AppInstallations: record('AppInstallations', { app, installations }),
    AddApp: record('AddApp', { id: 'a1', login: 'runner-app on octo-org', github_id: 77, method: 'app' }),
    ForgetAppKey: record('ForgetAppKey', null),
  });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Connect GitHub account' }).click();
  await page.getByRole('button', { name: 'Use a GitHub App' }).click();
  const dialog = page.getByRole('dialog', { name: 'Connect a GitHub App' });
  const connect = dialog.getByRole('button', { name: 'Connect GitHub App' });
  await expect(connect).toBeDisabled();
  await dialog.getByLabel('App ID').fill('12x');
  await expect(dialog.getByText('Enter the numeric App ID')).toBeVisible();
  await dialog.getByLabel('App ID').fill('123456');
  await dialog.getByRole('button', { name: 'Choose private key…' }).click();
  await expect(dialog.getByText('Key: runner-app.private-key.pem')).toBeVisible();
  await dialog.getByRole('button', { name: 'Find installations' }).click();
  await dialog.getByLabel('Where Runner App acts').selectOption('77');
  await withinViewport(page, '.cds--modal.is-visible .cds--modal-container');
  await axe(page, 'Connect a GitHub App');
  await connect.click();
  await expect(dialog).toBeHidden();
  expect(calls.find((c) => c.name === 'AppInstallations')?.args).toEqual([123456]);
  expect(calls.find((c) => c.name === 'AddApp')?.args).toEqual([123456, 77]);
  expect(JSON.stringify(calls)).not.toContain('PRIVATE KEY');
});

test('an App account shows its method and offers Replace key instead of Replace token', async ({ page }) => {
  await mockBackend(page, { Accounts: () => [{ id: 'a1', login: 'runner-app on octo-org', github_id: 77, method: 'app' }] });
  await page.goto('/');
  await openView(page, 'Accounts');
  const row = page.getByRole('row', { name: /runner-app on octo-org/ });
  await expect(row.getByRole('cell', { name: 'GitHub App' })).toBeVisible();
  await row.getByRole('button', { name: 'Actions' }).click();
  await expect(page.getByRole('menuitem', { name: 'Replace key' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Replace token' })).toHaveCount(0);
});

test('a personal access token is checked and saved for github.com, with no host to choose', async ({ page }) => {
  const carol = { id: 'g1', login: 'carol', github_id: 9, host: 'github.com', method: 'pat' };
  const probes: unknown[][] = [];
  const added: unknown[][] = [];
  await mockBackend(page, {
    ProbeCredential: (args) => { probes.push(args); return { user: { login: 'carol', id: 9 }, capabilities: [{ feature: 'GitHub identity', status: 'available' }] }; },
    AddAccount: (args) => { added.push(args); return carol; },
    Accounts: (args) => [...(fixtures.Accounts(args) as object[]), ...(added.length ? [carol] : [])],
  });
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Connect GitHub account' }).click();
  await page.getByRole('button', { name: 'Use a personal access token' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByLabel('GitHub host')).toHaveCount(0);
  await expect(dialog.getByRole('option', { name: /Enterprise/ })).toHaveCount(0);
  await dialog.getByLabel('Personal access token', { exact: true }).fill('github_pat_example');
  await dialog.getByRole('button', { name: 'Validate connection and access' }).click();
  await expect.poll(() => probes.length).toBe(1);
  expect(probes[0]).toEqual(['github_pat_example', 'identity', '', '']);
  await dialog.getByRole('button', { name: 'Connect account' }).click();
  await expect.poll(() => added).toEqual([['github_pat_example']]);
  await expect(page.getByLabel('GitHub account')).toHaveValue('g1');
});

test('an Enterprise profile from an older version is kept, flagged and never used', async ({ page }) => {
  await mockBackend(page, { Accounts: (args) => [...(fixtures.Accounts(args) as object[]), legacyAccount] });
  await page.goto('/');
  await expect(page.getByLabel('GitHub account').locator('option')).toHaveText(['octo-operator', 'Platform automation (production estate) (platform-automation-service-account)']);
  await openView(page, 'Accounts');
  const row = page.getByRole('row', { name: /carol/ });
  await expect(row.getByText('Unsupported host')).toBeVisible();
  await expect(row.getByText(/ghe\.example\.com: GitHub Enterprise hosts aren’t supported/)).toBeVisible();
  await expect(row.getByRole('button', { name: 'Use' })).toHaveCount(0);
  await row.getByRole('button', { name: 'Actions' }).click();
  await expect(page.getByRole('menuitem')).toHaveText(['Migration guide', 'Remove']);
  await axe(page, 'legacy account');
});

test('a failed verification offers the matching way to sign in again', async ({ page }) => {
  await mockBackend(page, { VerifyAccount: () => { throw new Error('Bad credentials: the token expired or was revoked'); } });
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('group', { name: 'Actions for platform-automation-service-account' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Verify identity' }).click();
  await expect(page.getByText('the token expired or was revoked')).toBeVisible();
  await page.getByRole('button', { name: 'Replace token' }).click();
  await expect(page.getByRole('dialog', { name: 'Replace token' })).toBeVisible();
});

test('all sign-ins are checked at once, and a failed one is renewed from its row', async ({ page }) => {
  await mockBackend(page, { VerifyAccount: ([id]) => { if (!String(id).endsWith('1')) throw new Error('GitHub API HTTP 401: credential is invalid, expired or revoked'); return { login: 'octo-operator', id: 1 }; } });
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Check sign-ins' }).click();
  await expect(page.getByRole('row', { name: /octo-operator/ })).toContainText('Sign-in works');
  const failed = page.getByRole('row', { name: /platform-automation-service-account/ });
  await expect(failed).toContainText('Sign-in failedIt has expired or was revoked.');
  await axe(page, 'checked accounts');
  await page.setViewportSize(viewports.minimum);
  expect(await layoutProblems(page, 'light')).toEqual([]);
  await failed.getByRole('button', { name: 'Sign in again…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Replace token' });
  await expect(dialog).toBeVisible();
  // The result was about the old credential.
  await dialog.getByLabel('Personal access token', { exact: true }).fill('github_pat_new');
  await dialog.getByRole('button', { name: 'Replace token' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(failed).not.toContainText('Sign-in failed');
});

test('Connect account checks and saves a token in one step, and keeps the dialog open when GitHub rejects it', async ({ page }) => {
  const carol = { id: 'g1', login: 'carol', github_id: 9, host: 'github.com', method: 'pat' };
  const added: unknown[][] = [];
  await mockBackend(page, {
    AddAccount: (args) => { added.push(args); if (args[0] === 'github_pat_bad') throw new Error('Bad credentials'); return carol; },
    Accounts: (args) => [...(fixtures.Accounts(args) as object[]), ...(added.some((call) => call[0] !== 'github_pat_bad') ? [carol] : [])],
  });
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Connect GitHub account' }).click();
  await page.getByRole('button', { name: 'Use a personal access token' }).click();
  const dialog = page.getByRole('dialog');
  const token = dialog.getByLabel('Personal access token', { exact: true });
  await token.fill('github_pat_bad');
  await dialog.getByRole('button', { name: 'Connect account' }).click();
  await expect(dialog.getByText('Bad credentials')).toBeVisible();
  await expect(token).toHaveValue('github_pat_bad');
  await token.fill('github_pat_good');
  await expect(dialog.getByText('Bad credentials')).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Connect account' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByLabel('GitHub account')).toHaveValue('g1');
});
