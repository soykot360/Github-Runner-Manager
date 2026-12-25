import { axe, test, expect, fixtures, layoutProblems, legacyAccount, legacyRunner, localRunners, longRepository, mockBackend, openView, viewports, withinViewport } from './fixtures';

const views = ['Runners', 'Health and backup', 'Runners on GitHub', 'Accounts', 'Computers', 'Application updates'];

async function chooseAccount(page: import('@playwright/test').Page) {
  await page.getByLabel('GitHub account').selectOption({ label: 'octo-operator' });
}

for (const scheme of ['light', 'dark'] as const) {
  for (const [size, viewport] of Object.entries(viewports)) {
    test(`every screen fills the ${size} window in the ${scheme} theme`, async ({ app: page }) => {
      await page.emulateMedia({ colorScheme: scheme });
      await page.setViewportSize(viewport);
      await page.goto('/');
      for (const view of views) {
        await openView(page, view);
        await chooseAccount(page);
        expect(await layoutProblems(page, scheme), view).toEqual([]);
        await withinViewport(page, 'main');
        await withinViewport(page, 'nav');
      }
    });
  }

  test(`axe finds no WCAG A/AA violations in the ${scheme} theme`, async ({ app: page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize(viewports.default);
    await page.goto('/');
    for (const view of views) {
      await openView(page, view);
      await chooseAccount(page);
      await axe(page, view);
    }
  });
}

test('the theme choice overrides the system, persists and themes overlays', async ({ app: page }) => {
  await page.emulateMedia({ colorScheme: 'light' });
  await page.goto('/');
  await page.getByRole('button', { name: 'Theme' }).click();
  await page.getByRole('menuitemradio', { name: 'Dark' }).click();
  await expect.poll(() => layoutProblems(page, 'dark')).toEqual([]);
  await page.reload();
  await expect.poll(() => layoutProblems(page, 'dark')).toEqual([]);
  await openView(page, 'Accounts');
  await page.getByRole('group', { name: 'Actions for octo-operator' }).getByRole('button', { name: 'Actions' }).click();
  const menu = page.getByRole('menu', { name: 'Actions' });
  await expect(menu).toBeVisible();
  expect(await menu.evaluate((element) => getComputedStyle(element).backgroundColor)).not.toBe('rgb(255, 255, 255)');
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Theme' }).click();
  await page.getByRole('menuitemradio', { name: 'Match system' }).click();
  await expect.poll(() => layoutProblems(page, 'light')).toEqual([]);
  await page.emulateMedia({ colorScheme: 'dark' });
  await expect.poll(() => layoutProblems(page, 'dark')).toEqual([]);
});

test.describe('repository picker', () => {
  for (const [size, viewport] of Object.entries(viewports)) {
    test(`stays inside the ${size} window, filters and renders a bounded list`, async ({ app: page }) => {
      await page.setViewportSize(viewport);
      await page.goto('/');
      await openView(page, 'Runners on GitHub');
      await chooseAccount(page);
      const picker = page.getByRole('combobox', { name: 'Repository' });
      await expect(page.getByText('Showing 100 of 1,500 matches')).toBeVisible();
      await picker.click();
      await expect(page.getByRole('listbox')).toBeVisible();
      await expect(page.getByRole('listbox').getByRole('option')).toHaveCount(100);
      await withinViewport(page, '.cds--list-box__menu');
      expect(await layoutProblems(page, 'light')).toEqual([]);

      // Owner, repository and full owner/repository all match, ignoring case.
      for (const query of ['ENTERPRISE-platform', 'Lifecycle-Management', longRepository.toUpperCase()]) {
        await picker.fill(query);
        await expect(page.getByRole('listbox').getByRole('option')).toHaveCount(1);
      }
      await picker.fill('no-such-repository');
      await expect(page.getByRole('listbox').getByRole('option')).toHaveCount(0);
      await picker.fill('org-7/');
      await expect(page.getByText('38 of 1,500 repositories')).toBeVisible();

      await picker.fill('lifecycle');
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('Enter');
      await expect(picker).toHaveValue(longRepository);
      await expect(picker).toBeFocused();
      await page.getByRole('button', { name: 'List runners' }).focus();
      await page.keyboard.press('Enter');
      await expect(page.getByRole('table').filter({ hasText: 'macos-arm64-build-runner' })).toBeVisible();
      await expect(page.getByRole('button', { name: 'List runners' })).toBeFocused();
      expect(await layoutProblems(page, 'light')).toEqual([]);
    });
  }

  test('opens upward when there is no room below and closes with Escape', async ({ app: page }) => {
    await page.setViewportSize(viewports.minimum);
    await page.goto('/');
    await openView(page, 'Runners on GitHub');
    await chooseAccount(page);
    // Push the form towards the bottom edge of the window, as on a scrolled page.
    await page.locator('main').evaluate((main) => main.prepend(Object.assign(document.createElement('div'), { style: 'block-size: 240px; flex-shrink: 0' })));
    const picker = page.getByRole('combobox', { name: 'Repository' });
    await picker.click();
    const menu = page.locator('.cds--list-box__menu');
    await expect(menu).toBeVisible();
    const field = await picker.boundingBox();
    const box = await menu.boundingBox();
    expect(box!.y + box!.height).toBeLessThanOrEqual(field!.y + 1);
    await withinViewport(page, '.cds--list-box__menu');
    await page.keyboard.press('Escape');
    await expect(page.getByRole('listbox')).toBeHidden();
    await expect(picker).toBeFocused();
  });

  test('explains failed discovery and allows manual entry', async ({ page }) => {
    await mockBackend(page, { Inventory: ([, kind]) => { if (kind === 'repositories') throw new Error('Resource not accessible'); return []; } });
    await page.goto('/');
    await openView(page, 'Runners on GitHub');
    await chooseAccount(page);
    await expect(page.getByText('Your resources couldn’t be listed')).toBeVisible();
    await page.getByRole('button', { name: 'Enter target manually' }).click();
    await page.getByLabel('Owner/repository').fill('https://example.com/owner/repository');
    await page.getByRole('button', { name: 'List runners' }).click();
    await expect(page.getByText('Enter an HTTPS repository URL on github.com')).toBeVisible();
    await page.getByLabel('Owner/repository').fill('owner/repository');
    await page.getByRole('button', { name: 'List runners' }).click();
    await expect(page.getByText('No runners found')).toBeVisible();
  });
});

test('large tables paginate, filter and keep long names inside the window', async ({ page }) => {
  const long = 'macos-arm64-build-runner-with-an-unusually-long-descriptive-hostname-01';
  await mockBackend(page, { Inventory: ([, kind]) => kind === 'runners'
    ? Array.from({ length: 60 }, (_, id) => ({ id, name: id === 40 ? long : 'runner-' + id, os: 'Linux', status: 'online', busy: false, labels: [{ name: 'self-hosted' }] }))
    : [{ id: 1, full_name: longRepository, private: true }] });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await openView(page, 'Runners on GitHub');
  await chooseAccount(page);
  await page.getByRole('combobox', { name: 'Repository' }).fill('lifecycle');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'List runners' }).click();
  const table = page.getByRole('table');
  await expect(table.getByRole('row')).toHaveCount(26);
  await page.getByRole('searchbox', { name: 'Filter runners' }).fill('hostname');
  await expect(table.getByRole('row')).toHaveCount(2);
  await expect(table.getByRole('button', { name: long })).toBeVisible();
  expect(await layoutProblems(page, 'light')).toEqual([]);
  const name = await table.getByRole('button', { name: long }).boundingBox();
  expect(name!.x + name!.width).toBeLessThanOrEqual(viewports.minimum.width);
});

