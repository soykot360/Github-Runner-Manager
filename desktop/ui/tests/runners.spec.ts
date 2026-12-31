import { axe, test, expect, fixtures, layoutProblems, legacyRunner, localRunners, mockBackend, openView, viewports, withinViewport } from './fixtures';

test('each runner shows one status, and what to do about it', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Runners');
  const table = page.getByRole('table', { name: 'Runners on this computer' });
  const busy = table.getByRole('row', { name: /linux-build-01/ });
  await expect(busy.getByRole('cell', { name: 'Running a job', exact: true })).toBeVisible();
  const unfinished = table.getByRole('row', { name: /shared-runner/ });
  await expect(unfinished.getByRole('cell', { name: /Not set up\s*Setup did not finish/ })).toBeVisible();
  await expect(page.getByText('1 running a job · 1 needs attention')).toBeVisible();
});

test('the status combines the service here with what GitHub reports', async ({ page }) => {
  const at = (name: string, service = {}, github: object | null = {}) => ({ ...localRunners[0], service: { ...localRunners[0].service, busy: false, ...service },
    record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name } }, github: github && { ...localRunners[0].github, busy: false, status: 'online', ...github } });
  const served = at('jit', { running: false }, null);
  const jit = { ...served, record: { ...served.record, registered: false, request: { ...served.record.request, jit: true } } };
  const hidden = 'GitHub: GitHub API HTTP 404: resource is missing or hidden from this credential';
  await mockBackend(page, { LocalRunners: () => [at('ready'), at('stopped', { running: false }), at('cut-off', {}, { status: 'offline' }), at('unknown', { start_at_boot: false }, null),
    { ...at('unread', {}, null), problem: 'GitHub: not found' },
    { ...at('expired', {}, null), problem: 'GitHub: GitHub API HTTP 401: credential is invalid, expired or revoked' }, { ...at('offline', {}, null), problem: 'GitHub: Get "https://api.github.com/x": dial tcp: lookup api.github.com: no such host' }, { ...at('hidden', {}, null), problem: hidden }, { ...at('gone', { installed: false, running: false }) }, jit] });
  await page.goto('/');
  const row = (name: string) => page.getByRole('row').filter({ has: page.getByRole('button', { name, exact: true }) });
  await expect(row('ready')).toContainText('ReadyWaiting for jobs.');
  await expect(row('cut-off')).toContainText('Not connected');
  await expect(row('unknown')).toContainText('Choose a GitHub account');
  await expect(row('unknown')).toContainText('Doesn’t start at boot.');
  await expect(row('stopped')).toContainText('Takes no jobs until you start it.');
  await expect(row('unread')).toContainText('Its status on GitHub could not be read. GitHub: not found');
  await expect(row('expired')).toContainText('sign-in has expired or was revoked. Connect it again under Accounts.');
  await expect(row('offline')).toContainText('GitHub could not be reached.');
  await expect(row('offline')).not.toContainText('dial tcp');
  await expect(row('hidden')).toContainText('RunningRuns on this computer. Its status on GitHub is unknown: only an admin of');
  await expect(row('hidden')).not.toContainText('HTTP 404');
  await expect(row('gone')).toContainText('Service missing');
  await expect(row('gone').getByRole('button', { name: 'Repair…' })).toBeVisible();
  await expect(row('jit')).toContainText('Just in time');
  await expect(row('jit').getByRole('button', { name: 'Start…' })).toHaveCount(0);
  await expect(page.getByText('1 ready · 5 running · 1 stopped · 5 need attention')).toBeVisible();
  await axe(page, 'runner states');
  await row('stopped').getByRole('button', { name: 'Start…' }).click();
  await expect(page.getByRole('dialog', { name: 'Start stopped' })).toBeVisible();
});

test('large local runner lists paginate and search across pages', async ({ page }) => {
  const runners = Array.from({ length: 60 }, (_, index) => {
    const base = localRunners[0];
    const name = `linux-build-${String(index).padStart(3, '0')}`;
    return {
      ...base,
      record: { ...base.record, request: { ...base.record.request, name, user: `ghr-${name}` } },
      github: base.github ? { ...base.github, name } : undefined,
    };
  });
  await mockBackend(page, { LocalRunners: () => runners });
  await page.goto('/');
  await openView(page, 'Runners');

  const table = page.getByRole('table', { name: 'Runners on this computer' });
  await expect(table.getByRole('row')).toHaveCount(26);
  const next = page.locator('.cds--icon-tooltip', { has: page.locator('[aria-label="Next page"]') });
  await next.getByRole('button').hover();
  await expect(next).toHaveClass(/cds--popover--open/);
  await page.keyboard.press('Escape'); // also while the focus is elsewhere
  await expect(next).not.toHaveClass(/cds--popover--open/);
  await page.getByRole('button', { name: 'Next page' }).click();
  await expect(table.getByRole('button', { name: 'linux-build-025', exact: true })).toBeVisible();
  await expect(table.getByRole('button', { name: 'linux-build-000', exact: true })).toHaveCount(0);

  await page.getByRole('searchbox', { name: 'Search runners' }).fill('linux-build-059');
  await expect(table.getByRole('row')).toHaveCount(2);
  await expect(table.getByRole('button', { name: 'linux-build-059', exact: true })).toBeVisible();
});

test('bulk changes act on the selected rows, ask first and report each runner', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { BulkRunners: (args) => { calls.push(args); return [{}, { error: 'belongs to another user' }]; } });
  await page.goto('/');
  const bar = page.getByRole('group', { name: 'Change selected runners' });
  await expect(bar.getByRole('button', { name: 'Restart…' })).toBeDisabled();
  await page.getByRole('checkbox', { name: 'Select linux-build-01' }).check({ force: true });
  await expect(bar.getByText('1 selected')).toBeVisible();
  await page.getByRole('checkbox', { name: 'Select all runners in the list' }).click({ force: true });
  await expect(bar.getByText('2 selected')).toBeVisible();
  await bar.getByRole('button', { name: 'Restart…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Restart: 2 runners' });
  await expect(dialog.getByText('Jobs may be running')).toBeVisible();
  await axe(page, 'bulk dialog');
  expect(calls).toEqual([]);
  await dialog.getByRole('button', { name: 'Apply to 2 runners' }).click();
  await expect(dialog.getByRole('status', { name: 'Results' })).toContainText('belongs to another user');
  expect(calls).toEqual([['restart', ['linux-build-01', 'shared-runner'], false, '']]);
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect(bar.getByRole('button', { name: 'Restart…' })).toBeDisabled();
});

