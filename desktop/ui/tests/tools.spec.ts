import type { Page } from '@playwright/test';
import { axe, test, expect, mockBackend, openView } from './fixtures';

type Calls = [string, unknown[]][];
type Handlers = NonNullable<Parameters<typeof mockBackend>[1]>;

/** Notes the calls of these methods, with their answers. */
const noting = (calls: Calls, answers: Record<string, unknown>): Handlers =>
  Object.fromEntries(Object.entries(answers).map(([method, answer]) => [method, (args: unknown[]) => { calls.push([method, args]); return answer; }]));

async function openTab(page: Page, tab: string) {
  await page.goto('/');
  await openView(page, 'Tools and access');
  await page.getByRole('tab', { name: tab }).click();
}

test('tools are listed, installed and removed', async ({ page }) => {
  const calls: Calls = [];
  await mockBackend(page, noting(calls, { ChangeToolchain: { attached: [], pins: [], history: [] } }));
  await openTab(page, 'Tools for jobs');
  await expect(page.getByRole('table', { name: 'Tools of the runners' }).getByRole('row').nth(1)).toContainText('22.11.0');
  await expect(page.getByText('Offered now: 22.12.0, 22.11.0.')).toBeVisible();
  await axe(page, 'tools');
  const part = page.getByRole('region', { name: 'Change tools' });
  const apply = part.getByRole('button', { name: 'Apply' });
  await part.getByLabel('Version').fill('22');
  await expect(apply).toBeDisabled(); // no runner is chosen
  await part.getByText('linux-build-01').click();
  await apply.click();
  await expect.poll(() => calls.length).toBe(1);
  await part.getByLabel('What to do').selectOption('remove');
  await apply.click();
  expect(calls).toHaveLength(1); // it asks first
  await page.getByRole('dialog').getByRole('button', { name: 'Remove' }).click();
  await expect.poll(() => calls.length).toBe(2);
  expect(calls.map(([, [wanted]]) => wanted)).toEqual(['install', 'remove'].map((action) => ({ action, tool: 'node', spec: '22', runners: ['linux-build-01'], copy: false, purge: false })));
});

test('roles are given and taken back', async ({ page }) => {
  const calls: Calls = [];
  await mockBackend(page, noting(calls, { Access: { grants: [{ role: 'operator', kind: 'group', name: 'ci', id: '1001' }] } }));
  await openTab(page, 'Roles');
  expect(calls).toEqual([]); // reading them asks for authorization
  await page.getByRole('button', { name: 'Show given roles' }).click();
  await page.getByRole('button', { name: 'Take back from group ci' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Take back' }).click();
  await expect.poll(() => calls.length).toBe(2);
  const part = page.getByRole('region', { name: 'Give a role' });
  await part.getByLabel('Role').selectOption('auditor');
  await part.getByLabel('User name').fill('sam');
  await part.getByRole('button', { name: 'Give role' }).click();
  await expect(part.getByLabel('User name')).toHaveValue('');
  expect(calls.map(([, args]) => args)).toEqual([['list', '', '', ''], ['revoke', 'operator', 'group', 'ci'], ['grant', 'auditor', 'user', 'sam']]);
  await axe(page, 'roles');
});

test('the audit trail is read, checked and saved', async ({ page }) => {
  const saved: unknown[] = [];
  await mockBackend(page, { SaveAudit: (args) => { saved.push(...args); return '/home/sam/audit-trail.jsonl'; } });
  await openTab(page, 'Audit trail');
  await page.getByRole('button', { name: 'Read the audit trail' }).click();
  const rows = page.getByRole('table', { name: 'Audit trail' }).locator('tbody tr');
  await expect(rows).toHaveCount(2);
  await page.getByLabel('Filter by result').selectOption('failed');
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText('a job is running');
  await page.getByRole('button', { name: 'Check the chain' }).click();
  await expect(page.getByText('The audit trail is unchanged')).toBeVisible();
  await page.getByRole('button', { name: 'Save to a file…' }).click();
  await expect(page.getByText('Saved to /home/sam/audit-trail.jsonl.')).toBeVisible();
  expect(saved).toHaveLength(1);
  await axe(page, 'audit trail');
});

test('a fleet file is compared and applied', async ({ page }) => {
  const calls: Calls = [];
  await mockBackend(page, noting(calls, { ApplyFleet: { plan: [{ runner: 'build-02', action: 'add' }], error: 'build-02: no token' } }));
  await openTab(page, 'Fleet file');
  await page.getByRole('button', { name: 'Start from the present runners' }).click();
  await expect(page.getByRole('textbox', { name: 'Fleet file' })).toHaveValue(/linux-build-01/);
  await page.getByRole('button', { name: 'Compare' }).click();
  await expect(page.getByRole('table', { name: 'Differences' }).locator('tbody tr')).toHaveCount(2);
  await axe(page, 'fleet file');
  await page.getByRole('button', { name: 'Apply 1 change…' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Apply' }).click();
  await expect(page.getByText('build-02: no token')).toBeVisible();
  expect(calls[0][1][2]).toBe(false);
  // Another text needs another comparison.
  await page.getByRole('textbox', { name: 'Fleet file' }).fill('{}');
  await expect(page.getByRole('table', { name: 'Differences' })).toBeHidden();
});

test('workflow runs are listed, repeated, cancelled and started', async ({ page }) => {
  const calls: Calls = [];
  await mockBackend(page, noting(calls, { ChangeWorkflowRun: null, DispatchWorkflow: 13 }));
  await page.goto('/');
  await openView(page, 'Workflow runs');
  await page.getByRole('combobox', { name: 'Repository' }).click();
  await page.getByRole('listbox').getByRole('option').first().click();
  await page.getByRole('button', { name: 'Show runs' }).click();
  const rows = page.getByRole('table', { name: 'Workflow runs' }).locator('tbody tr');
  await expect(rows).toHaveCount(2);
  await axe(page, 'workflow runs');
  await rows.filter({ hasText: 'Fix the build' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Run the failed jobs again…' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Run again' }).click();
  await expect(page.getByText('GitHub runs it again.')).toBeVisible();
  await rows.filter({ hasText: 'Release 2' }).getByRole('button', { name: 'Actions' }).click();
  await page.getByRole('menuitem', { name: 'Cancel…' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel the run' }).click();
  await expect(page.getByText('GitHub is cancelling the run.')).toBeVisible();
  await page.getByRole('button', { name: 'Start a workflow…' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Workflow file').fill('build.yml');
  await dialog.getByLabel(/^Inputs/).fill('wrong');
  await expect(dialog.getByRole('button', { name: 'Start' })).toBeDisabled();
  await dialog.getByLabel(/^Inputs/).fill('mode=fast\nurl=a=b');
  await dialog.getByRole('button', { name: 'Start' }).click();
  await expect(page.getByText('The workflow was started.')).toBeVisible();
  expect(calls.map(([, args]) => args.slice(2))).toEqual([[11, 'rerun-failed'], [12, 'cancel'], ['build.yml', 'main', { mode: 'fast', url: 'a=b' }]]);
});
