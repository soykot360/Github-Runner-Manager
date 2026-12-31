import { axe, test, expect, localRunners, mockBackend, openView } from './fixtures';

const named = (name: string) => [{ ...localRunners[0], record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name } } }];

async function withLaptop(page: import('@playwright/test').Page, handlers: Parameters<typeof mockBackend>[1] = {}) {
  await page.addInitScript(() => {
    localStorage.setItem('grm.computers', JSON.stringify(['laptop']));
    localStorage.setItem('grm.computer-names', JSON.stringify({ laptop: 'My laptop' }));
  });
  await mockBackend(page, {
    OnComputer: (raw) => {
      const [, method] = raw as [string, string];
      return method === 'Version' ? '1.2.0' : method === 'LocalRunners' ? named('laptop-runner') : null;
    },
    ...handlers,
  });
}

test('other computers can be watched, and a removed one no longer is', async ({ page }) => {
  let watched: Record<string, string> = { gone: 'gone' };
  await withLaptop(page, { WatchedComputers: () => watched, WatchComputers: ([next]) => { watched = next as typeof watched; return null; } });
  await page.goto('/');
  await expect.poll(() => watched).toEqual({}); // the app no longer lists it
  await openView(page, 'Health and backup');
  await page.getByText('Also watch My laptop').click();
  await expect.poll(() => watched).toEqual({ laptop: 'My laptop' });
  await expect(page.getByRole('checkbox', { name: 'Also watch My laptop' })).toBeChecked();
});

test('problems go to a webhook and by e-mail, whose secrets are not shown again', async ({ page }) => {
  const calls: [string, unknown][] = [];
  let channels: { webhook: string; mail: Record<string, unknown> | null } = { webhook: '', mail: null };
  await mockBackend(page, {
    AlertChannels: () => channels,
    SaveWebhook: ([url]) => { calls.push(['webhook', url]); return channels = { ...channels, webhook: url ? 'hooks.slack.com' : '' }; },
    SaveMail: ([mail]) => { calls.push(['mail', mail]); return channels = { ...channels, mail: mail ? { ...(mail as object), password: '' } : null }; },
    TestAlerts: () => { throw new Error('the webhook answered 404 Not Found'); },
  });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await page.getByRole('button', { name: 'Webhook: off' }).click();
  await page.getByLabel('Webhook address').fill('https://hooks.slack.com/services/hidden');
  await page.getByRole('button', { name: 'Save webhook' }).click();
  await expect(page.getByText('Webhook saved.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Webhook: hooks.slack.com' })).toBeVisible();
  await expect(page.getByLabel('Webhook address')).toHaveValue('');

  await page.getByRole('button', { name: 'E-mail: off' }).click();
  const save = page.getByRole('button', { name: 'Save mail settings' });
  await expect(save).toBeDisabled();
  await page.getByLabel('Mail server').fill('smtp.example.com');
  await page.getByLabel('User name (optional)').fill('me');
  await page.getByLabel('Password (optional)').fill('secret');
  await page.getByLabel('From', { exact: true }).fill('a@example.com');
  await page.getByLabel('To', { exact: true }).fill('b@example.com');
  await page.getByLabel('Port', { exact: true }).fill('0');
  await expect(save).toBeDisabled();
  await page.getByLabel('Port', { exact: true }).fill('465');
  await save.click();
  await expect(page.getByRole('button', { name: 'E-mail: b@example.com' })).toBeVisible();
  await expect(page.getByLabel('Password (optional)')).toHaveValue('');
  expect(calls).toEqual([
    ['webhook', 'https://hooks.slack.com/services/hidden'],
    ['mail', { server: 'smtp.example.com', port: 465, user: 'me', password: 'secret', from: 'a@example.com', to: 'b@example.com' }],
  ]);
  await page.getByRole('button', { name: 'Send a test message' }).click();
  await expect(page.getByText('the webhook answered 404 Not Found')).toBeVisible();
  await axe(page, 'alerts');
  await page.getByRole('button', { name: 'Remove webhook' }).click();
  await expect(page.getByRole('button', { name: 'Webhook: off' })).toBeVisible();
});

test('all computers can be chosen at the top, and a runner opens on its own computer', async ({ page }) => {
  await withLaptop(page);
  await page.goto('/');
  const picker = page.getByLabel('Computer', { exact: true });
  const table = page.getByRole('table', { name: 'Runners of all computers' });
  await openView(page, 'Computers');
  await expect(page.getByRole('table', { name: 'Computers' })).toBeVisible();
  await expect(table).toHaveCount(0);
  await openView(page, 'Runners');
  await picker.selectOption('All computers');
  await expect(table.getByRole('button', { name: 'laptop-runner on My laptop' })).toBeVisible();
  await expect(table.getByRole('button', { name: /^linux-build-01 on This computer/ })).toBeVisible();
  await expect(page.getByRole('table', { name: 'Runners on this computer' })).toHaveCount(0);
  await axe(page, 'all runners');
  await page.getByRole('searchbox', { name: 'Search the runners of all computers' }).fill('my laptop');
  await expect(table.getByRole('row')).toHaveCount(2);
  await table.getByRole('button', { name: 'laptop-runner on My laptop' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'laptop-runner' })).toBeVisible();
  await expect(picker).toHaveValue('laptop');
  await page.goBack();
  await expect(picker.locator('option:checked')).toHaveText('All computers');
  await expect(table).toBeVisible();
  // Pages about one computer ask for it.
  await openView(page, 'Tools and access');
  await expect(page.getByText('This page is about one computer.')).toBeVisible();
  await picker.selectOption('This computer');
  await expect(page.getByText('This page is about one computer.')).toHaveCount(0);
  await openView(page, 'Runners');
  await expect(page.getByRole('table', { name: 'Runners on this computer' })).toBeVisible();
});

test('a computer that does not answer is named above the runners of all computers', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["gone"]'));
  await mockBackend(page, { OnComputer: () => { throw new Error('ssh: connect to host gone port 22: No route to host'); } });
  await page.goto('/');
  await page.getByLabel('Computer', { exact: true }).selectOption('All computers');
  await expect(page.getByText('No route to host')).toBeVisible();
  await expect(page.getByRole('table', { name: 'Runners of all computers' }).getByRole('button', { name: /^linux-build-01/ })).toBeVisible();
});

test('the usage of a runner is measured on request', async ({ app: page }) => {
  await page.goto('/#local/linux-build-01');
  const usage = page.getByRole('region', { name: 'Usage' });
  await usage.getByRole('button', { name: 'Measure usage' }).click();
  await expect(usage).toContainText('183 % of one core');
  await expect(usage).toContainText('2.6 GiB in 14 processes');
  await expect(usage).toContainText('7.4 GiB in /opt/github-runner-manager/work/linux-build-01');
  await axe(page, 'usage');
});
