import type { Page } from '@playwright/test';
import { test, expect, fixtures, legacyAccount, legacyRunner, localRunners, mockBackend, openView, viewports } from './fixtures';

// Review screenshots of every screen and state, written to GALLERY_DIR. They are evidence for design
// review, not baselines: nothing is compared. Run with GALLERY_DIR=/some/dir npx playwright test gallery.
const dir = process.env.GALLERY_DIR;
test.skip(!dir, 'set GALLERY_DIR to write review screenshots');

type Screen = { overrides?: Parameters<typeof mockBackend>[1]; open: (page: Page) => Promise<void> };

const appUpdate = { current: '0.9.0', version: '0.9.1', artifact: { name: 'app.deb', size: 1, platform: 'Linux', sha256: 'def' } };

const menu = async (page: Page, group: string) => {
  await page.getByRole('group', { name: group }).getByRole('button', { name: 'Actions' }).click();
  await expect(page.getByRole('menu')).toBeVisible();
};

const accounts = async (page: Page) => { await openView(page, 'Accounts'); };
const connect = async (page: Page) => { await accounts(page); await page.getByRole('button', { name: 'Connect GitHub account' }).first().click(); };
const runnerMenu = async (page: Page) => { await expect(page.getByText('linux-build-01').first()).toBeVisible(); await menu(page, 'Actions for linux-build-01'); };

const screens: Record<string, Screen> = {
  'runners': { open: async (page) => { await expect(page.getByText('linux-build-01').first()).toBeVisible(); } },
  'runners-empty': { overrides: { LocalRunners: () => [] }, open: async () => {} },
  'runners-onboarding': { overrides: { LocalRunners: () => [], Accounts: () => [] }, open: async () => {} },
  'runners-error': { overrides: { LocalRunners: () => { throw new Error('the runner journal folder is not readable'); } }, open: async () => {} },
  'runners-slow': { overrides: { LocalRunners: () => new Promise(() => {}) }, open: async () => {} },
  'runners-legacy': { overrides: { LocalRunners: () => [...localRunners, legacyRunner], Accounts: (args) => [...(fixtures.Accounts(args) as object[]), legacyAccount] },
    open: async (page) => { await expect(page.getByText('ghes-runner').first()).toBeVisible(); } },
  'runners-menu': { open: runnerMenu },
  'runner-details': { open: async (page) => { await page.getByRole('button', { name: 'linux-build-01', exact: true }).click(); } },
  'runner-details-access': { open: async (page) => {
    await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
    await page.getByRole('heading', { name: 'Access and security' }).scrollIntoViewIfNeeded();
  } },
  'runner-stop': { open: async (page) => { await runnerMenu(page); await page.getByRole('menuitem', { name: 'Stop…' }).click(); } },
  'runner-disable': { open: async (page) => { await page.getByRole('button', { name: 'linux-build-01', exact: true }).click(); await page.getByRole('tab', { name: 'Settings' }).click(); await page.getByRole('button', { name: 'Don’t start at boot…' }).click(); } },
  'remove-runner': { open: async (page) => { await runnerMenu(page); await page.getByRole('menuitem', { name: 'Remove…' }).click(); } },
  'add-runner-target': { open: async (page) => { await page.getByRole('button', { name: 'Add runner' }).first().click(); } },
  'add-runner-user': { open: async (page) => {
    await page.getByRole('button', { name: 'Add runner' }).first().click();
    const dialog = page.getByRole('dialog');
    await dialog.getByText('Paste a registration token from GitHub').click();
    await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
    await dialog.getByRole('button', { name: 'Next' }).click();
    await dialog.getByRole('button', { name: 'User and work folder…' }).click();
  } },
  'add-runner-access': { open: async (page) => {
    await page.getByRole('button', { name: 'Add runner' }).first().click();
    const dialog = page.getByRole('dialog');
    await dialog.getByText('Paste a registration token from GitHub').click();
    await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
    await dialog.getByRole('button', { name: 'Next' }).click();
    await dialog.getByRole('button', { name: 'Folders, Docker and network…' }).click();
  } },
  'accounts': { open: accounts },
  'accounts-empty': { overrides: { Accounts: () => [] }, open: accounts },
  'accounts-legacy': { overrides: { Accounts: (args) => [...(fixtures.Accounts(args) as object[]), legacyAccount] }, open: accounts },
  'accounts-storage-error': { overrides: { Accounts: () => { throw new Error('OS vault could not read credential; check that the user vault is available and unlocked'); } }, open: accounts },
  'accounts-connect': { open: connect },
  'accounts-token': { open: async (page) => { await connect(page); await page.getByRole('button', { name: /Use a personal access token/ }).click(); } },
  'accounts-app': { open: async (page) => { await connect(page); await page.getByRole('button', { name: /Use a GitHub App/ }).click(); } },
  'accounts-menu': { open: async (page) => { await accounts(page); await menu(page, 'Actions for octo-operator'); } },
  'github-runners': { open: async (page) => { await openView(page, 'Runners on GitHub'); } },
  'operations': { open: async (page) => { await openView(page, 'Health and backup'); } },
  'computers': { overrides: { CheckUpdate: () => ({ ...appUpdate, status: 'up_to_date' }), OnComputer: ([address, method, args]) => method === 'Version' ? '0.9.0'
    : method === 'CheckUpdate' ? { ...appUpdate, status: address === 'laptop' ? 'available' : 'up_to_date' }
    : method === 'LocalRunners' ? [localRunners[0]] : fixtures[String(method)]?.(args as unknown[]) ?? null }, open: async (page) => {
    await page.evaluate(() => {
      localStorage.setItem('grm.computers', '["laptop","build@build-server"]');
      localStorage.setItem('grm.computer-names', '{"build@build-server":"Build server"}');
    });
    await page.reload();
    await openView(page, 'Computers');
  } },
  'updates': { open: async (page) => { await openView(page, 'Application updates'); } },
};

for (const scheme of ['light', 'dark'] as const) {
  for (const size of ['minimum', 'default'] as const) {
    for (const [name, screen] of Object.entries(screens)) {
      test(`${name} ${scheme} ${size}`, async ({ page }, info) => {
        test.skip(info.project.name !== 'chromium' && size === 'minimum', 'one engine at the minimum size');
        await mockBackend(page, screen.overrides);
        await page.emulateMedia({ colorScheme: scheme });
        await page.setViewportSize(viewports[size]);
        await page.goto('/');
        await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
        await screen.open(page);
        await page.waitForTimeout(300);
        await page.evaluate(async () => { await document.fonts.ready; });
        await page.screenshot({ path: `${dir}/${info.project.name}/${name}-${scheme}-${size}.png` });
      });
    }
  }
}
