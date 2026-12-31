import { axe, test, expect, fixtures, layoutProblems, localRunners, mockBackend, openView, viewports, withinViewport } from './fixtures';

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

test('a computer is added after it answers, and Runners and Health and backup then act on it', async ({ page }) => {
  const calls: Call[] = [];
  await twoComputers(page, calls);
  await page.goto('/');
  await expect(page.getByLabel('Computer', { exact: true })).toHaveCount(0); // nothing extra until there is a choice
  await openView(page, 'Computers');
  await page.getByRole('button', { name: 'Add computer' }).click();
  const address = page.getByRole('textbox', { name: 'SSH address' });
  await address.fill('offline');
  await page.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(page.getByText('run ssh offline once')).toBeVisible();
  await expect(page.getByRole('cell', { name: 'offline' })).toHaveCount(0);
  await address.fill('laptop');
  await page.keyboard.press('Enter');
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

  await openView(page, 'Health and backup');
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
  await page.getByRole('group', { name: 'Actions for laptop' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove from list' }).click();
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
    if (method === 'Version') return '0.9.0';
    if (method === 'LocalRunners') return [];
    return method === 'CheckUpdate' ? found : { ...found, status: 'installed' };
  } });
  await page.goto('/');
  await openView(page, 'Computers');
  await page.getByRole('group', { name: 'Actions for laptop' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Update app…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Update the app on laptop' });
  await expect(dialog).toContainText('0.9.1 over 0.9.0');
  const installs = () => calls.filter(([, method]) => method === 'InstallUpdate');
  expect(installs()).toEqual([]);
  await dialog.getByRole('button', { name: 'Install update' }).click();
  await expect(page.getByText('laptop now runs GitHub Runner Manager 0.9.1.')).toBeVisible();
  expect(installs()).toEqual([['laptop', 'InstallUpdate', ['0.9.1', 'abc', 'def']]]);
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
    const [computer, method] = raw as Call;
    if (computer === 'new') await held;
    return method === 'Version' ? '0.9.0' : null;
  } });
  await page.goto('/');
  await openView(page, 'Computers');
  await page.getByRole('button', { name: 'Add computer' }).click();
  await page.getByLabel('SSH address').fill('new');
  await page.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(page.getByRole('dialog').getByText('Connecting to new…')).toBeVisible();
  await page.getByRole('button', { name: 'Continue in background' }).click();
  await page.getByRole('group', { name: 'Actions for laptop' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove from list' }).click();
  await openView(page, 'Accounts');
  release();
  await openView(page, 'Computers');
  await expect(page.getByText('Added new.')).toBeVisible();
  expect(await page.evaluate(() => localStorage.getItem('grm.computers'))).toBe('["sun","new"]');
});

test('a computer gets a name of its own, while calls keep using its address', async ({ page }) => {
  const calls: Call[] = [];
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop","root@10.0.0.5"]'));
  await twoComputers(page, calls);
  await page.goto('/');
  await openView(page, 'Computers');
  const picker = page.getByLabel('Computer', { exact: true });
  await picker.selectOption('root@10.0.0.5');
  const rename = async (from: string, to: string) => {
    await page.getByRole('group', { name: 'Actions for ' + from }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Edit…' }).click();
    await page.getByRole('dialog', { name: 'Edit ' + from }).getByLabel('Name').fill(to);
  };
  await rename('root@10.0.0.5', 'Laptop');
  await expect(page.getByText('Another computer already uses this name.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Save' })).toBeDisabled();
  await page.getByRole('dialog').getByLabel('Name').fill(' Build server ');
  await axe(page, 'rename a computer');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByRole('cell', { name: 'Build server Current root@10.0.0.5' })).toBeVisible();

  await page.getByRole('button', { name: 'Add computer' }).click();
  await page.getByLabel('SSH address').fill('build server');
  await expect(page.getByText('Another computer already uses this name.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Add', exact: true })).toBeDisabled();
  await page.getByRole('button', { name: 'Cancel' }).click();

  await openView(page, 'Runners');
  await expect(page.getByRole('heading', { name: 'Runners on Build server' })).toBeVisible();
  calls.length = 0;
  await page.reload();
  await picker.selectOption({ label: 'Build server' });
  await expect(page.getByRole('button', { name: 'root@10.0.0.5-runner', exact: true })).toBeVisible();
  expect(new Set(calls.map(([computer]) => computer))).toEqual(new Set(['root@10.0.0.5']));

  // An empty name brings the address back, and removing a computer forgets its name.
  await openView(page, 'Computers');
  await rename('Build server', '');
  await page.getByRole('button', { name: 'Save' }).click();
  await expect(picker.locator('option:checked')).toHaveText('root@10.0.0.5');
  await rename('laptop', 'Work');
  await page.getByRole('button', { name: 'Save' }).click();
  await page.getByRole('group', { name: 'Actions for Work' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove from list' }).click();
  await expect(page.getByText('Removed Work from the list.')).toBeVisible();
  expect(await page.evaluate(() => localStorage.getItem('grm.computer-names'))).toBe('{}');
});

