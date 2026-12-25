import { axe, droppedRunner, expect, idleRunner, localRunners, mockBackend, openView, test, waitStep } from './fixtures';

test('a change waits for the running job, and waiting can be stopped', async ({ page }) => {
  const calls: unknown[][] = [];
  let finish = () => {};
  let asked = 0;
  await mockBackend(page, { WhenIdle: (args) => { calls.push(args); return new Promise((resolve) => { finish = () => resolve(null); }); } });
  await page.goto('/');
  const open = async () => {
    await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
    await page.getByRole('menuitem', { name: 'Restart…' }).click();
    await axe(page, 'job choice');
    await page.getByRole('button', { name: 'Restart service' }).click();
    await expect.poll(() => calls.length).toBe(++asked);
    await expect(page.getByRole('button', { name: 'Stop waiting' })).toHaveCount(0); // not before it waits
    await waitStep(page, calls.at(-1)![0], 'running');
    await expect(page.getByText('Waiting for the job to finish…')).toBeVisible();
  };
  await open();
  await page.getByRole('button', { name: 'Stop waiting' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByText('Restarted: linux-build-01')).toHaveCount(0); // nothing happened
  await open();
  expect(calls.at(-1)!.slice(1)).toEqual(['ControlRunner', ['linux-build-01', 'restart', false]]);
  await waitStep(page, calls.at(-1)![0], 'done');
  await expect(page.getByRole('button', { name: 'Stop waiting' })).toHaveCount(0); // the restart itself isn't cut off
  finish();
  await expect(page.getByText('Restarted: linux-build-01')).toBeVisible();
});

test('several runners can wait for their jobs', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { WhenIdle: (args) => { calls.push(args); return [{ text: 'Freed 3.2 GiB' }]; } });
  await page.goto('/');
  await page.getByRole('checkbox', { name: 'Select linux-build-01' }).check({ force: true });
  await page.getByRole('group', { name: 'Change selected runners' }).getByRole('button', { name: 'More' }).click();
  await page.getByRole('menuitem', { name: 'Clean work folder…' }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('radio', { name: 'Leave runners with a job unchanged' })).toBeChecked();
  await dialog.getByText('Wait until the job finishes, then go ahead').click();
  await axe(page, 'bulk clean dialog');
  await dialog.getByRole('button', { name: 'Apply to 1 runner' }).click();
  await expect(dialog.getByText('Done · Freed 3.2 GiB')).toBeVisible();
  expect(calls.map((args) => args.slice(1))).toEqual([['BulkRunners', ['clean', ['linux-build-01'], false, '']]]);
});

test('stopping a wait for several runners says that some may have changed', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { WhenIdle: (args) => { calls.push(args); return new Promise(() => {}); } });
  await page.goto('/');
  await page.getByRole('checkbox', { name: 'Select linux-build-01' }).check({ force: true });
  await page.getByRole('group', { name: 'Change selected runners' }).getByRole('button', { name: 'Restart…' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByText('Wait until the job finishes, then go ahead').click();
  await dialog.getByRole('button', { name: 'Apply to 1 runner' }).click();
  await expect.poll(() => calls.length).toBe(1);
  await waitStep(page, calls[0][0], 'running');
  await dialog.getByRole('button', { name: 'Stop waiting' }).click();
  await expect(dialog.getByText('Stopped waiting for the job. Runners changed before that stay changed; the list shows them.')).toBeVisible();
});