test('labels and removal work on several runners at once, and every runner reports its result', async ({ page }) => {
  const calls: unknown[][] = [];
  const at = (name: string, id: number, extra = {}) => ({ ...localRunners[0], ...extra, record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name } },
    ...(id ? { github: { ...localRunners[0].github, id, name, labels: [{ id: 1, name: 'self-hosted', type: 'read-only' }, { id: 2, name: 'gpu', type: 'custom' }, { id: 3, name: 'old', type: 'custom' }] } } : { github: undefined }) });
  await mockBackend(page, {
    LocalRunners: () => [at('one', 11), at('two', 12), at('hidden', 0)],
    SetRunnerLabels: (args) => { calls.push(args); return []; },
    RemoveRunner: (args) => { calls.push(args); if (args[0] === 'two') throw new Error('a job is running'); return { steps: [] }; },
  });
  await page.goto('/');
  await expect(page.getByLabel('GitHub account')).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
  const bar = page.getByRole('group', { name: 'Change selected runners' });
  const more = async (item: string) => {
    await page.getByRole('checkbox', { name: 'Select all runners in the list' }).click({ force: true });
    await bar.getByRole('button', { name: 'More' }).click();
    await page.getByRole('menuitem', { name: item }).click();
  };
  await more('Edit labels…');
  const labels = page.getByRole('dialog', { name: 'Labels: 2 runners' });
  await expect(labels).toContainText('can’t change them on GitHub: hidden.');
  await expect(labels.getByRole('button', { name: 'Save labels' })).toBeDisabled();
  await labels.getByLabel('Labels to add').fill('build, gpu');
  await labels.getByLabel('Labels to remove').fill('OLD');
  await axe(page, 'bulk labels');
  await labels.getByRole('button', { name: 'Save labels' }).click();
  await expect(labels.getByRole('status', { name: 'Results' })).toContainText('twoDone');
  const account = '0a1b2c3d-0000-4000-8000-000000000001';
  expect(calls.map((args) => [args[0], args[3], args[4]])).toEqual([[account, '11', ['gpu', 'build']], [account, '12', ['gpu', 'build']]]);
  await labels.getByRole('button', { name: 'Done' }).click();

  calls.length = 0;
  await more('Remove…');
  const remove = page.getByRole('dialog', { name: 'Remove 3 runners' });
  await axe(page, 'bulk removal');
  expect(calls).toEqual([]);
  await remove.getByRole('button', { name: 'Remove runners' }).click();
  const results = remove.getByRole('status', { name: 'Results' });
  await expect(results).toContainText('hiddenDone'); // the failure before it didn't stop it
  await expect(results).toContainText('a job is running');
  expect(calls[0]).toEqual(['one', { unregister: true, delete_workspace: false, delete_user: false, force: false }, account, '']);
  // What failed can be forced, on its own and once.
  await axe(page, 'bulk removal results');
  await remove.getByRole('button', { name: 'Force the 1 that failed' }).click();
  await expect(remove.getByRole('button', { name: 'Done' })).toBeEnabled();
  expect(calls).toHaveLength(4);
  expect(calls[3].slice(0, 2)).toEqual(['two', { unregister: true, delete_workspace: false, delete_user: false, force: true }]);
  await remove.getByRole('button', { name: 'Done' }).click();

  // Cancelling running jobs is a choice of its own.
  calls.length = 0;
  await more('Remove…');
  await remove.getByText('Cancel any running job on these runners').click();
  await remove.getByRole('button', { name: 'Remove runners' }).click();
  await expect(results).toContainText('hiddenDone');
  expect(calls.map((args) => (args[1] as { force: boolean }).force)).toEqual([true, true, true]);
});

test('logs and start at boot open from the list', async ({ page }) => {
  await mockBackend(page, { RunnerLogs: () => 'Listening for Jobs' });
  await page.goto('/');
  const choose = async (item: string) => {
    await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
    await page.getByRole('menuitem', { name: item }).click();
  };
  await choose('Logs…');
  const logs = page.getByRole('dialog', { name: 'Logs of linux-build-01' });
  await expect(logs.getByText('Listening for Jobs')).toBeVisible();
  await logs.getByRole('button', { name: 'Close' }).click();
  await choose('Don’t start at boot…');
  await expect(page.getByRole('dialog', { name: 'Don’t start at boot linux-build-01' })).toBeVisible();
});

test('runners are deleted on GitHub together, after review', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, {
    DeleteRemoteRunner: (args) => { calls.push(args); return null; },
    Inventory: (args) => (fixtures.Inventory(args) as { id: number }[]).filter((item) => args[1] !== 'runners' || !calls.some((call) => call[3] === String(item.id))),
  });
  await page.goto('/');
  await openView(page, 'Runners on GitHub');
  await page.getByRole('combobox', { name: 'Repository' }).fill('lifecycle');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'List runners' }).click();
  await page.getByRole('checkbox', { name: 'Select runner-1', exact: true }).check({ force: true });
  await page.getByRole('checkbox', { name: 'Select runner-3', exact: true }).check({ force: true });
  await axe(page, 'selected GitHub runners');
  await page.setViewportSize(viewports.minimum);
  // Nothing is cut off at the right: the table is no wider than its frame.
  await expect.poll(() => page.getByRole('region', { name: 'Results' }).getByRole('table').evaluate((table) => {
    const frame = table.closest('.cds--data-table-container')!.getBoundingClientRect();
    return Math.round(table.getBoundingClientRect().right - frame.right);
  })).toBeLessThanOrEqual(0);
  await page.getByRole('button', { name: 'Delete on GitHub…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Delete 2 runners on GitHub' });
  await expect(dialog.getByText('runner-1, runner-3', { exact: true })).toBeVisible();
  expect(calls).toEqual([]);
  await dialog.getByRole('button', { name: 'Delete runners' }).click();
  await expect(dialog.getByRole('status', { name: 'Results' })).toContainText('runner-3Done');
  expect(calls.map((args) => args[3])).toEqual(['101', '103']);
  await expect(page.getByText('22 runners ·')).toBeVisible(); // the list shows it before the dialog is closed
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect(page.getByRole('button', { name: 'runner-1', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'runner-2', exact: true })).toBeVisible();
});

test('a job that starts while the bulk dialog is open is named and needs consent again', async ({ page }) => {
  let both = false;
  await page.clock.install();
  await mockBackend(page, { LocalRunners: () => ['build-a', 'build-b'].map((name) => ({ ...localRunners[0],
    record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name } },
    service: { ...localRunners[0].service, busy: both || name === 'build-a' } })) });
  await page.goto('/');
  await expect(page.getByLabel('GitHub account')).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
  await page.getByRole('checkbox', { name: 'Select all runners in the list' }).click({ force: true });
  await page.getByRole('group', { name: 'Change selected runners' }).getByRole('button', { name: 'Stop…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Stop: 2 runners' });
  const consent = dialog.getByRole('radio', { name: /Cancel any running job/ });
  await expect(dialog.getByText('build-a: running a job')).toBeVisible();
  await consent.check({ force: true });
  both = true;
  await page.clock.runFor(31_000);
  await expect(dialog.getByText('build-a, build-b: running a job')).toBeVisible();
  await expect(consent).not.toBeChecked();
});

test('an options page without a field to type in gives the focus to its button', async ({ app: page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner', exact: true }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Paste a registration token from GitHub').click();
  await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await dialog.getByRole('button', { name: 'Folders, Docker, network and limits…' }).click();
  await expect(dialog.getByRole('button', { name: 'Save options' })).toBeFocused();
});

