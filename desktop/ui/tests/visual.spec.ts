import type { Page } from '@playwright/test';
import { test, expect, openView, viewports } from './fixtures';

// Pixel baselines are rendered in the pinned Playwright Linux container (see docs/development.md), so
// font rasterisation matches CI. Run `npm run test:visual` to compare, never refresh them blindly.
test.skip(!process.env.PLAYWRIGHT_VISUAL, 'pixel baselines run in the pinned Playwright container');

const localLoaded = (page: Page) => expect(page.getByRole('button', { name: 'linux-build-01', exact: true })).toBeVisible();

const screens: Record<string, (page: Page) => Promise<void>> = {
  'runners-local': async () => {},
  accounts: async (page) => {
    await openView(page, 'Accounts');
    await expect(page.getByRole('table', { name: 'Saved accounts' })).toBeVisible();
  },
  'runners-picker': async (page) => {
    await openView(page, 'Runners on GitHub');
    await page.getByRole('combobox', { name: 'Repository' }).click();
    await expect(page.getByRole('listbox')).toBeVisible();
  },
  'runners-table': async (page) => {
    await openView(page, 'Runners on GitHub');
    await page.getByRole('combobox', { name: 'Repository' }).fill('lifecycle');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await page.getByRole('button', { name: 'List runners' }).click();
    await expect(page.getByRole('table').filter({ hasText: 'macos-arm64-build-runner' })).toBeVisible();
    // Typing, the list box and the click each scroll the page, and where WebKit ends up depends on timing.
    await page.locator('main').evaluate((main) => { main.scrollTop = 0; });
    await page.mouse.move(0, 0); // the row now under the pointer would be drawn hovered
  },
  repositories: async (page) => {
    await openView(page, 'Repositories');
    await expect(page.getByRole('table')).toBeVisible();
  },
  'runner-details': async (page) => {
    await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
    await expect(page.getByRole('dialog').getByText('runner ID 7')).toBeVisible();
  },
  'add-runner-review': async (page) => {
    await page.getByRole('button', { name: 'Add runner' }).first().click();
    const dialog = page.getByRole('dialog');
    await dialog.getByText('Paste a registration token from GitHub').click();
    await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
    for (let step = 0; step < 4; step++) await dialog.getByRole('button', { name: 'Next' }).click();
    const token = dialog.getByLabel('Registration token', { exact: true });
    await expect(token).toBeVisible();
    // Focus scrolls the small window's dialog; doing it here keeps that scroll from landing mid-capture.
    await token.focus();
    await expect(token).toBeFocused();
    await expect(dialog.getByText('Checking…')).toHaveCount(0);
    // WebKit sometimes leaves the overlay or body a few pixels scrolled after the focus scroll; the content fits, so reset it.
    await page.locator('.cds--modal.is-visible').evaluate((modal) => {
      for (const el of [modal, ...modal.querySelectorAll<HTMLElement>('*')]) el.scrollTop = 0;
    });
  },
  updates: async (page) => {
    await openView(page, 'Application updates');
    await expect(page.getByLabel('Release channel')).toBeVisible();
  },
  'token-dialog': async (page) => {
    await openView(page, 'Accounts');
    await page.getByRole('button', { name: 'Connect GitHub account' }).click();
    await page.getByRole('button', { name: 'Use a personal access token' }).click();
    await expect(page.getByRole('dialog')).toBeVisible();
  },
};

for (const scheme of ['light', 'dark'] as const) {
  for (const size of ['minimum', 'default'] as const) {
    for (const [name, open] of Object.entries(screens)) {
      test(`${name} ${scheme} ${size}`, async ({ app: page }) => {
        await page.emulateMedia({ colorScheme: scheme });
        await page.setViewportSize(viewports[size]);
        await page.clock.setFixedTime('2026-12-05T10:00:00Z'); // the list shows when it was read
        await page.goto('/');
        await localLoaded(page); // the local list and the accounts load separately and shift the page
        await expect(page.getByLabel('GitHub account')).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
        await open(page);
        await page.evaluate(async () => { await document.fonts.ready; if (!document.querySelector('[role=listbox], [role=dialog]')) (document.activeElement as HTMLElement | null)?.blur(); });
        await expect(page).toHaveScreenshot(`${name}-${scheme}-${size}.png`);
      });
    }
  }
}