test('a wait in Settings can be stopped, and consent to cancel ends with its job', async ({ page }) => {
  const calls: unknown[][] = [];
  let runner: typeof idleRunner = localRunners[0];
  await mockBackend(page, { LocalRunners: () => [runner], WhenIdle: (args) => { calls.push(args); return new Promise(() => {}); } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('button', { name: 'Save changes' }).click();
  await expect.poll(() => calls.length).toBe(1);
  await waitStep(page, calls[0][0], 'running');
  await page.getByRole('button', { name: 'Stop waiting' }).click();
  await expect(page.getByText('Stopped waiting for the job.')).toBeVisible();

  await page.getByText('Cancel a running job and save now').click();
  runner = idleRunner;
  await page.getByRole('button', { name: 'Refresh' }).click();
  await expect(page.getByRole('radio', { name: 'Cancel a running job and save now' })).toHaveCount(0);
  runner = localRunners[0];
  await page.getByRole('button', { name: 'Refresh' }).click();
  await expect(page.getByRole('radio', { name: /Wait until the job finishes/ })).toBeChecked();
});

test('when the app can’t tell whether a job runs, only cancelling it is offered', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { ControlRunner: (args) => { calls.push(args); return null; },
    LocalRunners: () => [{ ...idleRunner, problem: 'Could not tell whether a job is running: the runner’s processes are not readable' }] });
  await page.goto('/');
  await page.getByRole('group', { name: 'Actions for linux-build-01' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Restart…' }).click();
  const restart = page.getByRole('button', { name: 'Restart service' });
  await expect(page.getByRole('radio', { name: /Wait until/ })).toBeDisabled();
  await expect(restart).toBeDisabled();
  await page.getByText('Cancel the running job and continue').click();
  await restart.click();
  await expect.poll(() => calls).toEqual([['linux-build-01', 'restart', true]]);
});

test('the work folder is cleaned after a review and says what that freed', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { LocalRunners: () => [idleRunner], CleanRunner: (args) => { calls.push(args); return 'Freed 3.2 GiB'; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await page.getByRole('button', { name: 'Clean work folder…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Clean the work folder of linux-build-01' });
  await expect(dialog.getByText('Files a job left there on purpose are deleted too')).toBeVisible();
  await axe(page, 'clean dialog');
  await dialog.getByRole('button', { name: 'Delete job files' }).click();
  await expect(page.getByText('Cleaned: linux-build-01. Freed 3.2 GiB.')).toBeVisible();
  expect(calls).toEqual([['linux-build-01', false]]);
});

test('a runner GitHub deleted is registered again', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { LocalRunners: () => [droppedRunner], RegisterRunner: (args) => { calls.push(args); return { steps: [] }; } });
  await page.goto('/');
  await expect(page.getByText('Not on GitHub', { exact: true })).toBeVisible();
  const dialog = page.getByRole('dialog', { name: 'Register linux-build-01 again' });
  await page.getByRole('button', { name: 'Register again…' }).click();
  await axe(page, 'register dialog');
  await dialog.getByRole('button', { name: 'Register again' }).click();
  await expect(page.getByText('Registered again: linux-build-01')).toBeVisible();
  expect(calls).toEqual([['linux-build-01', '0a1b2c3d-0000-4000-8000-000000000001', '', false]]);
});

test('without an account, a runner is registered again with a pasted token', async ({ page }) => {
  const calls: unknown[][] = [];
  await mockBackend(page, { Accounts: () => [], LocalRunners: () => [droppedRunner], RegisterRunner: (args) => { calls.push(args); return { steps: [] }; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'Register again…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Register linux-build-01 again' });
  await expect(dialog.getByRole('button', { name: 'Register again' })).toBeDisabled();
  await dialog.getByLabel('Registration token').fill('AAAATESTTOKEN');
  await dialog.getByRole('button', { name: 'Register again' }).click();
  await expect.poll(() => calls.at(-1)).toEqual(['linux-build-01', '', 'AAAATESTTOKEN', false]);
});

test('a refused registration is not reported as done', async ({ page }) => {
  await mockBackend(page, { LocalRunners: () => [droppedRunner], RegisterRunner: () => { throw new Error('GitHub registration failed: Not Found. The runner is as it was before'); } });
  await page.goto('/');
  await page.getByRole('button', { name: 'Register again…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Register linux-build-01 again' });
  await dialog.getByRole('button', { name: 'Register again' }).click();
  await expect(dialog.getByText(/The runner is as it was before/)).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Register again' })).toBeEnabled();
  await page.evaluate(() => (window as unknown as { _wails: { dispatchWailsEvent: (event: unknown) => void } })._wails.dispatchWailsEvent({ name: 'runner:progress', data: { runner: 'linux-build-01', step: { name: 'register', status: 'failed' } } }));
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.getByText('Registered again: linux-build-01')).toHaveCount(0);
});

test('variables and limits are checked, saved and shown', async ({ page }) => {
  const saved: Record<string, unknown>[] = [];
  const runner = { ...idleRunner, record: { ...idleRunner.record, request: { ...idleRunner.record.request, env: { NO_PROXY: 'localhost' }, cpu_percent: 50 } } };
  await mockBackend(page, { LocalRunners: () => [runner], ReconfigureRunner: ([request]) => { saved.push(request as Record<string, unknown>); return null; } });
  await page.goto('/');
  await page.getByRole('button', { name: 'linux-build-01', exact: true }).click();
  await expect(page.getByText('0.5 processors')).toBeVisible();
  await page.getByRole('tab', { name: 'Settings' }).click();
  await expect(page.getByLabel('Variable 1 name')).toHaveValue('NO_PROXY');
  const save = page.getByRole('button', { name: 'Save changes' });
  await page.getByRole('button', { name: 'Add variable' }).click();
  await expect(save).toBeDisabled();
  await page.getByLabel('Variable 2 name').fill('NO_PROXY');
  await expect(page.getByText('This name is already in the list.')).toBeVisible();
  await page.getByLabel('Variable 2 name').fill('github_token');
  await expect(page.getByText('The runner sets this one itself.')).toBeVisible();
  await page.getByRole('button', { name: 'Remove variable 2' }).click();
  await expect(page.getByRole('button', { name: 'Add variable' })).toBeFocused();
  await page.getByRole('button', { name: 'Add variable' }).click();
  await expect(page.getByText('Enter a name, or remove this variable.')).toBeVisible();
  await page.getByLabel('Variable 2 name').fill('HTTPS_PROXY');
  await page.getByLabel('Variable 2 value').fill('http://proxy.example:3128');
  await page.getByLabel('Most processors').fill('none');
  await expect(save).toBeDisabled();
  await page.getByLabel('Most processors').fill('1.5');
  await page.getByLabel('Most memory in GiB').fill('4');
  await axe(page, 'job settings');
  await save.click();
  await expect.poll(() => saved.length).toBe(1);
  expect(saved[0]).toMatchObject({ env: { NO_PROXY: 'localhost', HTTPS_PROXY: 'http://proxy.example:3128' }, cpu_percent: 150, memory_mb: 4096 });
});

test('finishing a setup keeps its variables and limits', async ({ page }) => {
  const added: Record<string, unknown>[] = [];
  const settings = { env: { HTTPS_PROXY: 'http://proxy.example:3128' }, cpu_percent: 200, memory_mb: 2048 };
  await mockBackend(page, { AddRunner: ([request]) => { added.push(request as Record<string, unknown>); return { steps: [] }; },
    LocalRunners: () => [{ ...localRunners[1], record: { ...localRunners[1].record, request: { ...localRunners[1].record.request, ...settings } } }] });
  await page.goto('/');
  await page.getByRole('group', { name: 'Actions for shared-runner' }).getByRole('button', { name: 'Finish setup…' }).click();
  await page.getByRole('button', { name: 'Next' }).click();
  await page.getByRole('button', { name: 'Set up runner' }).click();
  await expect.poll(() => added.length).toBe(1);
  expect(added[0]).toMatchObject(settings);
});

test('notifications and starting at sign-in are set here and only for this computer', async ({ page }) => {
  const saved: unknown[][] = [];
  await mockBackend(page, { SetBackground: (args) => { saved.push(args); return null; } });
  await page.goto('/');
  await openView(page, 'Health and backup');
  await expect(page.getByRole('checkbox', { name: /Notify me when a runner stops/ })).toBeChecked();
  await page.getByText('Start the app when I sign in').click();
  await expect.poll(() => saved).toEqual([[{ notify: true, at_login: true }]]);
  await expect(page.getByRole('checkbox', { name: 'Start the app when I sign in' })).toBeChecked();
});
