import AxeBuilder from '@axe-core/playwright';
import { test as base, expect, type Page } from '@playwright/test';

// Deterministic answers for the calls the UI makes. Long names and a large
// inventory exercise truncation, filtering and list rendering.
const longOwner = 'enterprise-platform-infrastructure-automation';
export const longRepository = `${longOwner}/self-hosted-runner-provisioning-and-lifecycle-management-service`;

const repositories = [
  { id: 1, full_name: longRepository, private: true },
  { id: 2, full_name: 'soykot360/Github-Runner-Manager', private: false },
  ...Array.from({ length: 1498 }, (_, index) => ({
    id: index + 3, full_name: `org-${index % 40}/service-${String(index).padStart(4, '0')}`, private: index % 3 === 0,
  })),
];

const runners = Array.from({ length: 24 }, (_, index) => ({
  id: index + 100,
  name: index === 0 ? 'macos-arm64-build-runner-with-an-unusually-long-descriptive-hostname-01' : `runner-${index}`,
  os: index % 2 ? 'Linux' : 'macOS',
  status: index % 4 ? 'online' : 'offline',
  busy: index % 5 === 0,
  version: index % 3 ? '2.339.1' : '2.338.2',
  labels: [{ name: 'self-hosted' }, { name: index % 2 ? 'linux' : 'macos' }, { name: 'arm64' }],
}));