test('the bulk menu fits inside the smallest window', async ({ app: page }) => {
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await page.getByRole('checkbox', { name: 'Select shared-runner' }).check({ force: true });
  await page.getByRole('group', { name: 'Change selected runners' }).getByRole('button', { name: 'More' }).click();
  const menu = page.getByRole('menu');
  await expect.poll(async () => (await menu.boundingBox())?.x ?? 0).toBeGreaterThan(0); // positioned after it opens
  await withinViewport(page, '[role=menu]');
  const items = menu.locator('[role=menuitem]:not([aria-disabled=true])');
  await expect(items.first()).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(items.nth(1)).toBeFocused();
});

test('runner state refreshes by itself, and a failed refresh keeps the last list', async ({ page }) => {
  let calls = 0;
  await page.clock.install();
  await mockBackend(page, { LocalRunners: () => {
    calls++;
    if (calls > 2) throw new Error('the runner journal folder is not readable');
    return calls === 1 ? localRunners : localRunners.map((runner) => ({ ...runner, service: { ...runner.service, busy: false } }));
  } });
  // The first load runs without an account, the next once the saved account is known.
  await page.goto('/');
  await expect(page.getByLabel('GitHub account')).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
  await expect(page.getByText(/^Updated /)).toBeVisible();
  await expect.poll(() => calls).toBe(2);
  await expect(page.getByRole('table', { name: 'Runners on this computer' }).getByText('Running a job')).toHaveCount(0);
  await page.clock.runFor(29_000);
  expect(calls).toBe(2);
  await page.clock.runFor(2_000);
  await expect.poll(() => calls).toBe(3);
  await expect(page.getByText('the runner journal folder is not readable')).toBeVisible();
  await expect(page.getByRole('button', { name: 'linux-build-01', exact: true })).toBeVisible();
});

test('the list shows the result of a change by itself, also when the change fails or takes effect later', async ({ page }) => {
  let reads = -1; // since the change
  await mockBackend(page, {
    ControlRunner: () => { reads = 0; throw new Error('the service manager gave no answer'); },
    LocalRunners: () => reads >= 0 && ++reads > 1 ? localRunners.map((runner) => ({ ...runner, service: { ...runner.service, running: false, busy: false } })) : localRunners,
  });
  await page.goto('/');
  await openView(page, 'Runners');
  const row = page.locator('tr', { hasText: 'linux-build-01' }).first(); // the second is in the list of users
  await expect(row).toContainText('Running a job');
  await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Stop…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Stop linux-build-01' });
  await dialog.getByText('Cancel the running job and continue').click();
  await dialog.getByRole('button', { name: 'Stop service' }).click();
  await expect(dialog.getByText('the service manager gave no answer')).toBeVisible();
  await expect(row).toContainText('Stopped', { timeout: 10_000 });
  await expect(dialog.getByText('the service manager gave no answer')).toBeVisible(); // the message stays
});

test('stopping a busy runner shows what it changes and needs consent to cancel the job', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { ControlRunner: (args) => { calls.push(args); return null; } });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Stop…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Stop linux-build-01' });
  await expect(dialog.getByText('Stop the service now; start-at-boot stays as it is')).toBeVisible();
  await expect(dialog.getByText('A job is running', { exact: true })).toBeVisible();
  const stop = dialog.getByRole('button', { name: 'Stop service' });
  await expect(dialog.getByRole('radio', { name: 'Wait until the job finishes, then go ahead' })).toBeChecked(); // never cancels by itself
  expect(calls).toEqual([]);
  await dialog.getByText('Cancel the running job and continue').click();
  await axe(page, 'stop dialog');
  await stop.click();
  await expect.poll(() => calls).toEqual([['linux-build-01', 'stop', true]]);
  await expect(page.getByRole('status')).toHaveText('Stopped: linux-build-01');
});

test('not starting at boot is its own action and leaves the running service alone', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { ControlRunner: (args) => { calls.push(args); return null; } });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('button', { name: 'Don’t start at boot…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Don’t start at boot linux-build-01' });
  await expect(dialog.getByText('the service keeps running until stopped')).toBeVisible();
  await expect(dialog.getByText('A job is running', { exact: true })).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Don’t start at boot' }).click();
  await expect.poll(() => calls).toEqual([['linux-build-01', 'disable', false]]);
});

