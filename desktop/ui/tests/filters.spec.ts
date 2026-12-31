import { axe, test, expect, layoutProblems, localRunners, mockBackend, openView, viewports } from './fixtures';

test('runners are found by user, label and status, and hidden selected ones are counted', async ({ app: page }) => {
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  const table = page.getByRole('table', { name: 'Runners on this computer' });
  const search = page.getByRole('searchbox', { name: 'Search runners' });
  const status = page.getByLabel('Filter runners by status');
  await search.fill('BUILDER platform');
  await expect(table.getByRole('row')).toHaveCount(2);
  await expect(page.getByText('showing 1 of 2')).toBeVisible();
  await search.fill('');
  await status.selectOption({ label: 'Running a job' });
  await expect(table.getByRole('row')).toHaveCount(2);
  await page.getByRole('checkbox', { name: 'Select linux-build-01' }).check({ force: true });
  await status.selectOption({ label: 'Needs attention' });
  await expect(table.getByRole('button', { name: 'shared-runner', exact: true })).toBeVisible();
  await expect(page.getByText('1 selected, 1 not shown:')).toBeVisible();
  expect(await layoutProblems(page, 'light')).toEqual([]);
  await axe(page, 'filtered runners');
  await status.selectOption({ label: 'Stopped' });
  await expect(page.getByText('No runners match the search and filter.')).toBeVisible();
  await page.getByRole('searchbox', { name: 'Search users' }).fill('linux-build');
  await expect(page.getByRole('table', { name: 'Users on this computer' }).getByRole('row')).toHaveCount(2);
});

test('runners on GitHub are filtered by status', async ({ page }) => {
  const runner = (id: number, status: string, busy: boolean) => ({ id, name: 'r' + id, os: 'Linux', status, busy, labels: [] });
  await mockBackend(page, { Inventory: ([, kind]) => kind === 'runners' ? [runner(1, 'online', false), runner(2, 'online', true), runner(3, 'offline', false)] : [{ id: 1, full_name: 'octo/app', private: true }] });
  await page.goto('/');
  await openView(page, 'Runners on GitHub');
  await page.getByLabel('GitHub account').selectOption({ label: 'octo-operator' });
  await page.getByRole('combobox', { name: 'Repository' }).fill('octo');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'List runners' }).click();
  for (const [label, rows] of [['Online', 3], ['Idle', 2], ['Busy', 2], ['Offline', 2], ['All statuses', 4]] as const) {
    await page.getByLabel('Filter runners by status').selectOption({ label });
    await expect(page.getByRole('table').getByRole('row')).toHaveCount(rows);
  }
});

test('jobs are filtered by text and result, and logs by line', async ({ page }) => {
  const job = (id: number, name: string, conclusion: string, head_branch: string) => ({ id, name, workflow_name: 'CI', status: 'completed', conclusion, head_branch, started_at: '2026-12-05T10:00:00Z', completed_at: '2026-12-05T10:02:05Z', html_url: '' });
  await mockBackend(page, {
    RunnerJobs: () => [job(1, 'build', 'success', 'main'), job(2, 'test', 'timed_out', 'main'), job(3, 'test', 'success', 'fix')],
    RunnerLogs: () => 'Listening for Jobs\nERROR disk is full\nJob done',
  });
  await page.goto('/#local/linux-build-01');
  await page.getByRole('tab', { name: 'Jobs' }).click();
  const jobs = page.getByRole('table', { name: 'Recent jobs' });
  await page.getByRole('searchbox', { name: 'Search jobs' }).fill('main');
  await expect(jobs.getByRole('row')).toHaveCount(3);
  await page.getByLabel('Filter jobs by result').selectOption('timed out');
  await expect(jobs.getByRole('row')).toHaveCount(2);
  await expect(jobs).toContainText('CI · test');
  await axe(page, 'filtered jobs');
  await page.getByRole('tab', { name: 'Logs' }).click();
  await page.getByRole('button', { name: 'Read logs' }).click();
  await page.getByRole('searchbox', { name: 'Show lines with' }).fill('error');
  await expect(page.locator('.log-view')).toHaveText('ERROR disk is full');
  await expect(page.getByRole('button', { name: 'Copy these lines' })).toBeVisible();
  await axe(page, 'filtered logs');
});

test('computers are found by the runners on them and by what they need', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["laptop","offline"]'));
  const hosts = Array.from({ length: 12 }, (_, index) => 'host-' + index);
  await mockBackend(page, {
    SSHComputers: () => hosts,
    OnComputer: (raw) => {
      const [computer, method] = raw as [string, string];
      if (computer === 'offline') throw new Error('no route to host');
      if (method === 'Version') return '0.9.0';
      return method === 'LocalRunners' ? [{ ...localRunners[0], record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name: 'gpu-1' } } }] : null;
    },
  });
  await page.goto('/');
  await openView(page, 'Computers');
  const table = page.getByRole('table', { name: 'Computers', exact: true });
  await expect(table.getByRole('row')).toHaveCount(4);
  await page.getByRole('searchbox', { name: 'Search computers and their runners' }).fill('gpu');
  await expect(table.getByRole('row')).toHaveCount(2);
  await page.getByRole('searchbox', { name: 'Search computers and their runners' }).fill('');
  await page.getByLabel('Filter computers by state').selectOption({ label: 'Not reachable or not ready' });
  await expect(table.getByRole('row')).toHaveCount(2);
  await expect(table).toContainText('offline');
  await axe(page, 'filtered computers');
  await page.getByRole('button', { name: 'Import from SSH configuration…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Import from SSH configuration' });
  await dialog.getByText('host-3', { exact: true }).click();
  await dialog.getByRole('searchbox').fill('host-1');
  await expect(dialog.getByRole('checkbox')).toHaveCount(3);
  await expect(dialog.getByText('1 selected')).toBeVisible();
  await axe(page, 'filtered import');
});

