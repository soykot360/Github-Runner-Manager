import AxeBuilder from '@axe-core/playwright';
import type { Page } from '@playwright/test';
import { test, expect, layoutProblems, mockBackend, openView, viewports, withinViewport } from './fixtures';

const axeTags = ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'];

async function axe(page: Page, label: string) {
  const result = await new AxeBuilder({ page }).withTags(axeTags).analyze();
  expect(result.violations.map((violation) => `${violation.id}: ${violation.nodes.map((node) => node.target.join(' ')).join(', ')}`), label).toEqual([]);
}

test('local runners show service, startup and GitHub state separately', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Runners');
  const table = page.getByRole('table', { name: 'Runners on this computer' });
  const busy = table.getByRole('row', { name: /linux-build-01/ });
  await expect(busy.getByRole('cell', { name: 'Running a job' })).toBeVisible();
  await expect(busy.getByRole('cell', { name: 'Starts automatically' })).toBeVisible();
  await expect(busy.getByRole('cell', { name: 'Busy' })).toBeVisible();
  const unfinished = table.getByRole('row', { name: /shared-runner/ });
  await expect(unfinished.getByRole('cell', { name: 'Not installed' })).toBeVisible();
  await expect(unfinished.getByRole('cell', { name: 'Doesn’t start' })).toBeVisible();
  await expect(unfinished.getByText('Setup did not finish')).toBeVisible();
});

test('stopping a busy runner asks before cancelling its job', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { ControlRunner: (args) => { calls.push(args); return null; } });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Stop' }).click();
  const dialog = page.getByRole('dialog', { name: /A job is running/ });
  await expect(dialog).toBeVisible();
  expect(calls).toEqual([]);
  await dialog.getByRole('button', { name: 'Stop and cancel the job' }).click();
  await expect.poll(() => calls).toEqual([['linux-build-01', 'stop', true]]);
});

for (const scheme of ['light', 'dark'] as const) {
  test(`the token path of Add runner fits the minimum window in the ${scheme} theme`, async ({ page }) => {
    const added: unknown[][] = [];
    await mockBackend(page, { LocalRunners: () => [], AddRunner: (args) => { added.push(args); return { steps: [] }; } });
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize(viewports.minimum);
    await page.goto('/');
    await openView(page, 'Runners');
    await expect(page.getByText('No runners on this computer yet')).toBeVisible();
    await page.getByRole('button', { name: 'Add runner' }).first().click();
    const dialog = page.getByRole('dialog');
    await dialog.getByText('Paste a registration token from GitHub').click();
    await dialog.getByLabel('Repository, organization or enterprise URL').fill('https://github.com/octo/app');
    await axe(page, 'target step');
    await dialog.getByRole('button', { name: 'Next' }).click();
    await expect(dialog.getByLabel('Runner name')).toBeVisible();
    await dialog.getByRole('button', { name: 'Next' }).click();
    await expect(dialog.getByText('A new dedicated user (recommended)')).toBeVisible();
    await dialog.getByRole('button', { name: 'Add folder' }).click();
    await expect(dialog.getByLabel('Folder 1')).toBeVisible();
    await axe(page, 'access step');
    await dialog.getByRole('button', { name: 'Next' }).click();
    await expect(dialog.getByText('Create ghr-build-host: not an administrator')).toBeVisible();
    const apply = dialog.getByRole('button', { name: 'Set up runner' });
    await expect(apply).toBeDisabled();
    await dialog.getByLabel('Registration token', { exact: true }).fill('AAAAABBBBBCCCCCDDDDDEEEEEFFFF');
    await withinViewport(page, '.cds--modal.is-visible .cds--modal-container');
    expect(await layoutProblems(page, scheme)).toEqual([]);
    await axe(page, 'review step');
    await apply.click();
    await expect(dialog.getByText('The runner is set up and connected to GitHub.')).toBeVisible();
    const [request, account, token] = added[0] as [{ name: string; user: string; create_user: boolean; folders: unknown[] }, string, string];
    expect([request.name, request.user, request.create_user, request.folders, account, token])
      .toEqual(['build-host', 'ghr-build-host', true, [], '', 'AAAAABBBBBCCCCCDDDDDEEEEEFFFF']);
    await expect(dialog.getByLabel('Registration token', { exact: true })).toHaveCount(0);
  });
}

test('the account path preselects the default account and finds targets', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('button', { name: 'Add runner' }).first().click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByLabel('Account', { exact: true })).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
  await dialog.getByRole('combobox', { name: 'Choose a repository or organization' }).fill('Github-Runner');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(dialog.getByLabel('Repository, organization or enterprise URL')).toHaveValue('https://github.com/soykot360/Github-Runner-Manager');
  await expect(dialog.getByText('Saved account', { exact: false }).first()).toBeVisible();
});

test('removal keeps users and folders setup did not create, and explains each choice', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove…' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('heading', { name: 'Remove shared-runner' })).toBeVisible();
  await expect(dialog.getByRole('checkbox', { name: /Delete the user builder/ })).toBeDisabled();
  await expect(dialog.getByText('It existed before setup, so it’s kept.').first()).toBeVisible();
  await expect(dialog.getByRole('checkbox', { name: 'Also remove it from GitHub' })).toBeDisabled();
  await axe(page, 'remove dialog');
});

test('without an account, onboarding offers the token path', async ({ page }) => {
  await mockBackend(page, { Accounts: () => [], LocalRunners: () => [] });
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner with a token' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('radio', { name: /Paste a registration token/ })).toBeChecked();
  await expect(dialog.getByRole('radio', { name: 'Use a saved account' })).toBeDisabled();
});