test('runner details show access and lifecycle in one place', async ({ app: page }) => {
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  const dialog = page.getByRole('main');
  await expect(page.getByRole('heading', { level: 1, name: 'linux-build-01' })).toBeFocused();
  await expect(dialog.getByText('runner ID 7')).toBeVisible();
  await expect(dialog.getByText('Restricted: no login, SSH, SFTP or sudo')).toBeVisible();
  await expect(dialog.getByText('Not in force', { exact: true })).toBeVisible();
  await dialog.getByRole('tab', { name: 'Settings' }).click();
  expect(await layoutProblems(page, 'light')).toEqual([]);
  await axe(page, 'runner details');
  await dialog.getByRole('button', { name: 'Remove from this computer…' }).click();
  const remove = page.getByRole('dialog', { name: 'Remove linux-build-01' });
  await remove.getByRole('button', { name: 'Remove runner' }).click();
  await remove.getByRole('button', { name: 'Done' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
});

test('a runner page has its own address, history entry and logs on request', async ({ page }) => {
  let reads = 0;
  await mockBackend(page, {
    RunnerLogs: () => { reads++; return 'listening for jobs'; },
    RunnerJobs: () => [{ id: 1, name: 'build', workflow_name: 'CI', status: 'completed', conclusion: 'timed_out', head_branch: 'main', started_at: '2026-12-05T10:00:00Z', completed_at: '2026-12-05T10:02:05Z', html_url: 'https://github.com/octo/app/actions/runs/1/job/1' }],
  });
  await page.goto('/#local/linux-build-01');
  await expect(page.getByRole('heading', { level: 1, name: 'linux-build-01' })).toBeVisible();
  await page.getByRole('tab', { name: 'Logs' }).click();
  await expect(page.getByText('Reading logs asks for administrator authorization.')).toBeVisible();
  expect(reads).toBe(0);
  await page.getByRole('button', { name: 'Read logs' }).click();
  await expect(page.getByText('listening for jobs')).toBeVisible();
  await page.getByRole('tab', { name: 'Jobs' }).click();
  await expect(page.getByRole('table', { name: 'Recent jobs' })).toContainText('CI · buildmaintimed out');
  await expect(page.getByRole('table', { name: 'Recent jobs' })).toContainText('Took 2 min 5 s');
  await expect(page.getByRole('button', { name: 'CI · build' })).toBeVisible();
  await page.getByRole('link', { name: 'Runners', exact: true }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
  await page.goBack();
  await expect(page.getByRole('heading', { level: 1, name: 'linux-build-01' })).toBeVisible();
  await page.goto('/#local/gone');
  await page.getByRole('button', { name: 'Show all runners' }).click();
  await expect(page.getByRole('table', { name: 'Runners on this computer' })).toBeVisible();
});

test('a runner registered on an Enterprise host is flagged and can only be removed locally', async ({ page }) => {
  const removals: unknown[][] = [];
  await mockBackend(page, { LocalRunners: () => [...localRunners, legacyRunner], RemoveRunner: (args) => { removals.push(args); return { steps: [] }; } });
  await page.goto('/');
  const row = page.getByRole('table', { name: 'Runners on this computer' }).getByRole('row', { name: /ghes-runner/ });
  await expect(row.getByText('Needs attention')).toBeVisible();
  await expect(row.getByText(/never contacts that host/)).toBeVisible();
  await row.getByRole('button', { name: 'Actions' }).click();
  await expect(page.getByRole('menuitem', { name: 'Edit labels' })).toBeDisabled();
  await page.getByRole('menuitem', { name: 'Remove…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Remove ghes-runner' });
  const unregister = dialog.getByRole('checkbox', { name: 'Also remove it from GitHub' });
  await expect(unregister).toBeDisabled();
  await expect(unregister).not.toBeChecked();
  await expect(dialog.getByText(/delete it on that host’s runner settings page/)).toBeVisible();
  await dialog.getByRole('button', { name: 'Remove runner' }).click();
  await expect.poll(() => removals.length).toBe(1);
  expect(removals[0].slice(1, 4)).toEqual([{ unregister: false, delete_workspace: false, delete_user: false, force: false }, '', '']);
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
    await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
    await expect(dialog.getByLabel('Runner name')).toBeVisible();
    await axe(page, 'target step');
    await dialog.getByRole('button', { name: 'Next' }).click();
    await dialog.getByRole('button', { name: 'User and work folder…' }).click();
    await expect(dialog.getByText('A new dedicated user (recommended)')).toBeVisible();
    await axe(page, 'user options');
    await dialog.getByRole('button', { name: 'Save options' }).click();
    await dialog.getByRole('button', { name: 'Folders, Docker, network and limits…' }).click();
    await dialog.getByRole('button', { name: 'Add folder' }).click();
    await expect(dialog.getByLabel('Folder 1')).toBeVisible();
    await axe(page, 'access options');
    await dialog.getByRole('button', { name: 'Save options' }).click();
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

test('an account that loads after Add runner opened is the one used, so Next works', async ({ page }) => {
  let calls = 0;
  await mockBackend(page, {
    LocalRunners: () => [],
    Accounts: async (args) => (calls++ === 0 ? (await new Promise((done) => setTimeout(done, 1500)), fixtures.Accounts(args)) : fixtures.Accounts(args)),
  });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('button', { name: 'Add runner' }).first().click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Use a saved account', { exact: true }).click();
  await dialog.getByLabel('Repository or organization URL').fill('https://github.com/soykot360/Github-Runner-Manager');
  await expect(dialog.getByLabel('Account', { exact: true })).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
  await expect(dialog.getByRole('button', { name: 'Next' })).toBeEnabled();
});

test('the account path preselects the default account and finds targets', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('button', { name: 'Add runner' }).first().click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByLabel('Account', { exact: true })).toHaveValue('0a1b2c3d-0000-4000-8000-000000000001');
  await dialog.getByRole('combobox', { name: 'Choose a repository or organization' }).fill('Github-Runner');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(dialog.getByLabel('Repository or organization URL')).toHaveValue('https://github.com/soykot360/Github-Runner-Manager');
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
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Add runner with a token' }).first().click();
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('radio', { name: /Paste a registration token/ })).toBeChecked();
  await expect(dialog.getByRole('radio', { name: 'Use a saved account' })).toBeDisabled();
});

test('the onboarding request opens Add runner once, not on every later visit to Runners', async ({ page }) => {
  await mockBackend(page, { Accounts: () => [], LocalRunners: () => [] });
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Add runner with a token' }).first().click();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await openView(page, 'Accounts');
  await openView(page, 'Runners');
  await expect(page.getByRole('heading', { level: 1, name: 'Runners' })).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('a runner on GitHub can move groups and be deleted when its computer is gone', async ({ page }) => {
  const calls: string[] = [];
  await mockBackend(page, {
    SetRunnerGroup: (args) => { calls.push('group ' + args.join(' ')); return null; },
    DeleteRemoteRunner: (args) => { calls.push('delete ' + args.join(' ')); return null; },
  });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await openView(page, 'Runners on GitHub');
  await page.getByLabel('Scope').selectOption('org');
  await page.getByRole('combobox', { name: 'Organization' }).fill('organization-29');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'List runners' }).click();
  await page.getByRole('button', { name: /macos-arm64-build-runner/ }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Move to runner group').selectOption({ label: 'Production deployment runners' });
  await dialog.getByRole('button', { name: 'Move', exact: true }).click();
  await expect(dialog.getByText('Moved to Production deployment runners')).toBeVisible();
  await dialog.getByRole('button', { name: 'Delete on GitHub…' }).click();
  await expect(dialog.getByText(/runner ID 100\) from organization organization-29 on GitHub\?/)).toBeVisible();
  await axe(page, 'remote runner dialog');
  await withinViewport(page, '.cds--modal.is-visible .cds--modal-container');
  await dialog.getByRole('button', { name: 'Delete runner' }).click();
  await expect(dialog).toBeHidden();
  expect(calls).toEqual([
    'group 0a1b2c3d-0000-4000-8000-000000000001 org organization-29 2 100 true',
    'delete 0a1b2c3d-0000-4000-8000-000000000001 org organization-29 100',
  ]);
});

test('repairing a busy runner asks first', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { RepairRunner: (args) => { calls.push(args); return { steps: [] }; } });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Repair…' }).click();
  const confirm = page.getByRole('dialog', { name: 'Repair linux-build-01' });
  await expect(confirm.getByText(/Going ahead now cancels a running job/)).toBeVisible();
  expect(calls).toEqual([]);
  await confirm.getByText('Cancel the running job and continue').click();
  await confirm.getByRole('button', { name: 'Repair runner' }).click();
  await expect.poll(() => calls).toEqual([['linux-build-01', true]]);
});

