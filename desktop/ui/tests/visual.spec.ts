import type { Page } from '@playwright/test';
import { test, expect, openView, viewports } from './fixtures';

// Pixel baselines are rendered in the pinned Playwright Linux container (see docs/development.md), so
// font rasterisation matches CI. Run `npm run test:visual` to compare, never refresh them blindly.
test.skip(!process.env.PLAYWRIGHT_VISUAL, 'pixel baselines run in the pinned Playwright container');

const screens: Record<string, (page: Page) => Promise<void>> = {
  accounts: async () => {},
  'runners-picker': async (page) => {
    await openView(page, 'Runners');
    await expect(page.getByText('linux-build-01', { exact: true })).toBeVisible(); // the local list loads separately and shifts the page
    await page.getByLabel('GitHub account').selectOption({ label: 'octo-operator · github.com · 0a1b2c3d' });
    await page.getByRole('combobox', { name: 'Repository' }).click();
    await expect(page.getByRole('listbox')).toBeVisible();
  },
  'runners-table': async (page) => {
    await openView(page, 'Runners');
    await expect(page.getByText('linux-build-01', { exact: true })).toBeVisible(); // the local list loads separately and shifts the page
    await page.getByLabel('GitHub account').selectOption({ label: 'octo-operator · github.com · 0a1b2c3d' });
    await page.getByRole('combobox', { name: 'Repository' }).fill('lifecycle');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('Enter');
    await page.getByRole('button', { name: 'List runners' }).click();
    await expect(page.getByRole('table').filter({ hasText: 'macos-arm64-build-runner' })).toBeVisible();
    // Typing, the list box and the click each scroll the page, and where WebKit ends up depends on timing.
    await page.getByRole('heading', { name: 'On GitHub', exact: true }).evaluate((heading) => heading.scrollIntoView({ block: 'start' }));
    await page.mouse.move(0, 0); // the row now under the pointer would be drawn hovered
  },
  repositories: async (page) => {
    await openView(page, 'Repositories');
    await page.getByLabel('GitHub account').selectOption({ label: 'octo-operator · github.com · 0a1b2c3d' });
    await expect(page.getByRole('table')).toBeVisible();
  },
  'runners-local': async (page) => {
    await openView(page, 'Runners');
    await expect(page.getByText('linux-build-01', { exact: true })).toBeVisible(); // the local list loads separately and shifts the page
    await expect(page.getByRole('table', { name: 'Runners on this computer' })).toBeVisible();
  },
  'add-runner-review': async (page) => {
    await openView(page, 'Runners');
    await expect(page.getByText('linux-build-01', { exact: true })).toBeVisible(); // the local list loads separately and shifts the page
    await page.getByRole('button', { name: 'Add runner' }).first().click();
    const dialog = page.getByRole('dialog');
    await dialog.getByText('Paste a registration token from GitHub').click();
    await dialog.getByLabel('Repository, organization or enterprise URL').fill('https://github.com/octo/app');
    for (let step = 0; step < 3; step++) await dialog.getByRole('button', { name: 'Next' }).click();
    await expect(dialog.getByLabel('Registration token', { exact: true })).toBeVisible();
  },
  updates: async (page) => {
    await openView(page, 'Application updates');
    await expect(page.getByLabel('Release channel')).toBeVisible();
  },
  'token-dialog': async (page) => {
    await page.getByRole('button', { name: 'Connect account' }).click();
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
        await page.goto('/');
        await expect(page.getByRole('table', { name: 'Connected GitHub accounts' })).toBeVisible();
        await open(page);
        await page.evaluate(async () => { await document.fonts.ready; if (!document.querySelector('[role=listbox], [role=dialog]')) (document.activeElement as HTMLElement | null)?.blur(); });
        await expect(page).toHaveScreenshot(`${name}-${scheme}-${size}.png`);
      });
    }
  }
}