export const fixtures: Record<string, (args: unknown[]) => unknown> = {
  Version: () => '0.9.0',
  Accounts: () => [
    { id: '0a1b2c3d-0000-4000-8000-000000000001', login: 'octo-operator', github_id: 1, host: 'github.com', method: 'gh', default: true },
    {
      id: '0a1b2c3d-0000-4000-8000-000000000002', login: 'platform-automation-service-account', github_id: 2,
      host: 'github.com', method: 'pat', display_name: 'Platform automation (production estate)',
    },
  ],
  BrowserAuthorizationConfigured: () => true,
  CLISessions: () => [{ host: 'github.com', login: 'octo-operator', state: 'success', active: true }],
  UpdatePreferences: () => ({ channel: 'stable', hours: 0 }),
  Inventory: ([, kind]) => kind === 'repositories' ? repositories
    : kind === 'organizations' ? Array.from({ length: 30 }, (_, index) => ({ id: 5000 + index, login: `organization-${index}` }))
      : runners,
  Groups: () => [
    { id: 1, name: 'Default', visibility: 'all', default: true, inherited: false, allows_public_repositories: false },
    { id: 2, name: 'Production deployment runners', visibility: 'selected', default: false, inherited: true, allows_public_repositories: true },
  ],
  InspectRunner: () => ({ ...runners[0], version: '2.330.0', ephemeral: false, labels: [{ id: 1, name: 'self-hosted', type: 'read-only' }] }),
  RunnerDefaults: () => ({
    name: 'build-host', os: 'linux', base: '/opt/github-runner-manager', supported: true,
    docker: { installed: true, mode: 'rootful', supported: true, grant: 'Adds the runner user to the docker group.', rootless: true },
  }),
  PlanRunnerRemoval: ([name]) => [
    { title: 'Running job', detail: name === 'linux-build-01' ? 'A job is running now' : 'None' },
    { title: 'User', detail: name === 'shared-runner' ? 'Keep builder: other runners use it (linux-build-02)' : 'Keep the user' },
  ],
  PlanRunnerControl: ([name, action]) => [
    ...(['stop', 'restart', 'repair'].includes(String(action)) ? [{ title: 'Running job', detail: name === 'linux-build-01' ? 'A job is running now' : 'None' }] : []),
    { title: 'Action', detail: { start: 'Start the service now; start-at-boot stays as it is', stop: 'Stop the service now; start-at-boot stays as it is',
      restart: 'Stop and start the service', enable: 'Start at boot; the service keeps its current running state',
      disable: 'Do not start at boot; the service keeps running until stopped', repair: 'Reapply user, folders, access and the service' }[String(action)] ?? String(action) },
  ],
  PlanRunnerRename: ([name, to]) => [
    { title: 'Running job', detail: name === 'linux-build-01' ? 'A job is running now' : 'None' },
    { title: 'GitHub', detail: `Registers ${to} and removes ${name} there. GitHub gives it a new runner ID; earlier jobs keep the old name` },
    { title: 'User and access', detail: `ghr-${name} stays, with its folders, Docker access and tools` },
  ],
  RenameRunner: () => ({ steps: [] }),
  PlanRunnerUser: ([name, user, create]) => [
    { title: 'Running job', detail: name === 'linux-build-01' ? 'A job is running now' : 'None' },
    { title: 'Operating-system user', detail: create ? `Create ${user}: not an administrator` : `Use ${user}` },
    { title: 'Work folder', detail: `/opt/github-runner-manager/work/${name} is deleted and made again, empty, for ${user}` },
    { title: 'GitHub', detail: 'The registration, labels and settings stay; no token is needed' },
  ],
  ChangeRunnerUser: () => ({ steps: [] }),
  PlanReconfigure: ([want]) => [
    { title: 'Running job', detail: 'None' },
    { title: 'Docker for jobs', detail: `No Docker becomes ${(want as { docker_rootful?: boolean }).docker_rootful ? 'Docker of this computer (rootful)' : 'Rootless Docker'}`, risk: 'Jobs can control the computer through Docker: this equals administrator rights' },
    { title: 'GitHub', detail: 'Registers again with https://github.com/octo/other: it stays after a job, automatic updates on. It gets a new runner ID, and is refused if another runner there is named linux-build-01' },
  ],
  ReconfigureRunner: () => ({ steps: [] }),
  PlanEditUser: ([to]) => [
    { title: 'Running job of shared-runner', detail: 'None' },
    { title: 'Profile', detail: `Restricted becomes Standard: SSH and SFTP logins as ${(to as { user: string }).user} are no longer refused, and the service has no sandbox`, risk: 'Jobs can reach more of this computer' },
    { title: 'Runners', detail: 'shared-runner get these settings, and their services restart' },
  ],
  EditUser: () => ({ steps: [] }),
  PlanRunnerClean: ([name]) => [
    { title: 'Running job', detail: 'None' },
    { title: 'Deleted', detail: `Checkouts, downloaded actions and temporary files in /opt/github-runner-manager/work/${name}`, risk: 'Files a job left there on purpose are deleted too' },
    { title: 'Kept', detail: `The tool cache in /opt/github-runner-manager/work/${name}/_tool, the registration and all settings` },
  ],
  CleanRunner: () => 'Freed 3.2 GiB',
  PlanRunnerRegister: ([name]) => [
    { title: 'Running job', detail: 'None' },
    { title: 'Register', detail: `${name} registers again with https://github.com/octo/app; a runner GitHub still has under this name is replaced` },
    { title: 'Kept', detail: 'Files, work folder, user, access and settings' },
  ],
  RegisterRunner: () => ({ steps: [] }),
  Background: () => ({ notify: true, at_login: false }),
  WatchedComputers: () => ({}),
  WatchComputers: () => null,
  AlertChannels: () => ({ webhook: '', mail: null }),
  ScheduleClean: ([, days]) => ({ clean_days: days }),
  BackupSchedule: () => ({ folder: '', days: 0, keep: 0, last: null, error: '' }),
  ScheduleBackup: ([schedule]) => schedule,
  Serving: () => ({}),
  ServeRunner: ([name, , , scale]) => ({ [String(name)]: { scale, state: 'Waiting for authorization', error: '', running: true } }),
  StopServing: () => null,
  Toolchains: () => ({
    store: [], pins: [{ runner: 'linux-build-01', tool: 'node', spec: '22' }],
    attached: [{ runner: 'linux-build-01', tool: 'node', version: '22.11.0', mode: 'link' }],
    history: [{ time: '2026-12-04T10:00:00Z', action: 'install', runner: 'linux-build-01', tool: 'node', to: '22.11.0' }],
  }),
  ToolVersions: () => ['22.12.0', '22.11.0'],
  ChangeToolchain: () => ({ store: null, attached: null, pins: null, history: null }),
  Access: () => ({ grants: [{ role: 'operator', kind: 'group', name: 'ci', id: '1001' }] }),
  Audit: ([action]) => action === 'verify' ? JSON.stringify({ entries: 2, first_seq: 1, head: 'abc123', ok: true }) : JSON.stringify([
    { seq: 2, time: '2026-12-04T11:00:00Z', actor: 'sam', op: 'control', runner: 'linux-build-01', detail: 'restart', result: 'ok' },
    { seq: 1, time: '2026-12-04T10:00:00Z', actor: 'sam', op: 'remove', runner: 'old', error: 'a job is running', result: 'failed' },
  ]),
  PlanFleet: ([text]) => text ? { plan: [{ runner: 'build-02', action: 'add' }, { runner: 'linux-build-01', action: 'unchanged' }] } : { file: '{"runners": [{"name": "linux-build-01"}]}' },
  ApplyFleet: () => ({ plan: [{ runner: 'build-02', action: 'add' }], error: '' }),
  WorkflowRuns: () => [
    { id: 11, name: 'CI', display_title: 'Fix the build', status: 'completed', conclusion: 'failure', head_branch: 'main', event: 'push', html_url: 'https://github.com/octo/app/actions/runs/11', created_at: '2026-12-04T10:00:00Z', run_attempt: 2 },
    { id: 12, name: 'Release', display_title: 'Release 2', status: 'in_progress', conclusion: '', head_branch: 'release', event: 'workflow_dispatch', html_url: 'https://github.com/octo/app/actions/runs/12', created_at: '2026-12-04T11:00:00Z', run_attempt: 1 },
  ],
  DispatchWorkflow: () => 13,
  ChangeWorkflowRun: () => null,
  RunnerUsage: ([name]) => ({ processes: 14, cpu_percent: 183.4, memory_bytes: 2.6 * 1024 ** 3, folders: [
    { path: `/opt/github-runner-manager/runners/${name}`, bytes: 0.9 * 1024 ** 3 }, { path: `/opt/github-runner-manager/work/${name}`, bytes: 7.4 * 1024 ** 3 },
  ] }),
  LocalRunners: () => localRunners,
  ParseRunnerTarget: ([url, name]) => {
    const match = /^https:\/\/(github\.com)\/([^/]+)(?:\/([^/]+))?$/.exec(String(url));
    if (!match) throw new Error('enter an https:// GitHub URL such as https://github.com/OWNER/REPO');
    const repo = Boolean(match[3]);
    return {
      target: { host: match[1], scope: repo ? 'repo' : 'org', name: repo ? match[2] + '/' + match[3] : match[2] },
      url, settings_url: url + '/settings/actions/runners/new', permission: 'Classic token: repo', default_user: 'ghr-' + String(name),
    };
  },
  PreviewRunner: ([request]) => ({
    supported: true, dependencies: ['libicu'], docker: { installed: true, mode: 'rootful', supported: true, grant: '' },
    review: [
      { title: 'GitHub target', detail: 'repository ' + (request as { target: { name: string } }).target.name + ' on github.com' },
      { title: 'Runner', detail: (request as { name: string }).name + ', default labels only' },
      { title: 'Operating-system user', detail: 'Create ' + (request as { user: string }).user + ': not an administrator' },
      { title: 'Docker', detail: 'No access' },
    ],
  }),
  AddRunner: ([request]) => ({ request, steps: [], registered: true, installed: true }),
  RemoveRunner: () => ({ steps: [] }),
};