test('a new runner defaults to the restricted profile without rootful Docker', async ({ page }) => {
  const previews: unknown[][] = [];
  await mockBackend(page, { PreviewRunner: (args) => { previews.push(args); return { supported: true, dependencies: [], docker: { rootless: true }, review: [{ title: 'Runner', detail: 'ok' }] }; } });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('button', { name: 'Add runner' }).first().click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Paste a registration token from GitHub').click();
  await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await dialog.getByRole('button', { name: 'User and work folder…' }).click();
  await expect(dialog.getByRole('radio', { name: /Restricted service user/ })).toBeChecked();
  await expect(dialog.getByText(/Inbound: the runner user can’t sign in/)).toBeVisible();
  // A new dedicated user with the restricted profile gets the default work folder without being asked.
  await expect(dialog.getByLabel('Work folder (optional)')).toHaveCount(0);
  await expect(dialog.getByText(/^Work folder: .*\/work\//)).toBeVisible();
  await dialog.getByText(/^Standard: no SSH denial/).click();
  await expect(dialog.getByLabel('Work folder (optional)')).toBeVisible();
  await dialog.getByText(/^Restricted service user/).click();
  await expect(dialog.getByLabel('Work folder (optional)')).toHaveCount(0);
  await dialog.getByText(/^An existing user/).click();
  // A folder the user typed stays editable after switching back to the defaults, even when cleared.
  const folder = dialog.getByLabel('Work folder (optional)');
  await folder.fill('/srv/ci');
  await dialog.getByText('A new dedicated user (recommended)').click();
  await expect(folder).toHaveValue('/srv/ci');
  await folder.fill('');
  await expect(folder).toBeVisible();
  await dialog.getByRole('button', { name: 'Save options' }).click();
  await dialog.getByRole('button', { name: 'Folders, Docker, network and limits…' }).click();
  const docker = dialog.getByLabel('Docker for jobs');
  await expect(docker.locator('option[value="rootful"]')).toBeDisabled();
  await docker.selectOption('rootless');
  await dialog.getByLabel('Outbound network').selectOption('web');
  await expect(dialog.getByText(/Destinations aren’t filtered/)).toBeVisible();
  await axe(page, 'restricted access options');
  const before = previews.length;
  await dialog.getByRole('button', { name: 'Save options' }).click();
  await expect.poll(() => previews.length).toBe(before + 1);
  expect(previews.at(-1)![0]).toMatchObject({ profile: 'restricted', docker: true, docker_rootful: false, outbound: 'web' });
});

test('removal shows what it changes and keeps a shared user', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove…' }).click();
  const plan = page.getByRole('dialog').getByRole('definition').filter({ hasText: 'other runners use it (linux-build-02)' });
  await expect(plan).toBeVisible();
});

test('removing with a pasted removal token can be finished with Done', async ({ page }) => {
  const removals: unknown[][] = [];
  await mockBackend(page, {
    Accounts: () => [],
    LocalRunners: () => [{ ...localRunners[0], service: { ...localRunners[0].service, busy: false } }],
    RemoveRunner: (args) => { removals.push(args); return { steps: [] }; },
  });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove…' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Removal token', { exact: true }).fill('AAAAABBBBBCCCCCDDDDDEEEEEFFFF');
  await dialog.getByRole('button', { name: 'Remove runner' }).click();
  await expect(dialog.getByText('Removed.')).toBeVisible();
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  expect(removals[0][3]).toBe('AAAAABBBBBCCCCCDDDDDEEEEEFFFF');
});

test('a failed removal has no accessibility violations', async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 480 }); // too low for the whole dialog
  await mockBackend(page, { RemoveRunner: () => { throw new Error('remove: folder access: setfacl failed'); } });
  await page.goto('/');
  await page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove…' }).click();
  await page.getByRole('button', { name: 'Remove runner' }).click();
  await expect(page.getByRole('button', { name: 'Force removal' })).toBeVisible();
  await expect(page.getByText('Removal didn’t finish')).toBeInViewport({ ratio: 1 }); // the dialog scrolls to it
  await axe(page, 'failed removal');
});

test('a removal that fails can be forced and says what it left behind', async ({ page }) => {
  const removals: unknown[][] = [];
  await mockBackend(page, { RemoveRunner: (args) => {
    removals.push(args);
    if (!(args[1] as { force: boolean }).force) throw new Error('remove: folder access: setfacl failed');
    return { steps: [], left: ['folder access: setfacl failed'] };
  } });
  await page.goto('/');
  await page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Remove…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Remove shared-runner' });
  await expect(dialog.getByRole('checkbox', { name: 'Force: cancel a running job and go on if a step fails' })).not.toBeChecked();
  await dialog.getByRole('button', { name: 'Remove runner' }).click();
  await expect(dialog.getByText('remove: folder access: setfacl failed')).toBeVisible();
  await dialog.getByRole('button', { name: 'Force removal' }).click();
  // The pressed button is gone. No axe scan before this: it closes a page of its own, after which WebKit twice focused Close in CI.
  await expect.poll(() => dialog.evaluate((element) => element === document.activeElement)).toBe(true);
  await expect(dialog.getByText('Left behind')).toBeVisible();
  await expect(dialog.getByText('folder access: setfacl failed')).toBeVisible();
  await dialog.getByRole('button', { name: 'Done' }).click();
  expect(removals.map((args) => (args[1] as { force: boolean }).force)).toEqual([false, true]);
});

test('a removed runner that kept its work folder says so and can be cleared', async ({ page }) => {
  const kept = 'Removed; kept its work folder /work/linux-build-01. Remove it again to delete that or to clear this entry, or set it up again';
  await mockBackend(page, { LocalRunners: () => [{ ...localRunners[0], github: undefined, problem: kept, service: { installed: false, running: false, start_at_boot: false, busy: false },
    record: { ...localRunners[0].record, registered: false, installed: false, steps: [{ name: 'remove: runner files', status: 'done' }, { name: 'remove: workspace', status: 'skipped' }] } }] });
  await page.goto('/');
  const row = page.getByRole('row', { name: /linux-build-01/ });
  await expect(row.getByText('Removed', { exact: true })).toBeVisible();
  await expect(row.getByText(/kept its work folder/)).toBeVisible();
  await expect(row.getByText('Not set up')).toHaveCount(0);
});

test('a runner with a damaged record can only be removed', async ({ page }) => {
  const removals: unknown[][] = [];
  const broken = { record: { request: { target: { host: '', scope: '', name: '' }, name: 'broken', user: '', create_user: false, start_at_boot: false }, owner_uid: 0, user_created: false,
    workspace_created: false, registered: false, installed: false, steps: null, updated: '0001-01-01T00:00:00Z' }, service: { installed: false, running: false, start_at_boot: false, busy: false },
  problem: 'runner dependencies unknown: the journal of broken cannot be read' };
  await mockBackend(page, { LocalRunners: () => [...localRunners, broken], RemoveRunner: (args) => { removals.push(args); return { steps: [], left: ['its user stays'] }; } });
  await page.goto('/');
  const row = page.getByRole('row', { name: /broken/ });
  await expect(row.getByText('Record damaged')).toBeVisible();
  await expect(row.getByRole('button', { name: 'Finish setup…' })).toHaveCount(0);
  await page.getByRole('button', { name: 'broken', exact: true }).click();
  await page.getByRole('button', { name: 'Remove from this computer…' }).click();
  await page.getByRole('dialog', { name: 'Remove broken' }).getByRole('button', { name: 'Remove runner' }).click();
  await expect(page.getByText('its user stays')).toBeVisible();
  expect(removals[0].slice(0, 2)).toEqual(['broken', { unregister: false, delete_workspace: false, delete_user: false, force: true }]);
});

