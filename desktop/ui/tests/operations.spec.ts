import { axe, test, expect, localRunners, mockBackend, openView } from './fixtures';

const health = {
  time: '2026-12-05T10:00:00Z', memory: { total_bytes: 16 * 2 ** 30, available_bytes: 4 * 2 ** 30 }, load_1m: 1.5, cpus: 8,
  disks: [{ path: '/opt', free_bytes: 3 * 2 ** 30, total_bytes: 100 * 2 ** 30 }], runners: localRunners,
  alerts: [{ name: 'Low disk', ok: false, detail: '3.0 GiB free at /opt' }],
};

test('health shows alerts and bulk changes ask first, then run once', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { HostHealth: () => health, BulkRunners: (args) => { calls.push(args); return [{}, { error: 'belongs to another user' }]; } });
  await page.goto('/');
  await openView(page, 'Operations');
  await expect(page.getByText('3.0 GiB free at /opt')).toBeVisible();
  await page.getByRole('checkbox', { name: 'linux-build-01' }).check({ force: true });
  await page.getByRole('checkbox', { name: 'shared-runner' }).check({ force: true });
  await page.getByRole('button', { name: 'Apply to 2 runners' }).click();
  const dialog = page.getByRole('dialog', { name: 'Restart 2 runners?' });
  await expect(dialog).toBeVisible();
  expect(calls).toEqual([]);
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect.poll(() => calls).toEqual([['restart', ['linux-build-01', 'shared-runner'], false, '']]);
  await expect(page.getByRole('table', { name: 'Results' }).getByRole('row', { name: /shared-runner/ })).toContainText('another user');
});

