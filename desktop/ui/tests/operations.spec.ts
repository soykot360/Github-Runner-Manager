import { axe, test, expect, localRunners, mockBackend, openView, viewports } from './fixtures';

const health = {
  time: '2026-12-05T10:00:00Z', memory: { total_bytes: 16 * 2 ** 30, available_bytes: 4 * 2 ** 30 }, load_1m: 1.5, cpus: 8,
  disks: [{ path: '/opt', free_bytes: 3 * 2 ** 30, total_bytes: 100 * 2 ** 30 }], runners: localRunners,
  alerts: [{ name: 'Low disk', ok: false, detail: '3.0 GiB free at /opt' }],
};

test('health shows alerts', async ({ page }) => {
  await mockBackend(page, { HostHealth: () => health });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await expect(page.getByText('3.0 GiB free at /opt')).toBeVisible();
});

test('memory the system did not report is shown as not available, not as 0 bytes', async ({ page }) => {
  const denied = { ...health, memory: { total_bytes: 0, available_bytes: 0, unavailable: 'the system did not report memory: access denied' }, alerts: [] };
  await mockBackend(page, { HostHealth: () => denied });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await expect(page.getByText('Not available: the system did not report memory: access denied')).toBeVisible();
  await expect(page.getByText('0.0 GiB of 0.0 GiB')).toHaveCount(0);
});

test('health and the preflight on screen follow a change', async ({ page }) => {
  let installed = false;
  await mockBackend(page, {
    HostHealth: () => installed ? { ...health, alerts: [] } : health,
    Preflight: () => [{ name: 'Dependencies', ok: installed, detail: installed ? 'All present' : 'libicu is missing' }],
    RunnerDependencies: () => installed ? [] : ['libicu'],
    InstallRunnerDependencies: () => { installed = true; return 'Installed libicu.'; },
  });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await page.getByLabel('Repository or organization URL').fill('https://github.com/octo/demo');
  await page.getByRole('button', { name: 'Run preflight' }).click();
  await expect(page.getByText('libicu is missing')).toBeVisible();
  await page.getByRole('button', { name: 'Check runner libraries' }).click();
  await page.getByRole('button', { name: 'Install missing libraries…' }).click();
  await page.getByRole('dialog', { name: 'Install runner libraries?' }).getByRole('button', { name: 'Install' }).click();
  await expect(page.getByText('All present', { exact: true })).toBeVisible();
  await expect(page.getByText('No alerts')).toBeVisible();
  await expect(page.locator('.cds--inline-notification--success path').first()).toHaveAttribute('d', /M8\.7,13\.5/); // a check mark, not a warning
  await expect(page.getByText('Installed libicu.')).toBeVisible();
});

test('runner state backup asks for a confirmed passphrase and restore shows each runner', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, {
    RunnerState: (args) => {
      calls.push(args);
      return args[1] ? { path: '/tmp/s.grmstate', report: { format: 'ghrunner-state/2', restored: ['build-01'], skipped: { 'build-02': 'not installed on this computer; set it up again' }, access_policy: 'kept' } }
        : { path: '/tmp/s.grmstate', runners: 2 };
    },
  });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await page.getByRole('tab', { name: 'Backup' }).click();
  await page.getByRole('button', { name: 'Back up runner state' }).click();
  let dialog = page.getByRole('dialog', { name: 'Back up runner state' });
  await dialog.getByLabel('Backup passphrase', { exact: true }).fill('a long passphrase');
  await dialog.getByLabel('Confirm passphrase').fill('a long passphrasX');
  await expect(dialog.getByRole('button', { name: 'Choose file' })).toBeDisabled();
  await dialog.getByLabel('Confirm passphrase').fill('a long passphrase');
  await dialog.getByRole('button', { name: 'Choose file' }).click();
  await expect(page.getByText('Saved an encrypted backup of 2 runners')).toBeVisible();
  await page.getByRole('button', { name: 'Restore runner state' }).click();
  dialog = page.getByRole('dialog', { name: 'Restore runner state' });
  await dialog.getByLabel('Backup passphrase', { exact: true }).fill('a long passphrase');
  await dialog.getByRole('button', { name: 'Choose file' }).click();
  const table = page.getByRole('table', { name: 'Restore result' });
  await expect(table.getByRole('row', { name: /build-01/ })).toContainText('Restored');
  await expect(table.getByRole('row', { name: /build-02/ })).toContainText('not installed');
  expect(calls).toEqual([['a long passphrase', false], ['a long passphrase', true]]);
});

