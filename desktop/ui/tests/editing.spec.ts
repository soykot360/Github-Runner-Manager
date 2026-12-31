import { axe, expect, idleRunner as idle, mockBackend, openView, test } from './fixtures';
import type { Page } from '@playwright/test';

const openSettings = async (page: Page) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  return page.getByRole('region', { name: 'Settings', exact: true });
};

test('everything chosen at setup can be changed later, after a review', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { LocalRunners: () => [idle], ReconfigureRunner: (args) => { calls.push(args); return { left: ['the old one stays listed'] }; } });
  const settings = await openSettings(page);
  const docker = settings.getByLabel('Docker for jobs');
  await expect(docker.locator('option[value=rootful]')).toBeDisabled();
  await settings.getByText('Standard: no SSH denial').click();
  await docker.selectOption('rootful');
  await expect(settings.getByText('Administrator-equivalent access')).toBeVisible();
  // Restricted can't have it.
  await settings.getByText('Restricted service user').click();
  await expect(docker).toHaveValue('none');
  await settings.getByText('Standard: no SSH denial').click();
  await docker.selectOption('rootful');
  await settings.getByLabel('Repository or organization URL').fill('https://github.com/octo/other');
  await settings.getByText('Ephemeral: take one job').click();
  await settings.getByText('Turn off the runner’s automatic updates').click();
  await settings.getByLabel('Work folder (optional)').fill('/data/work');
  await settings.getByText('A new dedicated user (recommended)').first().click();
  await settings.getByLabel('New user name').first().fill('ghr-new');
  await axe(page, 'all settings');
  await settings.getByRole('button', { name: 'Review changes' }).click();
  const dialog = page.getByRole('dialog', { name: 'Change linux-build-01' });
  await expect(dialog.getByText('Docker of this computer (rootful)')).toBeVisible();
  await axe(page, 'review of changes');
  await dialog.getByRole('button', { name: 'Back' }).click();
  await expect(settings.getByLabel('Work folder (optional)')).toHaveValue('/data/work');
  expect(calls).toEqual([]);
  await settings.getByRole('button', { name: 'Review changes' }).click();
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect(page.getByText('linux-build-01 was reconfigured. the old one stays listed')).toBeVisible();
  expect(calls).toHaveLength(1);
  expect(calls[0]![0]).toMatchObject({
    name: 'linux-build-01', target: { scope: 'repo', name: 'octo/other' }, ephemeral: true, disable_update: true, user: 'ghr-new', create_user: true,
    workspace: '/data/work', profile: 'standard', docker: true, docker_rootful: true,
  });
  expect(calls[0]!.slice(2)).toEqual([false, '']);
});

test('without an account a new registration takes a token', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { Accounts: () => [], LocalRunners: () => [idle], ReconfigureRunner: (args) => { calls.push(args); return { steps: [] }; } });
  const settings = await openSettings(page);
  await expect(settings.getByRole('radio', { name: /Just in time/ })).toBeDisabled();
  await settings.getByText('Ephemeral: take one job').click();
  await settings.getByRole('button', { name: 'Review changes' }).click();
  const dialog = page.getByRole('dialog', { name: 'Change linux-build-01' });
  await expect(dialog.getByRole('button', { name: 'Apply' })).toBeDisabled();
  await dialog.getByLabel('Registration token').fill('AAAAABBBBBCCCCCDDDDDEEEEEFFFF');
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect.poll(() => calls.length).toBe(1);
  expect(calls[0]!.slice(1)).toEqual(['', false, 'AAAAABBBBBCCCCCDDDDDEEEEEFFFF']);
});

test('a runner with a job can’t wait when it registers again', async ({ page }) => {
  await mockBackend(page, {});
  const settings = await openSettings(page);
  await settings.getByText('Ephemeral: take one job').click();
  await expect(settings.getByText('which can’t wait for a job')).toBeVisible();
  await expect(settings.getByRole('button', { name: 'Review changes' })).toBeDisabled();
  await settings.getByText('Cancel a running job and save now').click();
  await expect(settings.getByRole('button', { name: 'Review changes' })).toBeEnabled();
});

test('the actions of a user edit its access and move its runners', async ({ page }) => {
  const calls: unknown[][] = [];
  let refused = true;
  await mockBackend(page, { EditUser: (args) => {
    calls.push(args);
    if (refused) { refused = false; throw new Error('shared-runner is running a job; wait for it to finish, or force it'); }
    return { steps: [] };
  } });
  await page.goto('/');
  const row = page.getByRole('table', { name: 'Users on this computer' }).getByRole('row', { name: /^builder/ });
  await row.getByRole('button', { name: 'Actions' }).click();
  await axe(page, 'user actions');
  await page.getByRole('menuitem', { name: 'Edit access…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Edit access of builder' });
  await dialog.getByText('Standard: no SSH denial').click();
  await dialog.getByLabel('Docker for jobs').selectOption('rootful');
  await axe(page, 'edit access');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await expect(dialog.getByText('Restricted becomes Standard')).toBeVisible();
  await dialog.getByRole('button', { name: 'Back' }).click();
  await expect(dialog.getByLabel('Docker for jobs')).toHaveValue('rootful');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await dialog.getByText('Cancel running jobs of these runners and continue').click();
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect(page.getByText('Access changed: builder')).toBeVisible();
  expect(calls.map((call) => call[1])).toEqual([false, true]);
  expect(calls[0]![0]).toMatchObject({ user: 'builder', profile: 'standard', docker: true, docker_rootful: true });

  await row.getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Move shared-runner to another user…' }).click();
  await expect(page.getByRole('dialog', { name: 'Change the user of shared-runner' })).toBeVisible();
});

test('the address of a computer can change', async ({ page }) => {
  let watched: unknown = { laptop: 'laptop' };
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop","sun"]'));
  await mockBackend(page, { WatchedComputers: () => watched, WatchComputers: ([list]) => { watched = list; return null; } });
  await page.goto('/');
  await page.getByLabel('Computer', { exact: true }).selectOption('laptop');
  await openView(page, 'Computers');
  await page.getByRole('group', { name: 'Actions for laptop' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Edit…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Edit laptop' });
  await dialog.getByLabel('SSH address').fill('sun');
  await expect(dialog.getByText('This computer is already in the list.')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Save' })).toBeDisabled();
  await dialog.getByLabel('SSH address').fill('root@10.0.0.7');
  await axe(page, 'edit a computer');
  await dialog.getByRole('button', { name: 'Save' }).click();
  await expect.poll(() => page.evaluate(() => localStorage.getItem('grm.computers'))).toBe('["root@10.0.0.7","sun"]');
  await expect(page.getByLabel('Computer', { exact: true })).toHaveValue('root@10.0.0.7');
  expect(watched).toEqual({ 'root@10.0.0.7': 'root@10.0.0.7' });
});