test('a runner gets a new name from its page, and a busy one needs consent', async ({ page }) => {
  const renames: unknown[][] = [];
  let all = localRunners;
  await mockBackend(page, {
    LocalRunners: () => all,
    PlanRunnerRename: ([, to]) => { if (to === 'shared-runner') throw new Error('a runner named shared-runner is already managed here'); return [{ title: 'Service', detail: 'is replaced' }]; },
    RenameRunner: (args) => { renames.push(args); all = all.map((item) => item.record.request.name === args[0] ? { ...item, record: { ...item.record, request: { ...item.record.request, name: String(args[1]) } } } : item); return { steps: [] }; },
  });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('button', { name: 'Rename…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Rename linux-build-01' });
  await expect(dialog.getByLabel('New name')).toHaveValue('linux-build-01');
  await expect(dialog.getByRole('button', { name: 'Review' })).toBeDisabled(); // nothing changed yet
  await dialog.getByLabel('New name').fill('shared-runner');
  await dialog.getByRole('button', { name: 'Review' }).click();
  await expect(dialog.getByText('is already managed here')).toBeVisible();
  await dialog.getByLabel('New name').fill('web');
  await dialog.getByRole('button', { name: 'Review' }).click();
  await axe(page, 'rename');
  await expect(dialog.getByRole('button', { name: 'Rename runner' })).toBeDisabled();
  await dialog.getByText('Force: cancel a running job').click();
  await dialog.getByRole('button', { name: 'Rename runner' }).click();
  await expect(page.getByText('Renamed linux-build-01 to web.')).toBeVisible();
  await expect(page.getByRole('heading', { level: 1, name: 'web' })).toBeVisible();
  expect(renames).toEqual([['linux-build-01', 'web', '0a1b2c3d-0000-4000-8000-000000000001', '', '', true]]);
});