test('a computer is added with its address and a name', async ({ page }) => {
  await page.addInitScript(() => { if (!localStorage.getItem('grm.computers')) localStorage.setItem('grm.computers', '["laptop"]'); });
  await twoComputers(page, []);
  await page.goto('/');
  await openView(page, 'Computers');
  const [address, name, add] = [page.getByLabel('SSH address'), page.getByLabel('Name (optional)'), page.getByRole('button', { name: 'Add', exact: true })];
  await page.getByRole('button', { name: 'Add computer' }).click();
  await address.fill('offline');
  await name.fill('LAPTOP');
  await expect(page.getByText('Another computer already uses this name.')).toBeVisible();
  await expect(add).toBeDisabled();
  await name.fill(' Build server ');
  await add.click();
  await expect(page.getByText('run ssh offline once')).toBeVisible();
  await expect(name).toHaveValue(' Build server '); // kept for another try
  await address.fill('root@10.0.0.5');
  await axe(page, 'add a computer with a name');
  await add.click();
  await expect(page.getByText('Added Build server. It runs GitHub Runner Manager 0.9.0.')).toBeVisible();
  await expect(page.getByRole('cell', { name: 'Build server root@10.0.0.5' })).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await page.reload();
  await expect(page.getByLabel('Computer', { exact: true }).locator('option')).toHaveText(['All computers', 'This computer', 'laptop', 'Build server']);
});

test('computers are imported from the SSH configuration and only added ones are connected to', async ({ page }) => {
  const calls: Call[] = [];
  let hosts = ['laptop', 'sun', 'build'];
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop"]'));
  await twoComputers(page, calls);
  await mockBackend(page, { SSHComputers: () => hosts, OnComputer: (raw) => { calls.push(raw as Call); return null; } });
  await page.goto('/');
  await openView(page, 'Computers');
  const open = page.getByRole('button', { name: 'Import from SSH configuration…' });
  await open.click();
  const dialog = page.getByRole('dialog', { name: 'Import from SSH configuration' });
  await expect(dialog.getByRole('checkbox')).toHaveCount(2); // laptop is in the list already
  await expect(dialog.getByRole('button', { name: 'Add selected' })).toBeDisabled();
  await dialog.getByText('sun', { exact: true }).click();
  await axe(page, 'import computers');
  expect(new Set(calls.map(([computer]) => computer))).toEqual(new Set(['laptop']));
  await dialog.getByRole('button', { name: 'Add selected' }).click();
  await expect(page.getByText('Added sun.')).toBeVisible();
  await expect(page.getByLabel('Computer', { exact: true }).locator('option')).toHaveText(['All computers', 'This computer', 'laptop', 'sun']);
  await expect.poll(() => new Set(calls.map(([computer]) => computer))).toEqual(new Set(['laptop', 'sun']));
  hosts = ['laptop', 'sun'];
  await open.click();
  await expect(page.getByText('names no other computers to add')).toBeVisible();
});

test('Back after swapping names never opens a runner of the wrong computer', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop","sun"]'));
  await twoComputers(page, []);
  await page.goto('/');
  const picker = page.getByLabel('Computer', { exact: true });
  const rename = async (from: string, to: string) => {
    await openView(page, 'Computers');
    await page.getByRole('group', { name: 'Actions for ' + from }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Edit…' }).click();
    await page.getByRole('dialog').getByLabel('Name').fill(to);
    await page.getByRole('button', { name: 'Save' }).click();
  };
  await rename('laptop', 'Work');
  await openView(page, 'Runners');
  await picker.selectOption('laptop');
  await page.getByRole('button', { name: 'laptop-runner', exact: true }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'laptop-runner' })).toBeVisible();
  await rename('Work', 'Old');
  await rename('sun', 'Work');
  await picker.selectOption('sun');
  await page.goBack();
  await expect(page.getByRole('heading', { level: 1, name: 'laptop-runner' })).toHaveCount(0);
});