export const localRunners = [
  {
    record: {
      request: { target: { host: 'github.com', scope: 'repo', name: longRepository }, name: 'linux-build-01', user: 'ghr-linux-build-01', create_user: true, start_at_boot: true },
      owner_uid: 501, user_created: true, workspace_created: true, registered: true, installed: true, steps: [], updated: '2026-12-04T10:00:00Z',
      controls: [
        { name: 'SSH and SFTP login', available: true, enforced: true, detail: 'sshd refuses members of ghrm-nologin, checked with sshd -T' },
        { name: 'Outbound network', available: true, enforced: false, detail: 'the nftables rule for ghr-linux-build-01 is not loaded' },
      ],
    },
    service: { installed: true, running: true, start_at_boot: true, busy: true },
    github: { id: 7, name: 'linux-build-01', os: 'Linux', status: 'online', busy: true, labels: [{ id: 1, name: 'self-hosted', type: 'read-only' }] },
  },
  {
    record: {
      request: { target: { host: 'github.com', scope: 'org', name: 'platform' }, name: 'shared-runner', user: 'builder', create_user: false, start_at_boot: false },
      owner_uid: 501, user_created: false, workspace_created: false, registered: false, installed: false, steps: [], updated: '2026-12-04T10:00:00Z',
    },
    service: { installed: false, running: false, start_at_boot: false, busy: false },
    problem: 'Setup did not finish. Retry or remove it',
  },
];

// What the helper reports while a call made with WhenIdle waits, under the id that call was given.
export const waitStep = (page: Page, id: unknown, status: 'running' | 'done') => page.evaluate(([runner, state]) =>
  window.dispatchEvent(new CustomEvent('runner:progress', { detail: JSON.stringify({ runner, step: { name: 'wait', status: state } }) })), [id, status] as const);

// A runner without a job, and one GitHub has deleted.
export const idleRunner = { ...localRunners[0], service: { ...localRunners[0].service, busy: false } };
export const droppedRunner = { ...idleRunner, github: undefined, problem: 'GitHub: GitHub has no runner named linux-build-01 at https://github.com/' + longRepository };

type Overrides = Record<string, (args: unknown[]) => unknown>;