test('runner details open in a dialog that fits the window and returns focus', async ({ app: page }) => {
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await openView(page, 'Runners on GitHub');
  await chooseAccount(page);
  await page.getByRole('combobox', { name: 'Repository' }).fill('lifecycle');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'List runners' }).click();
  const runner = page.getByRole('button', { name: /macos-arm64-build-runner/ });
  await runner.click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByText('2.330.0')).toBeVisible();
  await withinViewport(page, '.cds--modal.is-visible .cds--modal-container');
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(runner).toBeFocused();
});

test('account dialogs fit the smallest window, trap focus and restore it', async ({ app: page }) => {
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await openView(page, 'Accounts');
  const connect = page.getByRole('button', { name: 'Connect GitHub account' });
  await connect.click();
  await page.getByRole('button', { name: 'Use a personal access token' }).click();
  await withinViewport(page, '.cds--modal.is-visible .cds--modal-container');
  await page.getByRole('button', { name: 'Token permission guide' }).click();
  await withinViewport(page, '.cds--modal.is-visible .cds--modal-container');
  // WebKit can rest on the document between cycles; it must never reach a control behind the dialog.
  for (let index = 0; index < 30; index++) {
    await page.keyboard.press('Tab');
    expect(await page.evaluate(() => !document.activeElement?.closest('#root'))).toBe(true);
  }
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toBeHidden();
  await expect(connect).toBeFocused();

  const more = page.getByRole('group', { name: 'Actions for platform-automation-service-account' }).getByRole('button', { name: 'Actions' });
  await more.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('menu', { name: 'Actions' })).toBeVisible();
  await withinViewport(page, '.cds--menu--open');
  await page.getByRole('menuitem', { name: 'Remove' }).click();
  await expect(page.getByRole('dialog', { name: 'Remove account' })).toBeVisible();
  await page.getByRole('button', { name: 'Cancel' }).click();
  await expect(more).toBeFocused();
});