test('health and backup tabs have no accessibility violations', async ({ page }) => {
  await mockBackend(page, { HostHealth: () => health });
  await page.goto('/');
  await openView(page, 'Health and backup');
  for (const tab of ['Health', 'Adopt a runner', 'Backup']) {
    await page.getByRole('tab', { name: tab }).click();
    await axe(page, tab);
  }
});

test('reconfigure starts from the runner’s settings and sends only the change', async ({ page }) => {
  const calls: unknown[][] = [];
  let reads = 0;
  await page.clock.install();
  await mockBackend(page, { ReconfigureRunner: (args) => { calls.push(args); return null; }, LocalRunners: () => { reads++; return localRunners; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await expect(page.getByRole('checkbox', { name: 'Start when the computer starts' })).toBeChecked();
  await page.getByRole('textbox', { name: 'Custom labels (comma-separated)' }).fill('build, gpu');
  await page.clock.runFor(31_000); // the list refreshes; what was typed stays
  await expect.poll(() => reads).toBeGreaterThan(2);
  await expect(page.getByRole('textbox', { name: 'Custom labels (comma-separated)' })).toHaveValue('build, gpu');
  await page.getByRole('button', { name: 'Add folder' }).click();
  const apply = page.getByRole('button', { name: 'Save changes' });
  await expect(apply).toBeDisabled();
  await page.getByRole('textbox', { name: 'Folder 1' }).fill('/srv/data');
  await apply.click();
  await expect.poll(() => calls.length).toBe(1);
  const [want, account, force] = calls[0] as [Record<string, unknown>, string, boolean];
  expect(want).toMatchObject({ name: 'linux-build-01', user: 'ghr-linux-build-01', labels: ['build', 'gpu'], start_at_boot: true, outbound: '', folders: [{ path: '/srv/data', access: 'read' }] });
  expect([account, force]).toEqual(['0a1b2c3d-0000-4000-8000-000000000001', false]);
  await expect(page.getByText('linux-build-01 was reconfigured.')).toBeVisible();
});

test('clone without an account asks for a one-time registration token and the CLI’s user choice', async ({ page }) => {
  const added: unknown[][] = [];
  const source = localRunners[0].record.request;
  await mockBackend(page, {
    Accounts: () => [],
    CloneRunnerRequest: ([, name]) => ({ ...source, name, user: 'github', create_user: false }),
    AddRunner: (args) => { added.push(args); return { steps: [] }; },
  });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('textbox', { name: 'New runner name' }).fill('linux-build-02');
  await page.getByRole('group', { name: 'Run the clone’s jobs as' }).getByText('builder', { exact: true }).click();
  await page.getByRole('button', { name: 'Review clone' }).click();
  const dialog = page.getByRole('dialog', { name: 'Clone linux-build-01 as linux-build-02' });
  await expect(dialog.getByRole('button', { name: 'Apply' })).toBeDisabled();
  await dialog.getByLabel('Registration token').fill('  AAAATESTTOKEN  ');
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect.poll(() => added.length).toBe(1);
  const [request, account, token] = added[0] as [Record<string, unknown>, string, string];
  expect(request).toMatchObject({ name: 'linux-build-02', user: 'builder', create_user: false });
  expect([account, token]).toEqual(['', 'AAAATESTTOKEN']);
});

test('the number of jobs at the same time adds numbered copies, renames the runner and removes the copies again', async ({ page }) => {
  const source = { ...localRunners[0], record: { ...localRunners[0].record, request: { ...localRunners[0].record.request, name: 'build' } } };
  const named = (name: string, change = {}) => ({ ...source, record: { ...source.record, registered: true, request: { ...source.record.request, name, ...change } } });
  // build-2 has other labels, so it is no copy; its name is still taken.
  let all = [source, named('build-2', { labels: ['other'] })];
  const removed: unknown[][] = [];
  const renames: unknown[][] = [];
  let refuse = true;
  await mockBackend(page, {
    LocalRunners: () => all,
    PlanRunnerScale: ([name, jobs]) => jobs === 3
      ? { add: ['build-3', 'build-4'].map((copy) => named(copy).record.request), remove: [], rename: 'build-1', review: [{ title: 'Rename', detail: `${name} becomes build-1` }] }
      : { add: [], remove: ['build-4', 'build-3'], review: [{ title: 'Remove', detail: 'build-4, build-3, from GitHub too' }] },
    AddRunner: ([request]) => { all = [...all, named((request as { name: string }).name)]; return { steps: [] }; },
    RenameRunner: (args) => { renames.push(args); all = all.map((item) => item.record.request.name === args[0] ? named(String(args[1])) : item); return { steps: [] }; },
    RemoveRunner: (args) => { if (refuse) { refuse = false; throw new Error('a job is running'); } removed.push(args); all = all.filter((item) => item.record.request.name !== args[0]); return { steps: [] }; },
  });
  await page.setViewportSize(viewports.minimum);
  await page.goto('/');
  await page.getByRole('button', { name: 'build', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  const jobs = page.getByRole('spinbutton', { name: 'Jobs at the same time' });
  const review = page.getByRole('button', { name: 'Review change', exact: true });
  await expect(jobs).toHaveValue('1');
  await expect(review).toBeDisabled();
  await jobs.fill('17');
  await expect(page.getByText('Enter a number from 1 to 16.')).toBeVisible();
  await expect(review).toBeDisabled();
  await jobs.fill('3');
  await review.click();
  const dialog = page.getByRole('dialog', { name: 'Up to 3 jobs at the same time' });
  await expect(dialog.getByText('Adds build-3, build-4.')).toBeVisible();
  await expect(dialog.getByRole('checkbox', { name: 'Rename build to build-1' })).toBeChecked();
  await axe(page, 'jobs at the same time');
  await dialog.getByRole('button', { name: 'Add 2 runners' }).click();
  await expect(page.getByText('Takes up to 3 jobs at the same time. Renamed build to build-1.')).toBeVisible();
  await expect(page.getByRole('heading', { level: 1, name: 'build-1' })).toBeVisible();
  expect(renames).toEqual([['build', 'build-1', '0a1b2c3d-0000-4000-8000-000000000001', '', '', false]]);

  await page.getByRole('tab', { name: 'Settings' }).click();
  await expect(page.getByText('Copies: build-3, build-4.')).toBeVisible();
  await jobs.fill('1');
  await review.click();
  await page.getByRole('button', { name: 'Remove 2 runners' }).click();
  await expect(page.getByText(/^Stopped at build-4; .*a job is running$/)).toBeVisible();
  expect(removed).toEqual([]);
  await review.click();
  await page.getByText('Force: cancel running jobs and go on if a step fails').click();
  await page.getByRole('button', { name: 'Remove 2 runners' }).click();
  await expect(page.getByText('Takes one job at a time.', { exact: true })).toBeVisible();
  expect(removed.map(([name, options]) => [name, options])).toEqual(['build-4', 'build-3'].map((name) => [name, { unregister: true, delete_workspace: true, delete_user: true, force: true }]));
});

test('more jobs on a runner the chosen account can’t see ask for the tokens they need', async ({ page }) => {
  const added: unknown[][] = [];
  const renames: unknown[][] = [];
  const base = localRunners[0];
  const source = { ...base, github: undefined, problem: 'GitHub: this account can\'t read the runners of octo/app; choose one with access to it: GitHub API HTTP 404: resource is missing or hidden from this credential' };
  await mockBackend(page, {
    LocalRunners: () => [source],
    PlanRunnerScale: () => ({ add: [{ ...base.record.request, name: 'linux-build-01-2' }], remove: [], rename: 'linux-build-01-1', review: [] }),
    AddRunner: (args) => { added.push(args); return { steps: [] }; },
    RenameRunner: (args) => { renames.push(args); return { steps: [] }; },
  });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('spinbutton', { name: 'Jobs at the same time' }).fill('2');
  await page.getByRole('button', { name: 'Review change' }).click();
  const dialog = page.getByRole('dialog', { name: 'Up to 2 jobs at the same time' });
  const apply = dialog.getByRole('button', { name: 'Add 1 runner' });
  await dialog.getByLabel('Registration token').fill('AAAATESTTOKEN');
  await expect(apply).toBeDisabled(); // the rename also needs a removal token
  await dialog.getByText('Rename linux-build-01 to linux-build-01-1').click();
  await expect(dialog.getByLabel('Removal token')).toHaveCount(0);
  await apply.click();
  await expect.poll(() => added.length).toBe(1);
  expect(added[0].slice(1)).toEqual(['', 'AAAATESTTOKEN']);
  await expect(page.getByText('Takes up to 2 jobs at the same time.')).toBeVisible();
  expect(renames).toEqual([]);
});

test('saving settings of a busy runner can be forced', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { ReconfigureRunner: (args) => { calls.push(args); return null; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByText('Cancel a running job and save now').click();
  await page.getByRole('button', { name: 'Save changes' }).click();
  await expect.poll(() => calls.length).toBe(1);
  expect(calls[0][2]).toBe(true);
});

test('adopting a busy runner needs consent and sends the chosen user, profile and Docker', async ({ page }) => {
  const added: unknown[][] = [];
  const found = { ...localRunners[0].record.request, name: 'hand-made', user: 'ghr-hand-made', create_user: true, adopt_from: '/opt/actions-runner' };
  await mockBackend(page, {
    AdoptRunnerRequest: () => ({ request: found, busy: true, checked: true }),
    AddRunner: (args) => { added.push(args); return { steps: [] }; },
  });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await page.getByRole('tab', { name: 'Adopt a runner' }).click();
  await page.getByRole('textbox', { name: 'Runner folder (absolute path)' }).fill('/opt/actions-runner');
  await page.getByRole('combobox', { name: 'Profile' }).selectOption('standard');
  // Runners of builder have the Restricted profile, so it can only be typed; the check refuses it if it doesn't match.
  await expect(page.getByRole('radio', { name: 'builder' })).toBeDisabled();
  await page.getByText(/^An existing user not listed here/).click();
  await page.getByRole('textbox', { name: 'Existing user name' }).fill('builder');
  await page.getByText('Let jobs use rootless Docker', { exact: true }).click();
  await page.getByRole('button', { name: 'Review adoption' }).click();
  const dialog = page.getByRole('dialog', { name: 'Adopt hand-made' });
  await expect(dialog.getByRole('button', { name: 'Apply' })).toBeDisabled();
  await dialog.getByText('Cancel the running job and adopt now', { exact: true }).click();
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect.poll(() => added.length).toBe(1);
  expect(added[0][0]).toMatchObject({ name: 'hand-made', user: 'builder', create_user: false, profile: 'standard', docker: true, docker_rootful: false });
  expect(added[0][2]).toBe('');
});

test('runner libraries are listed first and installed only after confirmation', async ({ page }) => {
  let installs = 0;
  let missing = ['acl', 'libicu'];
  await mockBackend(page, {
    HostHealth: () => ({ ...health, alerts: [] }),
    RunnerDependencies: () => missing,
    InstallRunnerDependencies: () => { installs++; missing = []; return 'Installed [acl libicu]'; },
  });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await page.getByRole('button', { name: 'Check runner libraries' }).click();
  await expect(page.getByRole('table', { name: 'Missing runner libraries' })).toContainText('libicu');
  await page.getByRole('button', { name: 'Install missing libraries…' }).click();
  let dialog = page.getByRole('dialog', { name: 'Install runner libraries?' });
  await expect(dialog).toContainText('acl, libicu');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  expect(installs).toBe(0);
  await page.getByRole('button', { name: 'Install missing libraries…' }).click();
  dialog = page.getByRole('dialog', { name: 'Install runner libraries?' });
  await dialog.getByRole('button', { name: 'Install' }).click();
  await expect(page.getByText('Installed [acl libicu]')).toBeVisible();
  await expect(page.getByText('All runner libraries are present')).toBeVisible();
  expect(installs).toBe(1);
});

test('a prerelease on the stable channel says where its updates are', async ({ page }) => {
  let channel = 'stable';
  await mockBackend(page, {
    Version: () => '0.1.1-beta.6',
    UpdatePreferences: () => ({ channel, hours: 0 }),
    SaveUpdatePreferences: ([next]) => { channel = String(next); },
    CheckUpdate: () => ({ status: 'up_to_date', current: '0.1.1-beta.6', channel, checked: '2026-12-24T10:00:00Z' }),
  });
  await page.goto('/');
  await openView(page, 'Application updates');
  const hint = page.getByText('You have a prerelease: choose Beta and other prereleases');
  await page.getByRole('button', { name: 'Check now' }).click();
  await expect(hint).toBeVisible();
  await page.getByRole('combobox', { name: 'Release channel' }).selectOption('beta');
  await page.getByRole('button', { name: 'Check now' }).click();
  await expect(page.getByText('No newer version is available on this channel.')).toBeVisible();
  await expect(hint).toHaveCount(0);
});

test('a change of a runner also reaches its copies, after a review', async ({ page }) => {
  const saved: unknown[][] = [];
  const source = localRunners[0];
  const named = (name: string, change = {}) => ({ ...source, record: { ...source.record, registered: true, request: { ...source.record.request, name, ...change } } });
  await mockBackend(page, {
    LocalRunners: () => [named('build-1'), named('build-2'), named('build-3'), named('web')],
    PlanReconfigure: () => [{ title: 'Also changes', detail: 'labels' }, { title: 'Copy build-2', detail: 'changes too: labels' }],
    ReconfigureRunner: (args) => { saved.push(args); return {}; },
  });
  await page.goto('/');
  await page.getByRole('button', { name: 'build-1', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await expect(page.getByText('Copies: build-2, build-3. They get every change you save here, but keep their name and work folder.')).toBeVisible();
  await expect(page.getByText(/^web run as /)).toBeVisible(); // the copies share the user, but change along
  await page.getByRole('textbox', { name: 'Custom labels (comma-separated)' }).fill('big');
  await page.getByRole('button', { name: 'Review changes' }).click();
  const dialog = page.getByRole('dialog', { name: 'Change build-1' });
  await expect(dialog.getByText('Copy build-2')).toBeVisible();
  await axe(page, 'a change with copies');
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect(page.getByText('build-1 was reconfigured, and its copies build-2, build-3 too.')).toBeVisible();
  expect(saved.map(([want]) => (want as { name: string }).name)).toEqual(['build-1']);
});

test('labels of a runner go to its copies on GitHub', async ({ page }) => {
  const set: unknown[][] = [];
  const source = localRunners[0];
  const named = (name: string, id: number) => ({ ...source, github: { ...source.github, id, name }, record: { ...source.record, request: { ...source.record.request, name } } });
  await mockBackend(page, { LocalRunners: () => [named('build', 1), named('build-2', 2), named('web', 3)], SetRunnerLabels: (args) => { set.push(args); return []; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'build', exact: true }).click();
  await page.getByRole('button', { name: 'Edit labels' }).click();
  await expect(page.getByText('Its copies build-2 get them too.')).toBeVisible();
  await page.getByRole('textbox', { name: 'Custom labels' }).fill('big');
  await page.getByRole('button', { name: 'Save labels' }).click();
  await expect.poll(() => set.map((args) => [args[3], args[4]])).toEqual([['2', ['big']], ['1', ['big']]]);
});

test('labels wait for a copy GitHub did not report', async ({ page }) => {
  const source = localRunners[0];
  const named = (name: string, github: unknown) => ({ ...source, github, record: { ...source.record, request: { ...source.record.request, name } } });
  await mockBackend(page, { LocalRunners: () => [named('build', source.github), named('build-2', null)] });
  await page.goto('/');
  await page.getByRole('button', { name: 'build', exact: true }).click();
  await page.getByRole('button', { name: 'Edit labels' }).click();
  await expect(page.getByText(/^GitHub did not report its copies build-2/)).toBeVisible();
  await expect(page.getByRole('button', { name: 'Save labels' })).toBeDisabled();
});

test('a slow computer still shows what changed', async ({ page }) => {
  const answers: ((value: unknown) => void)[] = [];
  let stopped = false;
  await page.clock.install();
  await mockBackend(page, { LocalRunners: () => answers.length ? new Promise((done) => { answers.push(done); }) : (answers.push(() => {}), localRunners), ControlRunner: () => { stopped = true; return null; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('button', { name: 'Restart…' }).click();
  await page.getByRole('dialog').getByRole('button', { name: /^Restart/ }).click();
  await expect.poll(() => stopped).toBe(true);
  await expect.poll(() => answers.length).toBe(2);
  await page.clock.runFor(26_000); // the reads after a change come due while the first has no answer yet
  expect(answers).toHaveLength(2);
  const now = localRunners.map((runner, index) => index ? runner : { ...runner, service: { ...runner.service, running: false } });
  answers[1](now);
  await expect(page.getByRole('button', { name: 'Start…', exact: true })).toBeVisible();
  await expect.poll(() => answers.length).toBe(3); // and once more for what changed meanwhile
});

test('a released version is not called a development preview', async ({ page }) => {
  await mockBackend(page);
  await page.goto('/');
  await expect(page.locator('.release-channel')).toHaveText('Version 0.9.0');
});
