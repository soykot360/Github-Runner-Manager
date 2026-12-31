import type { Page } from '@playwright/test';
import { droppedRunner, expect, fixtures, idleRunner, legacyAccount, legacyRunner, localRunners, mockBackend, openView, test, viewports } from './fixtures';

// Review screenshots of every screen and state, written to GALLERY_DIR. They are evidence for design
// review, not baselines: nothing is compared. Run with GALLERY_DIR=/some/dir npx playwright test gallery.
const dir = process.env.GALLERY_DIR;
test.skip(!dir, 'set GALLERY_DIR to write review screenshots');

type Screen = { overrides?: Parameters<typeof mockBackend>[1]; open: (page: Page) => Promise<void> };

const appUpdate = { current: '0.9.0', version: '0.9.1', artifact: { name: 'app.deb', size: 1, platform: 'Linux', sha256: 'def' } };

const buildRunner = (name: string, version: string) => ({ ...localRunners[0], service: { ...localRunners[0].service, busy: false },
  record: { ...localRunners[0].record, runner_version: version, request: { ...localRunners[0].record.request, name, target: { host: 'github.com', scope: 'repo', name: 'octo/app' } } } });
const defaults = { ...(fixtures.RunnerDefaults([]) as object), runner_version: '2.339.1' };
const builds = [buildRunner('web-build', '2.338.2'), buildRunner('api-build', '2.339.1'), buildRunner('nightly', '2.338.2')];
const outdated: Screen['overrides'] = { RunnerDefaults: () => defaults, LocalRunners: () => builds, CheckUpdate: () => ({ ...appUpdate, status: 'up_to_date' }),
  OnComputer: ([, method]) => ({ Version: '0.9.0', CheckUpdate: { ...appUpdate, status: 'available' }, RunnerDefaults: defaults, LocalRunners: builds } as Record<string, unknown>)[String(method)] ?? null };
