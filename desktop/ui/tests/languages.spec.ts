import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';
import { axe, mockBackend } from './fixtures';

const texts: Record<string, string> = JSON.parse(readFileSync(new URL('../../../crates/ui/languages/bn-Latn.json', import.meta.url), 'utf8'));
// The core names this control itself, in English, with the same words.
const translated = new Set(Object.keys(texts).filter((text) => texts[text] !== text && text !== 'Outbound network'));

test('another language reaches every page and stays after a restart', async ({ page }) => {
  await mockBackend(page);
  await page.goto('/');
  await page.getByRole('button', { name: 'Language' }).click();
  await page.getByRole('menuitemradio', { name: 'Bangla (Latin letters)' }).click();
  const menu = page.locator('.nav-group button');
  await expect(menu.nth(1)).toHaveText(texts['Computers']!);
  await expect(page.locator('html')).toHaveAttribute('lang', 'bn-Latn');
  // Texts of the interface that are still English; what the core or GitHub wrote is not in the file.
  const english = () => page.locator('body').evaluate((body) => {
    const found: string[] = [];
    const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) found.push(walker.currentNode.textContent!.trim());
    for (const item of body.querySelectorAll('[aria-label],[title],[placeholder]')) for (const name of ['aria-label', 'title', 'placeholder']) found.push(item.getAttribute(name) ?? '');
    return found;
  }).then((found) => found.filter((text) => translated.has(text)));
  for (let index = 0; index < 8; index++) {
    await menu.nth(index).click();
    await expect(page.locator('main h1')).toHaveText((await menu.nth(index).textContent())!);
    await page.waitForLoadState('networkidle');
    expect(await english(), `page ${index + 1}`).toEqual([]);
  }
  await axe(page, 'another language');
  await menu.first().click();
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  for (const tab of ['Overview', 'Jobs', 'Logs', 'Settings']) {
    await page.getByRole('tab', { name: texts[tab]! }).click();
    expect(await english(), tab).toEqual([]);
  }
  await page.reload();
  await page.getByRole('button', { name: texts['Language']! }).click();
  await page.getByRole('menuitemradio', { name: 'English' }).click();
  await expect(menu.nth(1)).toHaveText('Computers');
});
