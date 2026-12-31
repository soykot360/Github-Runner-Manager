import { axe, test, expect, mockBackend, openView } from './fixtures';

const openRunner = async (page: import('@playwright/test').Page) => {
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
};

test('a runner is cleaned on a schedule', async ({ page }) => {
  const calls: unknown[] = [];
  await mockBackend(page, { ScheduleClean: (args) => { calls.push(args); return { clean_days: args[1] }; } });
  await openRunner(page);
  const part = page.getByRole('region', { name: 'Scheduled cleaning' });
  const save = part.getByRole('button', { name: 'Save schedule' });
  await expect(save).toBeDisabled();
  await part.getByRole('spinbutton').fill('999');
  await expect(part.getByText('Choose from 0 to 365 days.')).toBeVisible();
  await part.getByRole('spinbutton').fill('7');
  await save.click();
  await expect.poll(() => calls).toEqual([['linux-build-01', 7]]);
  await expect(save).toBeDisabled();
});

test('copies follow the waiting jobs until stopped', async ({ page }) => {
  const calls: [string, unknown[]][] = [];
  let state: Record<string, unknown> = {};
  await mockBackend(page, {
    Serving: () => state,
    ServeRunner: (args) => { calls.push(['serve', args]); return state = { 'linux-build-01': { scale: args[3], state: '2 runners, 1 busy, 3 jobs waiting', error: '', running: true } }; },
    StopServing: (args) => { calls.push(['stop', args]); return null; },
  });
  await openRunner(page);
  const part = page.getByRole('region', { name: 'Follow the waiting jobs' });
  await part.getByLabel('Runners that always stay').fill('5');
  await expect(part.getByRole('button', { name: 'Start' })).toBeDisabled(); // more than the most
  await part.getByLabel('Runners that always stay').fill('2');
  await part.getByRole('button', { name: 'Start' }).click();
  await expect(part.getByRole('status').filter({ hasText: '2 to 4 runners. 2 runners, 1 busy, 3 jobs waiting' })).toBeVisible();
  await part.getByRole('button', { name: 'Stop' }).click();
  await expect.poll(() => calls.map(([kind]) => kind)).toEqual(['serve', 'stop']);
  expect(calls[0][1][0]).toBe('linux-build-01');
  expect(calls[0][1].slice(2)).toEqual([0, { min: 2, max: 4, idle_minutes: 10 }]);
});

test('runner state is backed up on a schedule', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { ScheduleBackup: (args) => { calls.push(args); return args[0]; } });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await page.getByRole('tab', { name: 'Backup' }).click();
  const part = page.getByRole('region', { name: 'Scheduled backup' });
  const start = part.getByRole('button', { name: 'Start scheduled backups' });
  await part.getByLabel('Folder').fill('/mnt/backups');
  await expect(start).toBeDisabled(); // it needs a passphrase
  await part.getByRole('textbox', { name: 'Passphrase' }).fill('a long enough passphrase');
  await start.click();
  await expect(part.getByText('Every day to /mnt/backups, keeping 14.')).toBeVisible();
  await expect(part.getByRole('textbox', { name: 'Passphrase' })).toHaveValue('');
  await axe(page, 'scheduled backup');
  await part.getByRole('button', { name: 'End schedule' }).click();
  await expect(start).toBeVisible();
  expect(calls.map(([schedule]) => (schedule as { days: number }).days)).toEqual([1, 0]);
});

test('a runner is limited to listed websites', async ({ page }) => {
  const saved: unknown[][] = [];
  await mockBackend(page, { ReconfigureRunner: (args) => { saved.push(args); return {}; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  const settings = page.getByRole('region', { name: 'Settings', exact: true });
  const outbound = settings.getByLabel('Outbound network');
  await settings.getByLabel('Docker for jobs').selectOption('none');
  await outbound.selectOption('sites');
  const list = settings.getByLabel('Websites besides GitHub, one on each line');
  await list.pressSequentially('Registry.npmjs.org\n*.example.com\n');
  await expect(list).toHaveValue('Registry.npmjs.org\n*.example.com\n');
  await axe(page, 'websites');
  await settings.getByRole('button', { name: 'Save changes' }).click();
  await expect.poll(() => saved.length).toBe(1);
  expect(saved[0]![0]).toMatchObject({ outbound: 'sites:registry.npmjs.org,*.example.com', docker: false });
});
