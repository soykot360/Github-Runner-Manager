import { axe, test, expect, fixtures, layoutProblems, localRunners, mockBackend, openView } from './fixtures';

const words = 'the connection was refused because the remote host closed it before the handshake finished; ';
const path = 'enterprise-platform-infrastructure-automation/self-hosted-runner-provisioning-and-lifecycle-management-service';
const name = 'macos-arm64-build-runner-with-an-unusually-long-descriptive-hostname-01';
const labels = Array.from({ length: 30 }, (_, id) => ({ id, name: `capability-label-${id}`, type: 'custom' }));
const runner = (index: number) => ({ ...localRunners[0], problem: 'Could not tell whether a job is running: ' + words.repeat(8),
  record: { ...localRunners[0].record, runner_version: '2.338.2', request: { ...localRunners[0].record.request, name: name.slice(0, -1) + index, target: { host: 'github.com', scope: 'repo', name: path } } },
  github: { ...localRunners[0].github, labels } });

// From the smallest window to a large monitor.
const sizes = [{ width: 600, height: 400 }, { width: 760, height: 520 }, { width: 1120, height: 760 }, { width: 1920, height: 1080 }, { width: 2560, height: 1440 }];
for (const size of sizes) test(`long text keeps rows short and tables fill a ${size.width} px window`, async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('grm.computers', '["deploy@a-computer-with-a-very-long-name.internal.example.com","broken"]'));
  await mockBackend(page, {
    LocalRunners: () => [runner(1), runner(2)],
    RunnerDefaults: () => ({ ...(fixtures.RunnerDefaults([]) as object), runner_version: '2.339.1' }),
    VerifyAccount: () => { throw new Error(words.repeat(8)); },
    CheckUpdate: () => { throw new Error(words.repeat(8)); },
    OnComputer: ([address, method]) => { if (address === 'broken' || method !== 'Version') throw new Error(words.repeat(8)); return '0.9.0'; },
    Inventory: ([, kind]) => kind === 'repositories' ? [{ id: 1, full_name: path }] : [{ id: 1, name, os: 'macOS', status: 'online', busy: false, version: '2.339.1', labels }],
  });
  await page.setViewportSize(size);
  await page.goto('/');
  for (const view of ['Runners', 'Computers', 'Runners on GitHub', 'Accounts'] as const) {
    await openView(page, view);
    if (view === 'Accounts') await page.getByRole('button', { name: 'Check sign-ins' }).click();
    if (view === 'Runners on GitHub') {
      await page.getByRole('combobox', { name: 'Repository' }).fill('lifecycle');
      await page.keyboard.press('ArrowDown'); await page.keyboard.press('Enter');
      await page.getByRole('button', { name: 'List runners' }).click();
    }
    const rows = page.locator('main table tbody tr:visible');
    await expect(rows.first()).toBeVisible();
    await expect.poll(async () => Math.max(...await rows.evaluateAll((all) => all.map((row) => row.getBoundingClientRect().height))), view).toBeLessThan(200);
    // [unused at the right of the page, cut off at the right of the table]
    await expect.poll(() => page.locator('main table:visible').evaluateAll((tables) => Math.max(...tables.map((table) => {
      const main = document.querySelector('main')!;
      const frame = table.closest('.cds--data-table-container')!.getBoundingClientRect();
      const end = main.getBoundingClientRect().left + main.clientWidth - parseFloat(getComputedStyle(main).paddingRight);
      return Math.max(Math.abs(end - frame.right), table.getBoundingClientRect().right - frame.right);
    }))), view).toBeLessThanOrEqual(1);
    expect(await layoutProblems(page, 'light'), view).toEqual([]);
  }
  // The whole text is one click away.
  const row = page.locator('main table:visible tbody tr').first();
  const short = (await row.boundingBox())!.height;
  await row.getByRole('button', { name: 'Show all' }).click();
  await expect.poll(async () => (await row.boundingBox())!.height).toBeGreaterThan(short);
  await axe(page, 'long text');
  await row.getByRole('button', { name: 'Show less' }).click();
  await expect.poll(async () => (await row.boundingBox())!.height).toBe(short);
});