test('memory the system did not report is shown as not available, not as 0 bytes', async ({ page }) => {
  const denied = { ...health, memory: { total_bytes: 0, available_bytes: 0, unavailable: 'the system did not report memory: access denied' }, alerts: [] };
  await mockBackend(page, { HostHealth: () => denied });
  await page.goto('/');
  await openView(page, 'Operations');
  await expect(page.getByText('Not available: the system did not report memory: access denied')).toBeVisible();
  await expect(page.getByText('0.0 GiB of 0.0 GiB')).toHaveCount(0);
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
  await openView(page, 'Operations');
  await page.getByRole('tab', { name: 'Audit and roles' }).click();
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

test('a fleet plan with a conflict cannot be applied', async ({ page }) => {
  await mockBackend(page, {
    PlanFleet: () => [{ runner: 'build-01', action: 'add', detail: 'set up on https://github.com/acme' }, { runner: 'linux-build-01', action: 'conflict', detail: 'the user differs' }],
  });
  await page.goto('/');
  await openView(page, 'Operations');
  await page.getByRole('tab', { name: 'Fleet' }).click();
  await page.getByRole('button', { name: 'Plan' }).click();
  await expect(page.getByRole('table', { name: 'Plan' }).getByRole('row', { name: /linux-build-01/ })).toContainText('conflict');
  await expect(page.getByText('Resolve the conflicts first')).toBeVisible();
  await expect(page.getByRole('button', { name: /Apply 2 changes/ })).toBeDisabled();
});

test('toolchain install sends the chosen runners and version', async ({ page }) => {
  const calls: unknown[][] = [];
  const state = { store: [], attached: [{ runner: 'linux-build-01', tool: 'node', version: '24.11.1', arch: 'x64', mode: 'link', verified: 'v24.11.1' }], pins: [], history: [] };
  await mockBackend(page, { ToolchainState: () => ({ store: [], attached: [], pins: [], history: [] }), ChangeToolchain: (args) => { calls.push(args); return state; } });
  await page.goto('/');
  await openView(page, 'Operations');
  await page.getByRole('tab', { name: 'Toolchains' }).click();
  await page.getByRole('textbox', { name: 'Version' }).fill('24');
  await page.getByRole('checkbox', { name: 'linux-build-01' }).check({ force: true });
  await page.getByRole('button', { name: 'Install', exact: true }).click();
  await expect.poll(() => calls).toEqual([[{ action: 'install', tool: 'node', spec: '24', runners: ['linux-build-01'], copy: false, purge: false }]]);
  await expect(page.getByRole('table', { name: 'On runners' })).toContainText('24.11.1');
});

test('operations tabs have no accessibility violations', async ({ page }) => {
  await mockBackend(page, { HostHealth: () => health, ToolchainState: () => ({ store: null, attached: null, pins: null, history: null }) });
  await page.goto('/');
  await openView(page, 'Operations');
  for (const tab of ['Health', 'Runners', 'Toolchains', 'Fleet', 'Workflows', 'Audit and roles']) {
    await page.getByRole('tab', { name: tab }).click();
    await axe(page, tab);
  }
});

test('reconfigure starts from the runner’s settings and sends only the change', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { ReconfigureRunner: (args) => { calls.push(args); return null; } });
  await page.goto('/');
  await openView(page, 'Operations');
  await page.getByRole('tab', { name: 'Runners' }).click();
  await page.getByRole('combobox', { name: 'Runner' }).selectOption('linux-build-01');
  await expect(page.getByRole('checkbox', { name: 'Start when the computer starts' })).toBeChecked();
  await page.getByRole('textbox', { name: 'Custom labels (comma-separated)' }).fill('build, gpu');
  await page.getByRole('button', { name: 'Add folder' }).click();
  const apply = page.getByRole('button', { name: 'Reconfigure' });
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
    CloneRunnerRequest: ([, name]) => ({ ...source, name, user: 'ghr-' + String(name) }),
    AddRunner: (args) => { added.push(args); return { steps: [] }; },
  });
  await page.goto('/');
  await openView(page, 'Operations');
  await page.getByRole('tab', { name: 'Runners' }).click();
  await page.getByRole('combobox', { name: 'Runner' }).selectOption('linux-build-01');
  await page.getByRole('textbox', { name: 'New runner name' }).fill('linux-build-02');
  await page.getByRole('textbox', { name: 'Run the clone as this user (optional)' }).fill('builder');
  await page.getByRole('button', { name: 'Review clone' }).click();
  const dialog = page.getByRole('dialog', { name: 'Clone linux-build-01 as linux-build-02' });
  await expect(dialog.getByRole('button', { name: 'Apply' })).toBeDisabled();
  await dialog.getByLabel('Registration token').fill('  AAAATESTTOKEN  ');
  await dialog.getByRole('button', { name: 'Apply' }).click();
  await expect.poll(() => added.length).toBe(1);
  const [request, account, token] = added[0] as [Record<string, unknown>, string, string];
  expect(request).toMatchObject({ name: 'linux-build-02', user: 'builder' });
  expect([account, token]).toEqual(['', 'AAAATESTTOKEN']);
});

test('adopting a busy runner needs consent and sends the chosen user, profile and Docker', async ({ page }) => {
  const added: unknown[][] = [];
  const found = { ...localRunners[0].record.request, name: 'hand-made', user: 'ghr-hand-made', create_user: true, adopt_from: '/opt/actions-runner' };
  await mockBackend(page, {
    AdoptRunnerRequest: () => ({ request: found, busy: true, checked: true }),
    AddRunner: (args) => { added.push(args); return { steps: [] }; },
  });
  await page.goto('/');
  await openView(page, 'Operations');
  await page.getByRole('tab', { name: 'Runners' }).click();
  await page.getByRole('textbox', { name: 'Runner folder (absolute path)' }).fill('/opt/actions-runner');
  await page.getByRole('textbox', { name: 'Run it as this existing user (optional)' }).fill('builder');
  await page.getByRole('combobox', { name: 'Profile' }).selectOption('standard');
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
  await openView(page, 'Operations');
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