const bulkMenu = async (page: Page, item: string) => {
  await page.getByRole('checkbox', { name: 'Select all runners in the list' }).click({ force: true });
  await page.getByRole('group', { name: 'Change selected runners' }).getByRole('button', { name: 'More' }).click();
  await page.getByRole('menuitem', { name: item }).click();
};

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
    await page.getByRole('heading', { name: 'Security controls' }).scrollIntoViewIfNeeded();
  } },
  'runner-stop': { open: async (page) => { await runnerMenu(page); await page.getByRole('menuitem', { name: 'Stop…' }).click(); } },
  'runner-disable': { open: async (page) => { await page.getByRole('button', { name: 'linux-build-01', exact: true }).click(); await page.getByRole('tab', { name: 'Settings' }).click(); await page.getByRole('button', { name: 'Don’t start at boot…' }).click(); } },
  'remove-runner': { open: async (page) => { await runnerMenu(page); await page.getByRole('menuitem', { name: 'Remove…' }).click(); } },
  'remove-runner-failed': { overrides: { RemoveRunner: () => { throw new Error('remove: folder access: setfacl failed'); } }, open: async (page) => {
    await menu(page, 'Actions for shared-runner');
    await page.getByRole('menuitem', { name: 'Remove…' }).click();
    await page.getByRole('button', { name: 'Remove runner' }).click();
    await expect(page.getByRole('button', { name: 'Force removal' })).toBeVisible();
  } },
  'runner-rename': { open: async (page) => {
    await menu(page, 'Actions for shared-runner');
    await page.getByRole('menuitem', { name: 'Rename…' }).click();
    await page.getByLabel('New name').fill('web-build');
    await page.getByRole('button', { name: 'Review' }).click();
    await expect(page.getByRole('button', { name: 'Rename runner' })).toBeEnabled();
  } },
  'runner-jobs': { overrides: { PlanRunnerScale: () => ({ add: [2, 3].map((n) => ({ ...localRunners[0].record.request, name: 'linux-build-01-' + n })), remove: [], rename: 'linux-build-01-1',
    review: [{ title: 'Add', detail: 'linux-build-01-2, linux-build-01-3, with the settings of linux-build-01 and a work folder each' }, { title: 'Rename', detail: 'linux-build-01 becomes linux-build-01-1, registered again under that name' }] }) }, open: async (page) => {
    await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
    await page.getByRole('tab', { name: 'Settings' }).click();
    await page.getByRole('spinbutton', { name: 'Jobs at the same time' }).fill('3');
    await page.getByRole('button', { name: 'Review change' }).click();
    await expect(page.getByRole('button', { name: 'Add 2 runners' })).toBeVisible();
  } },
  'runner-wait': { open: async (page) => {
    await menu(page, 'Actions for linux-build-01');
    await page.getByRole('menuitem', { name: 'Restart…' }).click();
    await expect(page.getByRole('button', { name: 'Restart service' })).toBeEnabled();
  } },
  'runner-clean': { overrides: { LocalRunners: () => [idleRunner] }, open: async (page) => {
    await menu(page, 'Actions for linux-build-01');
    await page.getByRole('menuitem', { name: 'Clean work folder…' }).click();
    await expect(page.getByRole('button', { name: 'Delete job files' })).toBeEnabled();
  } },
  'runner-register': { overrides: { LocalRunners: () => [droppedRunner] }, open: async (page) => {
    await page.getByRole('button', { name: 'Register again…' }).click();
    await expect(page.getByRole('button', { name: 'Register again', exact: true })).toBeEnabled();
  } },
  'runner-user': { open: async (page) => {
    await menu(page, 'Actions for linux-build-01');
    await page.getByRole('menuitem', { name: 'Change user…' }).click();
    await page.getByRole('dialog').getByText('builder', { exact: true }).click();
  } },
  'user-access': { open: async (page) => {
    await page.getByRole('table', { name: 'Users on this computer' }).getByRole('row', { name: /^builder/ }).getByRole('button', { name: 'Actions' }).click();
    await page.getByRole('menuitem', { name: 'Edit access…' }).click();
    await page.getByRole('dialog').getByText('Standard: no SSH denial').click();
    await page.getByLabel('Docker for jobs').selectOption('rootful');
  } },
  'runners-all': { overrides: outdated, open: async (page) => {
    await page.evaluate(() => { localStorage.setItem('grm.computers', '["laptop","sun"]'); });
    await page.reload();
    await page.getByLabel('Computer', { exact: true }).selectOption('All computers');
    await expect(page.getByRole('button', { name: 'nightly on sun' })).toBeVisible();
  } },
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
    await dialog.getByRole('button', { name: 'Folders, Docker, network and limits…' }).click();
  } },
  'accounts': { open: accounts },
  'accounts-checked': { overrides: { VerifyAccount: ([id]) => { if (!String(id).endsWith('1')) throw new Error('GitHub API HTTP 401: credential is invalid, expired or revoked'); return { login: 'octo-operator', id: 1 }; } }, open: async (page) => {
    await accounts(page);
    await page.getByRole('button', { name: 'Check sign-ins' }).click();
    await expect(page.getByText('Sign-in failed')).toBeVisible();
  } },
  'accounts-empty': { overrides: { Accounts: () => [] }, open: accounts },
  'accounts-legacy': { overrides: { Accounts: (args) => [...(fixtures.Accounts(args) as object[]), legacyAccount] }, open: accounts },
  'accounts-storage-error': { overrides: { Accounts: () => { throw new Error('OS vault could not read credential; check that the user vault is available and unlocked'); } }, open: accounts },
  'accounts-connect': { open: connect },
  'accounts-token': { open: async (page) => { await connect(page); await page.getByRole('button', { name: /Use a personal access token/ }).click(); } },
  'accounts-app': { open: async (page) => { await connect(page); await page.getByRole('button', { name: /Use a GitHub App/ }).click(); } },
  'accounts-menu': { open: async (page) => { await accounts(page); await menu(page, 'Actions for octo-operator'); } },
  'github-runners': { open: async (page) => { await openView(page, 'Runners on GitHub'); } },
  'operations': { overrides: { HostHealth: () => ({ memory: { total_bytes: 16 * 2 ** 30, available_bytes: 9 * 2 ** 30 }, load_1m: 0.42, cpus: 8, alerts: [],
    disks: [{ path: '/opt/github-runner-manager', free_bytes: 210 * 2 ** 30, total_bytes: 480 * 2 ** 30 }] }) }, open: async (page) => { await openView(page, 'Health and backup'); } },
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
  'computers-update': { overrides: outdated, open: async (page) => {
    await page.evaluate(() => { localStorage.setItem('grm.computers', '["laptop","sun"]'); });
    await page.reload();
    await openView(page, 'Computers');
    await page.getByRole('button', { name: 'Update all…' }).click();
  } },
  'runners-selected': { overrides: outdated, open: async (page) => { await page.getByRole('checkbox', { name: 'Select all runners in the list' }).click({ force: true }); } },
  'runners-update-all': { overrides: outdated, open: async (page) => { await page.getByRole('button', { name: /^Update all/ }).click(); } },
  'runners-bulk-labels': { overrides: outdated, open: async (page) => { await bulkMenu(page, 'Edit labels…'); } },
  'runners-bulk-remove': { overrides: outdated, open: async (page) => { await bulkMenu(page, 'Remove…'); } },
  'runner-logs': { overrides: { RunnerLogs: () => 'Listening for Jobs' }, open: async (page) => { await runnerMenu(page); await page.getByRole('menuitem', { name: 'Logs…' }).click(); } },
  'runner-settings': { open: async (page) => { await page.getByRole('button', { name: 'linux-build-01', exact: true }).click(); await page.getByRole('tab', { name: 'Settings' }).click(); } },
  'github-runners-selected': { open: async (page) => {
    await openView(page, 'Runners on GitHub');
    await page.getByRole('combobox', { name: 'Repository' }).fill('lifecycle');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await page.getByRole('button', { name: 'List runners' }).click();
    for (const name of ['runner-1', 'runner-3']) await page.getByRole('checkbox', { name: 'Select ' + name, exact: true }).check({ force: true });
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
