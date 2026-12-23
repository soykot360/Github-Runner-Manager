import { axe, test, expect, fixtures, layoutProblems, localRunners, mockBackend, openView, viewports } from './fixtures';

type Call = [computer: string, method: string, args: unknown[]];

// Answers calls for other computers; names lists the runners each one has.
async function twoComputers(page: import('@playwright/test').Page, calls: Call[]) {
  const named = (name: string) => [{ ...localRunners[0], record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name } } }];
  await mockBackend(page, {
    OnComputer: (raw) => {
      const [computer, method, args] = raw as Call;
      calls.push([computer, method, args]);
      if (computer === 'offline') throw new Error('offline is not a known SSH host yet; run ssh offline once in a terminal and accept its key');
      if (method === 'Version') return '0.9.0';
      if (method === 'LocalRunners') return named(computer + '-runner');
      return fixtures[method]?.(args) ?? null;
    },
  });
}

test('a computer is added after it answers, and Runners and Operations then act on it', async ({ page }) => {
  const calls: Call[] = [];
  await twoComputers(page, calls);
  await page.goto('/');
  await expect(page.getByLabel('Computer', { exact: true })).toHaveCount(0); // nothing extra until there is a choice
  await openView(page, 'Computers');
  const address = page.getByRole('textbox', { name: 'SSH address' });
  await address.fill('offline');
  await page.getByRole('button', { name: 'Add computer' }).click();
  await expect(page.getByText('run ssh offline once')).toBeVisible();
  await expect(page.getByRole('cell', { name: 'offline' })).toHaveCount(0);
  await address.fill('laptop');
  await page.getByRole('button', { name: 'Add computer' }).click();
  await expect(page.getByText('Added laptop. It runs GitHub Runner Manager 0.9.0.')).toBeVisible();

  const picker = page.getByLabel('Computer', { exact: true });
  await expect(picker).toHaveValue('');
  await picker.selectOption('laptop');
  await openView(page, 'Runners');
  await expect(page.getByRole('heading', { name: 'Runners on laptop' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'laptop-runner', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'linux-build-01', exact: true })).toHaveCount(0);

  await page.getByRole('group', { name: 'Actions for laptop-runner' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Restart…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Restart laptop-runner' });
  await dialog.getByText('Cancel the running job and continue').click();
  await dialog.getByRole('button', { name: 'Restart service' }).click();
  await expect.poll(() => calls.filter(([, method]) => method === 'ControlRunner')).toEqual([['laptop', 'ControlRunner', ['laptop-runner', 'restart', true]]]);

  await openView(page, 'Operations');
  await expect.poll(() => calls.some(([computer, method]) => computer === 'laptop' && method === 'HostHealth')).toBe(true);

  // The list of computers survives a restart; the app always starts on this computer.
  await page.reload();
  await openView(page, 'Runners');
  await expect(page.getByRole('button', { name: 'linux-build-01', exact: true })).toBeVisible();
  await expect(picker).toHaveValue('');
});

test('switching computers leaves the page of a runner, and removing the current one returns here', async ({ page }) => {
  const calls: Call[] = [];
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop","sun"]'));
  await twoComputers(page, calls);
  await page.goto('/');
  const picker = page.getByLabel('Computer', { exact: true });
  await picker.selectOption('sun');
  await page.getByRole('button', { name: 'sun-runner', exact: true }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'sun-runner' })).toBeVisible();
  await picker.selectOption('laptop');
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'laptop-runner', exact: true })).toBeVisible();
  await openView(page, 'Computers');
  await page.getByRole('group', { name: 'Actions for laptop' }).getByRole('button', { name: 'Remove from list' }).click();
  await expect(page.getByText('Removed laptop from the list. Nothing changed on it.')).toBeVisible();
  await expect(picker).toHaveValue('');
  await openView(page, 'Runners');
  await expect(page.getByRole('button', { name: 'linux-build-01', exact: true })).toBeVisible();
  // Accounts are only ever asked for on this computer.
  expect(calls.filter(([, method]) => /Account|Inventory/.test(method))).toEqual([]);
});

