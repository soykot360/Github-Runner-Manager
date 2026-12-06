import AxeBuilder from '@axe-core/playwright';
import { test, expect, localRunners, mockBackend, openView } from './fixtures';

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
    const result = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa']).analyze();
    expect(result.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(' ')).join(', ')}`), tab).toEqual([]);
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
  await page.getByRole('button', { name: 'Reconfigure' }).click();
  await expect.poll(() => calls.length).toBe(1);
  const [want, account, force] = calls[0] as [Record<string, unknown>, string, boolean];
  expect(want).toMatchObject({ name: 'linux-build-01', user: 'ghr-linux-build-01', labels: ['build', 'gpu'], start_at_boot: true, outbound: '' });
  expect([account, force]).toEqual(['0a1b2c3d-0000-4000-8000-000000000001', false]);
  await expect(page.getByText('linux-build-01 was reconfigured.')).toBeVisible();
});
