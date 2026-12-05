import AxeBuilder from '@axe-core/playwright';
import { test, expect, mockBackend, viewports, withinViewport } from './fixtures';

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
  await page.getByRole('button', { name: 'Connect account' }).click();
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
  const result = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21aa', 'wcag22aa']).analyze();
  expect(result.violations.map((v) => v.id)).toEqual([]);
  await connect.click();
  await expect(dialog).toBeHidden();
  expect(calls.find((c) => c.name === 'AppInstallations')?.args).toEqual(['github.com', 123456]);
  expect(calls.find((c) => c.name === 'AddApp')?.args).toEqual(['github.com', 123456, 77]);
  expect(JSON.stringify(calls)).not.toContain('PRIVATE KEY');
});

test('an App account shows its method and offers Replace key instead of Replace token', async ({ page }) => {
  await mockBackend(page, { Accounts: () => [{ id: 'a1', login: 'runner-app on octo-org', github_id: 77, method: 'app' }] });
  await page.goto('/');
  const row = page.getByRole('row', { name: /runner-app on octo-org/ });
  await expect(row.getByText('github.com · GitHub App')).toBeVisible();
  await row.getByRole('button', { name: 'Actions' }).click();
  await expect(page.getByRole('menuitem', { name: 'Replace key' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Replace token' })).toHaveCount(0);
});

test('a token for GitHub Enterprise Server is checked and saved for that host', async ({ page }) => {
  const probes: unknown[][] = [];
  const added: unknown[][] = [];
  await mockBackend(page, {
    ProbeCredential: (args) => { probes.push(args); return { user: { login: 'carol', id: 9 }, capabilities: [{ feature: 'GitHub identity', status: 'available' }] }; },
    AddAccount: (args) => { added.push(args); return { id: 'g1', login: 'carol', github_id: 9, host: 'ghe.example.com' }; },
  });
  await page.goto('/');
  await page.getByRole('button', { name: 'Connect account' }).click();
  await page.getByRole('button', { name: 'Use a personal access token' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('GitHub host').fill('ghe.example.com');
  await dialog.getByLabel('Personal access token', { exact: true }).fill('ghp_enterprise');
  await dialog.getByRole('button', { name: 'Validate connection and access' }).click();
  await expect.poll(() => probes.length).toBe(1);
  expect(probes[0].slice(0, 2)).toEqual(['ghp_enterprise', 'ghe.example.com']);
  await dialog.getByRole('button', { name: 'Connect account' }).click();
  await expect.poll(() => added).toEqual([['ghp_enterprise', 'ghe.example.com']]);
});

test('the database key is rotated only after confirmation', async ({ page }) => {
  let rotations = 0;
  await mockBackend(page, { RotateDatabaseKey: () => { rotations++; return null; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'Rotate database key' }).click();
  const dialog = page.getByRole('dialog', { name: 'Rotate database key' });
  await expect(dialog).toContainText('GitHub tokens are not changed');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  expect(rotations).toBe(0);
  await page.getByRole('button', { name: 'Rotate database key' }).click();
  await page.getByRole('dialog', { name: 'Rotate database key' }).getByRole('button', { name: 'Rotate key' }).click();
  await expect(page.getByRole('status')).toContainText('new encryption key');
  expect(rotations).toBe(1);
});