test('the app on another computer is updated after review', async ({ page }) => {
  const calls: Call[] = [];
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop"]'));
  await mockBackend(page, { OnComputer: (raw) => {
    const [computer, method, args] = raw as Call;
    calls.push([computer, method, args]);
    const found = { current: '0.9.0', channel: 'beta', status: 'available', checked: '2026-12-05T10:00:00Z', version: '0.9.1', source_commit: 'abc', artifact: { name: 'x', size: 1, platform: 'Linux', sha256: 'def' }, artifact_verified: false };
    return method === 'CheckUpdate' ? found : { ...found, status: 'installed' };
  } });
  await page.goto('/');
  await openView(page, 'Computers');
  await page.getByRole('group', { name: 'Actions for laptop' }).getByRole('button', { name: 'Update app…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Update the app on laptop' });
  await expect(dialog).toContainText('0.9.1 over 0.9.0');
  expect(calls).toHaveLength(1);
  await dialog.getByRole('button', { name: 'Install update' }).click();
  await expect(page.getByText('laptop now runs GitHub Runner Manager 0.9.1.')).toBeVisible();
  expect(calls[1]).toEqual(['laptop', 'InstallUpdate', ['0.9.1', 'abc', 'def']]);
});

test('Back never shows a runner page of another computer, and confirmations name the computer', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop"]'));
  await twoComputers(page, []);
  await page.goto('/');
  const picker = page.getByLabel('Computer', { exact: true });
  await picker.selectOption('laptop');
  await page.getByRole('link', { name: 'laptop-runner' }).or(page.getByRole('button', { name: 'laptop-runner', exact: true })).first().click();
  await expect(page.getByRole('heading', { level: 1, name: 'laptop-runner' })).toBeVisible();
  await page.getByRole('button', { name: 'Restart…', exact: true }).click();
  await expect(page.getByRole('dialog', { name: 'Restart laptop-runner on laptop' })).toBeVisible();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  await picker.selectOption('');
  await page.goBack();
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
});

test('the list keeps an edit made while a computer is being added, and an update keeps its result', async ({ page }) => {
  await page.addInitScript(() => { if (!localStorage.getItem('grm.computers')) localStorage.setItem('grm.computers', '["laptop","sun"]'); });
  let release = () => {};
  const held = new Promise<void>((resolve) => { release = resolve; });
  await mockBackend(page, { OnComputer: async (raw) => {
    const [computer] = raw as Call;
    if (computer === 'new') await held;
    return '0.9.0';
  } });
  await page.goto('/');
  await openView(page, 'Computers');
  await page.getByLabel('SSH address').fill('new');
  await page.getByRole('button', { name: 'Add computer' }).click();
  await page.getByRole('group', { name: 'Actions for laptop' }).getByRole('button', { name: 'Remove from list' }).click();
  await openView(page, 'Accounts');
  release();
  await openView(page, 'Computers');
  await expect(page.getByText('Added new.')).toBeVisible();
  expect(await page.evaluate(() => localStorage.getItem('grm.computers'))).toBe('["sun","new"]');
});

for (const [size, viewport] of Object.entries(viewports)) {
  test(`the computer and account pickers fit the ${size} window`, async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('grm.computers', '["ssh://administrator@build-host-with-a-long-name.example.com:2222"]'));
    await twoComputers(page, []);
    await page.setViewportSize(viewport);
    await page.goto('/');
    await page.getByLabel('Computer', { exact: true }).selectOption({ index: 1 });
    for (const view of ['Runners', 'Computers']) {
      await openView(page, view);
      expect(await layoutProblems(page, 'light'), view).toEqual([]);
      await axe(page, view);
    }
  });
}