test('a rename that stops after the files moved opens the runner under its new name', async ({ page }) => {
  let all = localRunners;
  await mockBackend(page, { LocalRunners: () => all, RenameRunner: ([from, to]) => {
    all = all.map((item) => item.record.request.name === from ? { ...item, github: undefined, problem: 'Setup did not finish. Retry or remove it', record: { ...item.record, registered: false, steps: null as never, request: { ...item.record.request, name: String(to) } } } : item);
    throw new Error(`${from} is now named ${to}, but its setup did not finish: the token was refused`);
  } });
  await page.goto('/#local/shared-runner');
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('button', { name: 'Rename…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Rename shared-runner' });
  await dialog.getByLabel('New name').fill('web');
  await dialog.getByRole('button', { name: 'Review' }).click();
  await dialog.getByRole('button', { name: 'Rename runner' }).click();
  await expect(dialog.getByText('the token was refused')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Rename runner' })).toHaveCount(0);
  await dialog.locator('.cds--modal-footer').getByRole('button', { name: 'Close' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'web' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Finish setup…' })).toBeVisible();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await expect(page.getByRole('heading', { name: 'Maintenance' })).toBeVisible();
});

test('renaming without an account takes both tokens from GitHub', async ({ page }) => {
  const renames: unknown[][] = [];
  await mockBackend(page, { Accounts: () => [], RenameRunner: (args) => { renames.push(args); return { steps: [] }; },
    LocalRunners: () => [{ ...localRunners[0], service: { ...localRunners[0].service, busy: false } }] });
  await page.goto('/');
  await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Rename…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Rename linux-build-01' });
  await dialog.getByLabel('New name').fill('web');
  await dialog.getByRole('button', { name: 'Review' }).click();
  await dialog.getByLabel('Registration token').fill('REG');
  await expect(dialog.getByRole('button', { name: 'Rename runner' })).toBeDisabled();
  await dialog.getByLabel('Removal token').fill('RM');
  await dialog.getByRole('button', { name: 'Rename runner' }).click();
  await expect.poll(() => renames.length).toBe(1);
  expect(renames[0]).toEqual(['linux-build-01', 'web', '', 'REG', 'RM', false]);
});

test('changing the runner version reviews the release, needs consent on a busy runner, and offers rollback', async ({ page }) => {
  const plans: unknown[][] = [];
  const updates: unknown[][] = [];
  await mockBackend(page, {
    PlanRunnerUpdate: (args) => { plans.push(args); return [{ title: 'Runner version', detail: '2.338.2 → 2.340.0' }, { title: 'Service', detail: 'Stopped, switched and started again', risk: 'Forcing cancels a running job' }]; },
    UpdateRunner: (args) => { updates.push(args); return { steps: [] }; },
    LocalRunners: () => localRunners.map((r, i) => i === 0 ? { ...r, record: { ...r.record, runner_version: '2.338.2', previous_runner_version: '2.337.0' } } : r),
  });
  await page.goto('/');
  await openView(page, 'Runners');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('button', { name: 'Change runner version…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Change the runner version of linux-build-01' });
  const apply = dialog.getByRole('button', { name: 'Switch version' });
  await expect(apply).toBeDisabled();
  await dialog.getByRole('button', { name: 'Review' }).click();
  await expect(dialog.getByText('2.338.2 → 2.340.0')).toBeVisible();
  expect(plans).toEqual([['linux-build-01', 'latest', false]]);
  await expect(dialog.getByRole('radio', { name: /Wait until the job finishes/ })).toBeChecked(); // the runner is busy
  await dialog.getByText(/Cancel it and switch now/).click();
  await axe(page, 'version dialog');
  await apply.click();
  await expect.poll(() => updates).toEqual([['linux-build-01', 'latest', false, true]]);

  await page.getByRole('button', { name: 'Roll back to 2.337.0…' }).click();
  const back = page.getByRole('dialog', { name: 'Roll back linux-build-01' });
  await expect(back.getByText('2.338.2 → 2.340.0')).toBeVisible();
  expect(plans.at(-1)).toEqual(['linux-build-01', 'latest', true]);
});

test('an outdated runner offers its update in the list, on its page and in bulk', async ({ page }) => {
  const plans: unknown[][] = [];
  const updates: unknown[][] = [];
  const at = (name: string, saved?: string, reported?: string) => ({ ...localRunners[0], service: { ...localRunners[0].service, busy: false },
    record: { ...localRunners[0].record, runner_version: saved, request: { ...localRunners[0].record.request, name } }, github: { ...localRunners[0].github, version: reported } });
  await mockBackend(page, {
    RunnerDefaults: () => ({ ...(fixtures.RunnerDefaults([]) as object), runner_version: '2.339.10' }),
    LocalRunners: () => [at('old', updates.length ? '2.339.10' : '2.339.9'), at('self-updated', '2.338.2', '2.339.10'), at('ahead', '2.340.0'), at('unknown')],
    PlanRunnerUpdate: (args) => { plans.push(args); if (plans.length === 1) throw new Error('offline'); return [{ title: 'Runner version', detail: '2.339.9 → 2.339.10' }]; },
    UpdateRunner: (args) => { updates.push(args); return { steps: [] }; },
  });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await expect(page.getByText('Update available: 2.339.10')).toHaveCount(1);
  await axe(page, 'outdated runner');
  const row = page.getByRole('group', { name: 'Actions for old' });
  await row.getByRole('button', { name: 'Update…' }).scrollIntoViewIfNeeded();
  await withinViewport(page, '[aria-label="Actions for old"] button'); // not cut off at the right
  expect(await layoutProblems(page, 'light')).toEqual([]);
  await row.getByRole('button', { name: 'Update…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Update old to 2.339.10' });
  const apply = dialog.getByRole('button', { name: 'Update runner', exact: true });
  await expect(dialog.getByText('offline')).toBeVisible();
  await expect(apply).toBeDisabled();
  await dialog.getByRole('button', { name: 'Try again' }).click();
  await expect(dialog.getByText('2.339.9 → 2.339.10')).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();

  await page.getByRole('checkbox', { name: 'Select old' }).check({ force: true });
  await page.getByRole('checkbox', { name: 'Select ahead' }).check({ force: true });
  await page.getByRole('group', { name: 'Change selected runners' }).getByRole('button', { name: 'Update runner…' }).click();
  const bulk = page.getByRole('dialog', { name: 'Update runner: 1 runner' });
  await expect(bulk.getByText('Installs runner version 2.339.10.')).toBeVisible();
  await expect(bulk.getByText('they have a newer version: ahead.')).toBeVisible();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  // Update all needs no selection and takes only the runners that are behind.
  await page.getByRole('button', { name: 'Update all (1)…' }).click();
  await expect(bulk.getByText('old', { exact: true })).toBeVisible();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();

  await page.getByRole('button', { name: 'old', exact: true }).click();
  await expect(page.getByText('Update available: 2.339.10')).toBeVisible();
  await page.getByRole('button', { name: 'Update runner…' }).click();
  await apply.click();
  await expect(page.getByText('Updated: old')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Update runner…' })).toHaveCount(0);
  expect(updates).toEqual([['old', '2.339.10', false, false]]);
});

test('a failed check still reaches the options, and an unsupported setup cannot start', async ({ page }) => {
  let answer: () => unknown = () => { throw new Error('user ghr-build-host exists'); };
  await mockBackend(page, { PreviewRunner: () => answer() });
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner', exact: true }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await expect(dialog.getByText('user ghr-build-host exists')).toBeVisible();
  const apply = dialog.getByRole('button', { name: 'Set up runner' });
  await expect(apply).toBeDisabled();
  const focusInDialog = () => expect.poll(() => page.evaluate(() => Boolean(document.activeElement?.closest('[role=dialog]')))).toBe(true);
  await dialog.getByRole('button', { name: 'Check again' }).focus();
  await page.keyboard.press('Enter');
  const userOptions = dialog.getByRole('button', { name: 'User and work folder…' });
  await expect(userOptions).toBeEnabled(); // the options are off while it checks
  await focusInDialog();
  await userOptions.focus();
  await page.keyboard.press('Enter');
  await focusInDialog();
  await dialog.getByLabel('New user name').fill('ghr-other');
  answer = () => ({ supported: false, reason: 'no systemd here', review: [] });
  await dialog.getByRole('button', { name: 'Save options' }).click();
  await expect(dialog.getByText('no systemd here')).toBeVisible();
  await expect(apply).toBeDisabled();
  answer = () => ({ supported: true, review: [{ title: 'User', detail: 'Create ghr-other' }] });
  await dialog.getByRole('button', { name: 'Labels and startup…' }).click();
  await dialog.getByRole('button', { name: 'Save options' }).click();
  await expect(apply).toBeEnabled();
});

test('token add stays account-free even with saved accounts', async ({ page }) => {
  await mockBackend(page, { LocalRunners: () => [] });
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner with a token' }).click();
  await expect(page.getByRole('radio', { name: /Paste a registration token/ })).toBeChecked();
});

test('GitHub runners offers Add runner and retains the active account', async ({ app: page }) => {
  await page.goto('/');
  const active = '0a1b2c3d-0000-4000-8000-000000000002';
  await page.getByLabel('GitHub account', { exact: true }).selectOption(active);
  await openView(page, 'Runners on GitHub');
  await page.getByRole('button', { name: 'Add runner', exact: true }).click();
  await expect(page.getByRole('dialog').getByLabel('Account', { exact: true })).toHaveValue(active);
});

test('a just-in-time runner can’t continue with a pasted token', async ({ page }) => {
  const jit = { ...localRunners[1], record: { ...localRunners[1].record, request: { ...localRunners[1].record.request, jit: true, start_at_boot: false } } };
  await mockBackend(page, { Accounts: () => [], LocalRunners: () => [jit] });
  await page.goto('/');
  await page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Finish setup…' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByText('This is a just-in-time runner')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Next' })).toBeDisabled();
});

test('a runner whose setup did not finish offers Finish setup in its row', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Runners');
  await expect(page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Finish setup…' })).toHaveCount(0);
  await expect(page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Actions' })).toHaveAccessibleDescription('shared-runner');
  await page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Finish setup…' }).click();
  await expect(page.getByRole('dialog')).toBeVisible();
});

test('the first run offers one primary Add runner action', async ({ page }) => {
  await mockBackend(page, { LocalRunners: () => [] });
  await page.goto('/');
  await expect(page.getByText('No runners on this computer yet')).toBeVisible();
  await expect(page.getByRole('main').getByRole('button', { name: /^Add runner/ })).toHaveCount(1);
});

test('Add runner with a saved account focuses the first field, not the URL below the pickers', async ({ app: page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner', exact: true }).click();
  await expect(page.getByRole('dialog').getByRole('radio', { name: 'Use a saved account' })).toBeFocused();
});

test('a cleared or changed target leaves nothing of the earlier one in Add runner', async ({ page }) => {
  await mockBackend(page, { Inventory: ([, kind]) => kind === 'repositories' ? [{ full_name: 'octo/web', private: false }]
    : kind === 'organizations' ? [{ login: 'octo' }, { login: 'other' }] : [] });
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner' }).first().click();
  const dialog = page.getByRole('dialog');
  const picker = dialog.getByRole('combobox', { name: 'Choose a repository or organization' });
  const url = dialog.getByRole('textbox', { name: 'Repository or organization URL' });
  await expect(url).toHaveAttribute('autocomplete', 'off');
  const pick = async () => {
    await picker.fill('web');
    await page.getByRole('option', { name: /octo\/web/ }).click();
    await expect(url).toHaveValue('https://github.com/octo/web');
  };
  await pick();
  await dialog.getByRole('button', { name: 'Clear selected item' }).click();
  await expect(url).toHaveValue('');
  await pick();
  await picker.fill('');
  await url.focus(); // the open list covers it
  await expect(picker).toHaveValue('');
  await expect(url).toHaveValue('');
  // Typing a target of one's own over a picked one keeps what was typed.
  await pick();
  await url.fill('https://github.com/octo');
  await expect(url).toHaveValue('https://github.com/octo');
  await url.fill('https://github.com/someone/else');
  await expect(picker).toHaveValue('');
  await expect(url).toHaveValue('https://github.com/someone/else');

  const group = dialog.getByRole('combobox', { name: 'Runner group' });
  const openRunnerOptions = async (target: string) => {
    await url.fill(target);
    await dialog.getByRole('button', { name: 'Next' }).click();
    await dialog.getByRole('group', { name: 'Options' }).getByRole('button').first().click();
  };
  await openRunnerOptions('https://github.com/octo');
  await group.selectOption('Production deployment runners');
  await dialog.getByRole('button', { name: 'Save options' }).click();
  await dialog.getByRole('button', { name: 'Back' }).click();
  await openRunnerOptions('https://github.com/other');
  await expect(group).toHaveValue('');
});

test('Escape closes the repository list first, and empties a closed one', async ({ page }) => {
  await mockBackend(page);
  await page.goto('/');
  await openView(page, 'Runners on GitHub');
  const picker = page.getByRole('combobox', { name: 'Repository' });
  await picker.click();
  await page.getByRole('option', { name: /org-0\/service-0000/ }).click();
  await expect(page.getByRole('button', { name: 'List runners' })).toBeEnabled();
  await picker.press('ArrowDown');
  await expect(page.getByRole('listbox')).toBeVisible();
  await picker.press('Escape');
  await expect(page.getByRole('listbox')).toHaveCount(0);
  await expect(picker).toHaveValue('org-0/service-0000');
  await picker.press('Escape');
  await expect(picker).toHaveValue('');
  await expect(page.getByRole('button', { name: 'List runners' })).toBeDisabled();
});

test('Back leaves an option page without its changes, and the name starts as a label', async ({ page }) => {
  const previews: { labels: string[]; name: string }[] = [];
  await mockBackend(page, { PreviewRunner: ([request]) => { previews.push(request as never); return { supported: true, review: [{ title: 'Runner', detail: 'ok' }] }; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'Add runner', exact: true }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Paste a registration token from GitHub').click();
  await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
  await dialog.getByLabel('Runner name').fill('web-1');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await expect.poll(() => previews.at(-1)?.labels).toEqual(['web-1']);
  for (const option of ['Labels and startup…', 'User and work folder…', 'Folders, Docker, network and limits…']) {
    await dialog.getByRole('button', { name: option }).click();
    await dialog.getByRole('button', { name: 'Back' }).click();
    await expect(dialog.getByRole('button', { name: option })).toBeVisible();
  }
  const labels = dialog.getByLabel('Extra labels (optional)');
  await dialog.getByRole('button', { name: 'Labels and startup…' }).click();
  await labels.fill('gone');
  await dialog.getByRole('button', { name: 'Back' }).click();
  expect(previews).toHaveLength(1);
  // The label follows the name until it is typed.
  await dialog.getByRole('button', { name: 'Back' }).click();
  await dialog.getByLabel('Runner name').fill('web-2');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await expect.poll(() => previews.at(-1)?.labels).toEqual(['web-2']);
  await dialog.getByRole('button', { name: 'Labels and startup…' }).click();
  await labels.fill('gpu');
  await dialog.getByRole('button', { name: 'Save options' }).click();
  await expect.poll(() => previews.at(-1)?.labels).toEqual(['gpu']);
});

test('a new runner can join a user that already runs others', async ({ page }) => {
  const previews: unknown[] = [];
  const copy = (name: string, change = {}) => ({ ...localRunners[1], record: { ...localRunners[1].record, request: { ...localRunners[1].record.request, name, ...change } } });
  await mockBackend(page, {
    LocalRunners: () => [...localRunners, copy('ci-1'), copy('ci-2'), copy('ci-3'), copy('open', { user: 'ghr-open', profile: 'standard' })],
    PreviewRunner: ([request]) => { previews.push(request); return { supported: true, review: [{ title: 'Runner', detail: 'ok' }] }; },
  });
  await page.goto('/');
  const users = page.getByRole('table', { name: 'Users on this computer' });
  await expect(users.getByRole('row', { name: /^builder/ })).toContainText('ci-1 to ci-3 (3)');
  await page.getByRole('button', { name: 'Add runner', exact: true }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Paste a registration token from GitHub').click();
  await dialog.getByLabel('Repository or organization URL').fill('https://github.com/octo/app');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await dialog.getByRole('button', { name: 'User and work folder…' }).click();
  const builder = dialog.getByRole('radio', { name: 'builder' });
  await expect(builder).toHaveAccessibleDescription('Runs ci-1 to ci-3 (3), shared-runner');
  await expect(dialog.getByRole('radio', { name: 'ghr-open' })).toBeDisabled();
  await expect(dialog.getByText('Can’t be shared: it has the Standard profile')).toBeVisible();
  await dialog.getByText('builder', { exact: true }).click();
  await expect(builder).toBeChecked();
  await axe(page, 'user list');
  await dialog.getByRole('button', { name: 'Save options' }).click();
  await expect.poll(() => previews.at(-1)).toMatchObject({ user: 'builder', create_user: false });
});

test('a runner moves to another user after a review, with a way back', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { WhenIdle: ([, method, args]) => { calls.push([method, args]); return { steps: [] }; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('region', { name: 'User and files' }).getByRole('button', { name: 'Change user…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Change the user of linux-build-01' });
  await dialog.getByText('builder', { exact: true }).click();
  await axe(page, 'change user');
  await dialog.getByRole('button', { name: 'Next' }).click();
  await expect(dialog.getByText('Use builder')).toBeVisible();
  await dialog.getByRole('button', { name: 'Back' }).click();
  await expect(dialog.getByRole('radio', { name: 'builder' })).toBeChecked();
  await dialog.getByRole('button', { name: 'Next' }).click();
  await axe(page, 'change user review');
  await dialog.getByRole('button', { name: 'Move runner' }).click();
  await expect(page.getByText('User changed: linux-build-01')).toBeVisible();
  expect(calls).toEqual([['ChangeRunnerUser', ['linux-build-01', 'builder', false, false]]]);
});

test('every way to connect an account leads back to the list of them', async ({ app: page }) => {
  await page.goto('/');
  await openView(page, 'Accounts');
  await page.getByRole('button', { name: 'Connect GitHub account' }).click();
  for (const way of [/Sign in with GitHub in your browser/, /Use a GitHub CLI session/, /Use a personal access token/, /Use a GitHub App/]) {
    await page.getByRole('button', { name: way }).click();
    await page.getByRole('dialog').getByRole('button', { name: 'Back', exact: true }).click();
    await expect(page.getByRole('dialog', { name: 'Connect GitHub account' })).toBeVisible();
  }
});

test('every action of a runner can be reached in the smallest and in a very low window', async ({ app: page }) => {
  for (const size of [viewports.minimum, { width: 760, height: 320 }]) {
    await page.setViewportSize(size);
    await page.goto('/');
    await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
    await withinViewport(page, '.cds--menu');
    await page.getByRole('menuitem', { name: 'Remove…' }).scrollIntoViewIfNeeded();
    await expect(page.getByRole('menuitem', { name: 'Remove…' })).toBeInViewport({ ratio: 1 });
    await page.getByRole('menuitem', { name: 'Open', exact: true }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'linux-build-01' })).toBeVisible();
  }
});