test('a computer without the app gets it from here, as the command-line tool or the desktop app', async ({ page }) => {
  const installs: unknown[][] = [];
  let failure = 'installing on root@10.0.0.9 needs root, or an account that can run sudo without a password';
  await mockBackend(page, {
    OnComputer: () => { throw new Error('root@10.0.0.9 does not have GitHub Runner Manager; choose Check connection under Computers to install it there'); },
    InstallOnComputer: (args) => { installs.push(args); if (failure) throw new Error(failure); return '0.9.0'; },
  });
  await page.goto('/');
  await openView(page, 'Computers');
  // The address typed before is still there for another try.
  const add = async () => {
    await page.getByRole('button', { name: 'Add computer' }).click();
    await page.getByRole('button', { name: 'Add', exact: true }).click();
  };
  await page.getByRole('button', { name: 'Add computer' }).click();
  await page.getByLabel('SSH address').fill('root@10.0.0.9');
  await page.getByRole('button', { name: 'Add', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Install GitHub Runner Manager on root@10.0.0.9' });
  await axe(page, 'install the app');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  expect(installs).toEqual([]);
  await expect(page.getByRole('cell', { name: 'root@10.0.0.9', exact: true })).toHaveCount(0);

  await add();
  await dialog.getByRole('button', { name: 'Install', exact: true }).click();
  await expect(page.getByText('needs root, or an account')).toBeVisible();
  await expect(page.getByRole('cell', { name: 'root@10.0.0.9', exact: true })).toHaveCount(0);

  failure = '';
  await add();
  await dialog.getByText('Desktop app, for computers with a screen').click();
  await dialog.getByRole('button', { name: 'Install', exact: true }).click();
  await expect(page.getByText('Installed GitHub Runner Manager 0.9.0 on root@10.0.0.9 and added it.')).toBeVisible();
  await expect(page.getByRole('cell', { name: 'root@10.0.0.9', exact: true })).toBeVisible();
  expect(installs).toEqual([['root@10.0.0.9', 'cli'], ['root@10.0.0.9', 'desktop']]);
});

test('a computer with an app too old to answer is updated from here', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["earth"]'));
  const installs: unknown[][] = [];
  await mockBackend(page, {
    OnComputer: (raw) => {
      if (installs.length) return (raw as Call)[1] === 'Version' ? '0.9.0' : null;
      throw new Error('the GitHub Runner Manager on earth is too old to be managed from here; choose Check connection under Computers to update it');
    },
    InstallOnComputer: (args) => { installs.push(args); return '0.9.0'; },
  });
  await page.goto('/');
  await openView(page, 'Computers');
  const dialog = page.getByRole('dialog', { name: 'Update the app on earth' });
  const open = async (item: string) => {
    await page.getByRole('group', { name: 'Actions for earth' }).getByRole('button', { name: 'Actions' }).click();
    await page.getByRole('menuitem', { name: item }).click();
    await expect(dialog).toBeVisible();
  };
  await open('Check connection');
  await axe(page, 'update an old app');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  expect(installs).toEqual([]);
  await open('Update app…');
  await dialog.getByRole('button', { name: 'Install update' }).click();
  await expect(page.getByText('Updated GitHub Runner Manager to 0.9.0 on earth.')).toBeVisible();
  expect(installs).toEqual([['earth', 'installed']]);
});

test('the list shows versions and updates, and updates apps and runners one by one or together', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop","earth","offline"]'));
  const calls: Call[] = [];
  const runner = (name: string, version: string) => ({ ...localRunners[0], service: { ...localRunners[0].service, busy: false },
    record: { ...localRunners[0].record, runner_version: version, request: { ...localRunners[0].record.request, name } } });
  const found = { current: '0.9.0', channel: 'beta', status: 'available', checked: '', version: '0.9.1', source_commit: 'abc', artifact: { name: 'x', size: 1, platform: 'Linux', sha256: 'def' }, artifact_verified: false };
  const defaults = { ...(fixtures.RunnerDefaults([]) as object), runner_version: '2.339.1' };
  let laptop = [runner('a', '2.338.2'), runner('b', '2.338.2'), runner('c', '2.339.1')];
  await mockBackend(page, {
    CheckUpdate: () => ({ ...found, status: 'up_to_date' }), RunnerDefaults: () => defaults, LocalRunners: () => [runner('here-old', '2.338.2')],
    BulkRunners: (args) => { calls.push(['', 'BulkRunners', args]); return [{}]; },
    InstallOnComputer: (args) => { calls.push([String(args[0]), 'InstallOnComputer', args]); return '0.9.0'; },
    OnComputer: (raw) => {
      const [computer, method, args] = raw as Call;
      if (computer === 'offline') throw new Error('offline refused the SSH sign-in');
      if (computer === 'earth') throw new Error('the GitHub Runner Manager on earth is too old to be managed from here; choose Check connection');
      if (method === 'InstallUpdate' || method === 'BulkRunners') calls.push([computer, method, args]);
      return { Version: '0.9.0', CheckUpdate: found, RunnerDefaults: defaults, LocalRunners: laptop,
        InstallUpdate: found, BulkRunners: [{}, { error: 'a job is running' }] }[method] ?? null;
    },
  });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await openView(page, 'Computers');
  const row = (name: string) => page.getByRole('table', { name: 'Computers', exact: true }).getByRole('row').filter({ has: page.getByRole('group', { name: 'Actions for ' + name, exact: true }) }).or(
    page.getByRole('table', { name: 'Computers', exact: true }).getByRole('row', { name: new RegExp('^' + name) })).first();
  await expect(row('laptop')).toContainText('0.9.0Update available: 0.9.1');
  await expect(row('laptop')).toContainText('2 can update to 2.339.1');
  await expect(row('This computer')).toContainText('Up to date');
  await expect(row('earth')).toContainText('Too old to be managed');
  await expect(row('offline')).toContainText('offline refused the SSH sign-in');
  expect(await layoutProblems(page, 'light')).toEqual([]);
  await row('laptop').getByRole('button', { name: 'Update…' }).scrollIntoViewIfNeeded();
  await withinViewport(page, '[aria-label="Actions for laptop"] button');
  await axe(page, 'computers with updates');

  // One computer: only its own updates are offered.
  await row('laptop').getByRole('button', { name: 'Update…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Update' });
  await expect(dialog.getByRole('checkbox', { name: /^laptop: / })).toHaveCount(2);
  await dialog.getByRole('button', { name: 'Cancel' }).click();

  await page.getByRole('button', { name: 'Update all…' }).click();
  await expect(dialog.getByRole('checkbox', { name: /→/ })).toHaveCount(4);
  await expect(dialog).toContainText('laptop: 2 runners → 2.339.1 (a, b)');
  await axe(page, 'update dialog');
  await dialog.getByText('This computer: 1 runner').click(); // left out
  expect(calls).toEqual([]);
  await dialog.getByRole('button', { name: 'Update selected' }).click();
  const results = page.getByRole('status', { name: 'Update results' });
  await expect(results).toContainText('a job is running');
  await expect(results).toContainText('earthApp updated to 0.9.0');
  // On a computer the app goes first, then its runners.
  expect(calls.filter(([computer]) => computer === 'laptop')).toEqual([['laptop', 'InstallUpdate', ['0.9.1', 'abc', 'def']], ['laptop', 'BulkRunners', ['update', ['a', 'b'], false, '']]]);
  expect(calls.filter(([computer]) => computer !== 'laptop')).toEqual([['earth', 'InstallOnComputer', ['earth', 'installed']]]);

  // Cancelling running jobs is a choice of its own, and the dialog names the jobs that run now, not when the list was read.
  calls.length = 0;
  const busy = (name: string) => ({ ...runner(name, '2.338.2'), service: { ...localRunners[0].service, busy: true } });
  laptop = [busy('a'), runner('b', '2.338.2'), runner('c', '2.339.1')];
  await expect(dialog).toHaveCount(0);
  await row('laptop').getByRole('button', { name: 'Update…' }).click();
  await expect(dialog).toContainText('Running a job now: laptop · a.');
  await dialog.getByText('Cancel any running job on these runners').click();
  await dialog.getByRole('button', { name: 'Update selected' }).click();
  await expect.poll(() => calls.find(([, method]) => method === 'BulkRunners')?.[2]).toEqual(['update', ['a', 'b'], true, '']);

  // A runner that got a newer version after the dialog opened is not put back.
  calls.length = 0;
  await expect(results).toContainText('laptop · a');
  await row('laptop').getByRole('button', { name: 'Update…' }).click();
  await expect(dialog.getByText('Checking what runs there now…')).toHaveCount(0);
  await expect(dialog).toContainText('2 runners → 2.339.1 (a, b)');
  laptop = [runner('a', '2.340.0'), runner('b', '2.338.2'), runner('c', '2.339.1')];
  await dialog.getByRole('button', { name: 'Update selected' }).click();
  await expect(results).toContainText('Nothing to update');
  expect(calls.find(([, method]) => method === 'BulkRunners')?.[2]).toEqual(['update', ['b'], false, '']);

  await page.getByRole('button', { name: '3 runners on laptop' }).click();
  await expect(page.getByRole('heading', { name: 'Runners on laptop' })).toBeVisible();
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