test('removing an account moves focus to the page heading, not the document', async ({ page }) => {
  let removed = false;
  await mockBackend(page, {
    Accounts: () => (fixtures.Accounts([]) as { login: string }[]).filter((account) => !removed || account.login === 'octo-operator'),
    RemoveAccount: () => { removed = true; },
  });
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('group', { name: 'Actions for platform-automation-service-account' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove' }).click();
  await page.getByRole('dialog', { name: 'Remove account' }).getByRole('button', { name: 'Remove account' }).click();
  await expect(page.getByRole('group', { name: 'Actions for platform-automation-service-account' })).toHaveCount(0);
  await expect(page.getByRole('heading', { level: 1, name: 'Accounts' })).toBeFocused();
});

test('clearing a revealed token hides the next one', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Connect GitHub account' }).click();
  await page.getByRole('button', { name: 'Use a personal access token' }).click();
  const token = page.getByLabel('Personal access token', { exact: true });
  await token.fill('github_pat_example');
  await page.getByRole('button', { name: 'Reveal token' }).click();
  await expect(token).toHaveAttribute('type', 'text');
  await page.getByRole('button', { name: 'Clear token' }).click();
  await expect(page.getByLabel('Personal access token', { exact: true })).toHaveAttribute('type', 'password');
});

test('loading, empty and error states explain what to do', async ({ page }) => {
  await mockBackend(page, { Accounts: () => [], CLISessions: () => [], LocalRunners: () => [] });
  await page.goto('/');
  await expect(page.getByText('No runners on this computer yet')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Add runner with a token' })).toBeVisible();
  await openView(page, 'Runners on GitHub');
  await expect(page.getByText('Connect a GitHub account in Accounts')).toBeVisible();
  await page.getByRole('button', { name: 'Connect GitHub account' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Accounts' })).toBeVisible();
  await page.getByRole('button', { name: 'Use a GitHub CLI session' }).click();
  await expect(page.getByText('gh auth login')).toBeVisible();
});

test('a slow account load shows progress, not an empty table', async ({ page }) => {
  let release = () => {};
  const pending = new Promise<void>((resolve) => { release = resolve; });
  await mockBackend(page, { Accounts: async () => { await pending; return []; } });
  await page.goto('/');
  await openView(page, 'Accounts');
  await expect(page.getByText('Updating account information…')).toBeVisible();
  await expect(page.getByRole('table')).toHaveCount(0);
  release();
  await expect(page.getByText('No GitHub accounts are connected.')).toBeVisible();
});

test('a storage failure is explained instead of a blank screen', async ({ page }) => {
  await mockBackend(page, { Accounts: () => { throw new Error('vault locked'); } });
  await page.goto('/');
  await expect(page.getByText('Local storage unavailable')).toBeVisible();
  await openView(page, 'Accounts');
  await expect(page.getByRole('button', { name: 'Connect GitHub account' })).toBeDisabled();
});

test('runner inventory starts with the saved default profile', async ({ app: page }) => {
  await page.goto('/');
  await expect(page.getByLabel('GitHub account')).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001', { timeout: 1500 });
  await openView(page, 'Runners on GitHub');
  await expect(page.getByRole('combobox', { name: 'Repository' })).toBeVisible();
});

test('row actions stay inside the smallest window, with long names and legacy rows', async ({ page }) => {
  await mockBackend(page, {
    LocalRunners: () => [...localRunners, legacyRunner],
    Accounts: (args) => [...(fixtures.Accounts(args) as object[]), legacyAccount],
  });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  for (const view of ['Runners', 'Accounts']) {
    await openView(page, view);
    for (const actions of await page.getByRole('main').getByRole('button', { name: 'Actions' }).all()) {
      await actions.scrollIntoViewIfNeeded();
      const box = await actions.boundingBox();
      expect(box!.x + box!.width, view).toBeLessThanOrEqual(viewports.minimum.width);
    }
    expect(await layoutProblems(page, 'light')).toEqual([]);
  }
});

for (const [name, viewport] of Object.entries({ 'default window at 200% zoom': { width: 560, height: 380 }, 'minimum window at 200% zoom': { width: 380, height: 260 } })) {
  test(`the ${name} keeps the header readable and gives the content the window`, async ({ app: page }) => {
    await page.setViewportSize(viewport);
    await page.goto('/');
    await expect(page.getByLabel('GitHub account')).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
    const boxes = await page.evaluate(() => ['.app-brand', '.account-switcher', '.topbar-actions .cds--menu-button__trigger']
      .map((selector) => document.querySelector(selector)!.getBoundingClientRect().toJSON() as DOMRect));
    const [brand, ...rest] = boxes;
    for (const box of rest) expect(box.x >= brand.x + brand.width || box.y >= brand.y + brand.height, 'header items overlap the name').toBe(true);
    const select = await page.locator('#profile').boundingBox();
    expect(select!.width).toBeGreaterThanOrEqual(144);
    const nav = await page.locator('nav').boundingBox();
    expect(nav!.width).toBeLessThan(viewport.width * 0.2);
    await expect(page.getByRole('navigation', { name: 'Workspace' }).getByRole('button', { name: 'Accounts', exact: true })).toBeVisible();
    expect(await layoutProblems(page, 'light')).toEqual([]);
  });
}

test('Back and Forward move between views', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Accounts');
  await openView(page, 'Computers');
  await page.goBack();
  await expect(page.getByRole('heading', { level: 1, name: 'Accounts' })).toBeVisible();
  await page.goBack();
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
  await page.goForward();
  await expect(page.getByRole('heading', { level: 1, name: 'Accounts' })).toBeVisible();
  await page.reload();
  await expect(page.getByRole('heading', { level: 1, name: 'Accounts' })).toBeVisible();
});

test('the way to connect an account from Runners asks once, not on every later visit', async ({ page }) => {
  await mockBackend(page, { Accounts: () => [], CLISessions: () => [], LocalRunners: () => [] });
  await page.goto('/');
  await page.getByRole('main').getByRole('button', { name: 'Connect GitHub account' }).click();
  const dialog = page.getByRole('dialog', { name: 'Connect GitHub account' });
  await expect(dialog).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await openView(page, 'Runners');
  await openView(page, 'Accounts');
  await expect(dialog).toHaveCount(0);
});

test('a control reached with the keyboard is scrolled into view in a long dialog', async ({ page }) => {
  await page.setViewportSize(viewports.minimum);
  await mockBackend(page);
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner' }).first().click();
  const dialog = page.getByRole('dialog');
  const content = dialog.locator('.cds--modal-content');
  const last = content.locator('input:not([type=hidden]), button, select, summary').last();
  await last.evaluate((element) => (element as HTMLElement).focus({ preventScroll: true }));
  await expect(last).toBeInViewport({ ratio: 1 });
});