export async function mockBackend(page: Page, overrides: Overrides = {}) {
  const handlers = { ...fixtures, ...overrides };
  await page.route('**/cancel', (route) => route.fulfill({ status: 200, contentType: 'application/json', body: 'null' }));
  await page.route('**/call', async (route) => {
    const body = route.request().postDataJSON() as { method: string; args: unknown[] };
    let { method: name, args } = body;
    // A call for another computer carries the method and arguments it stands for.
    if (name === 'OnComputer' && !handlers.OnComputer) [, name, args] = args as [string, string, unknown[]];
    // So does a call that first waits for a job.
    if (name === 'WhenIdle' && !handlers.WhenIdle) [, name, args] = args as [string, string, unknown[]];
    const handler = handlers[name];
    if (!handler) return route.fulfill({ status: 200, contentType: 'application/json', body: 'null' });
    try {
      return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(await handler(args) ?? null) });
    } catch (error) {
      return route.fulfill({ status: 500, contentType: 'application/json', body: JSON.stringify({ message: String(error) }) });
    }
  });
}

export const viewports = {
  minimum: { width: 760, height: 520 },
  default: { width: 1120, height: 760 },
  wide: { width: 1680, height: 1050 },
} as const;

export const test = base.extend<{ app: Page }>({
  app: async ({ page }, use) => {
    await mockBackend(page);
    await use(page);
  },
});

export { expect };

export async function openView(page: Page, title: string) {
  await page.getByRole('navigation', { name: 'Workspace' }).getByRole('button', { name: title, exact: true }).click();
  await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible();
}

// Every visible element must stay inside the window and the page itself must not scroll.
export const backgrounds = { light: 'rgb(255, 255, 255)', dark: 'rgb(22, 22, 22)' } as const;

export async function layoutProblems(page: Page, scheme: keyof typeof backgrounds) {
  return page.evaluate((expected) => {
    const problems: string[] = [];
    const root = document.scrollingElement ?? document.documentElement;
    if (root.scrollWidth > root.clientWidth + 1) problems.push(`page scrolls horizontally (${root.scrollWidth} > ${root.clientWidth})`);
    if (root.scrollHeight > root.clientHeight + 1) problems.push(`page scrolls vertically (${root.scrollHeight} > ${root.clientHeight})`);
    for (const element of [document.documentElement, document.body, document.querySelector('main')]) {
      const colour = element && getComputedStyle(element).backgroundColor;
      if (colour !== expected) problems.push(`${element?.tagName ?? 'main'} background ${colour} is not the theme background ${expected}`);
    }
    return problems;
  }, backgrounds[scheme]);
}

// Carbon shows a menu before it moves it into place, so this waits for a position that fits.
export async function withinViewport(page: Page, selector: string) {
  await expect(async () => {
    const box = await page.locator(selector).first().boundingBox();
    const size = page.viewportSize();
    expect(box, `${selector} is rendered`).not.toBeNull();
    if (!box || !size) return;
    expect(box.x, `${selector} left edge`).toBeGreaterThanOrEqual(-1);
    expect(box.y, `${selector} top edge`).toBeGreaterThanOrEqual(-1);
    expect(box.x + box.width, `${selector} right edge`).toBeLessThanOrEqual(size.width + 1);
    expect(box.y + box.height, `${selector} bottom edge`).toBeLessThanOrEqual(size.height + 1);
  }).toPass({ timeout: 3000 });
}

// Axe measures colours as drawn: wait until Carbon's transitions (a button turning enabled) have finished.
export async function axe(page: Page, label: string) {
  await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
  const result = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa']).analyze();
  expect(result.violations.map((violation) => `${violation.id}: ${violation.nodes.map((node) => node.target.join(' ')).join(', ')}`), label).toEqual([]);
}

// Records saved by an older version for a GitHub Enterprise host: kept, flagged, never contacted.
export const legacyAccount = { id: '9f8e7d6c-0000-4000-8000-000000000009', login: 'carol', github_id: 9, host: 'ghe.example.com', method: 'pat' };
export const legacyRunner = {
  record: {
    request: { target: { host: 'ghe.example.com', scope: 'repo', name: 'octo/legacy-app' }, name: 'ghes-runner', user: 'ghr-ghes-runner', create_user: true, start_at_boot: true },
    owner_uid: 501, user_created: true, workspace_created: true, registered: true, installed: true, steps: [], updated: '2026-12-04T10:00:00Z',
  },
  service: { installed: true, running: true, start_at_boot: true, busy: false },
  problem: 'https://ghe.example.com/octo/legacy-app: ghe.example.com is a GitHub Enterprise host; GitHub Runner Manager now manages github.com only and never contacts that host (see docs/migration.md)',
};