test('the runners list is sorted, selected as a whole and kept while the app is open', async ({ page }) => {
  const runner = (index: number) => ({ ...localRunners[0], record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name: 'r-' + index, user: 'u-' + (100 - index) } } });
  await mockBackend(page, { LocalRunners: () => Array.from({ length: 30 }, (_, index) => runner(30 - index)) });
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto('/');
  const table = page.getByRole('table', { name: 'Runners on this computer' });
  const first = table.getByRole('row').nth(1);
  await expect(first).toContainText('r-30');
  await table.getByRole('button', { name: 'Runner', exact: true }).click();
  await expect(first).toContainText('r-1');
  await expect(table.getByRole('columnheader').nth(1)).toHaveAttribute('aria-sort', 'ascending');
  await page.getByRole('checkbox', { name: 'Select all runners in the list' }).click({ force: true });
  await expect(page.getByText('30 selected:')).toBeVisible(); // those on the next page too
  await axe(page, 'sorted runners');
  await page.getByRole('searchbox', { name: 'Search runners' }).fill('r-2');
  await openView(page, 'Computers');
  await openView(page, 'Runners');
  await expect(page.getByRole('searchbox', { name: 'Search runners' })).toHaveValue('r-2');
  await expect(first).toContainText('r-2');
});

test('the keyboard opens pages and their search, but not behind a dialog', async ({ app: page }) => {
  await page.goto('/');
  await expect(page.getByRole('table', { name: 'Runners on this computer' })).toBeVisible();
  await page.keyboard.press('Control+f');
  await expect(page.getByRole('searchbox', { name: 'Search runners' })).toBeFocused();
  await page.keyboard.press('Control+2');
  await expect(page.getByRole('heading', { level: 1, name: 'Computers' })).toBeVisible();
  await page.keyboard.press('Control+f');
  await expect(page.getByRole('searchbox', { name: 'Search computers and their runners' })).toBeFocused();
  await page.getByRole('button', { name: 'About' }).click();
  await expect(page.getByText('with F goes to its search')).toBeVisible();
  await page.keyboard.press('Control+1');
  await expect(page.getByRole('heading', { level: 1, name: 'Computers' })).toBeVisible();
});

test('jobs go further back, also for an organization, and logs have more lines and can be saved', async ({ page }) => {
  const asked: unknown[][] = [];
  const organization = { ...localRunners[0], record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, target: { host: 'github.com', scope: 'org', name: 'acme' } } } };
  let picks = ['', '/home/me/log.txt'];
  await mockBackend(page, {
    LocalRunners: () => [organization],
    RunnerJobs: (args) => { asked.push(args); return [{ id: 1, name: 'build', workflow_name: 'CI', status: 'completed', conclusion: 'success', head_branch: 'main', started_at: '2026-12-05T10:00:00Z', completed_at: '2026-12-05T10:02:05Z', html_url: 'https://github.com/acme/web/actions/runs/1/job/1' }]; },
    RunnerLogs: (args) => { asked.push(args); return 'line'; },
    SaveLog: (args) => { asked.push(args); return picks.shift(); },
  });
  await page.goto('/#local/linux-build-01');
  await page.getByRole('tab', { name: 'Jobs' }).click();
  await expect(page.getByRole('table', { name: 'Recent jobs' })).toContainText('acme/web');
  await page.getByRole('button', { name: 'Look further back' }).click();
  await expect(page.getByText('up to 25 runs each')).toBeVisible();
  await page.getByRole('button', { name: 'Look further back' }).click();
  await expect(page.getByRole('button', { name: 'Look further back' })).toHaveCount(0);
  expect(asked.map((args) => args.slice(1))).toEqual([10, 50, 100].map((runs) => ['org', 'acme', 'linux-build-01', runs]));
  asked.length = 0;
  await page.getByRole('tab', { name: 'Logs' }).click();
  await page.getByRole('button', { name: 'Read logs' }).click();
  await page.getByLabel('How many lines to read').selectOption('2000');
  await expect.poll(() => asked).toEqual([['linux-build-01'], ['linux-build-01', 2000]]);
  const save = page.getByRole('button', { name: 'Save to a file…' });
  await save.click();
  await save.click();
  await expect(page.getByText('Saved to /home/me/log.txt.')).toBeVisible();
  await axe(page, 'logs');
});

test('a folder is typed or picked on this computer', async ({ page }) => {
  await mockBackend(page, { ChooseFolder: () => '/srv/work' });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await page.getByRole('button', { name: /^Browse/ }).first().click();
  await expect(page.getByLabel('Work folder (optional)')).toHaveValue('/srv/work');
  await axe(page, 'browse');
});
