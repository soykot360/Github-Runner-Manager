import { Call } from '@wailsio/runtime';

export type Account = { id: string; login: string; github_id: number; host?: string; method?: string; display_name?: string; default?: boolean };
export type AppInstallation = { id: number; account: { login: string; id: number }; target_type: string; repository_selection: string };
export type AppChoice = { app: { id: number; slug: string; name: string }; installations: AppInstallation[] };
export type DevicePrompt = {id: string; user_code: string; expires_at: string};
type NativeCall<T> = ReturnType<typeof Call.ByName> & Promise<T>;
export type CLISession = {host: string; login: string; state: string; active: boolean};
export type View = 'local' | 'accounts' | 'computers' | 'runners' | 'operations' | 'updates';
export type InventoryView = 'repositories' | 'organizations' | 'runners' | 'groups';
export type InventoryItem = {
  id: number;
  full_name?: string;
  login?: string;
  name?: string;
  private?: boolean;
  os?: string;
  status?: string;
  busy?: boolean;
  version?: string;
  labels?: {name: string; type?: string}[];
};
export type RunnerDetails = {
  id: number;
  name: string;
  os: string;
  status: string;
  busy: boolean;
  ephemeral?: boolean;
  version?: string;
  labels: {id: number; name: string; type: string}[];
};

export type AccessReport = {
  user: {login: string; id: number};
  expires_at?: string;
  capabilities: {feature: string; status: string; required?: string; detail?: string}[];
};

export type UpdatePreferences = {channel: string; hours: number};
export type UpdateResult = {
  current: string; channel: string; status: string; checked: string; version?: string;
  source_commit?: string; published?: string; notes?: string; release_url?: string; native_signing?: string;
  artifact?: {name: string; size: number; platform: string; sha256: string};
  artifact_verified: boolean; path?: string;
};

// host is github.com for every supported target; another value marks a legacy record kept for recovery.
export type RunnerTarget = {host: string; scope: 'repo' | 'org' | 'enterprise'; name: string};
export type FolderGrant = {path: string; access: 'read' | 'write'};
export type RunnerRequest = {
  target: RunnerTarget; name: string; labels?: string[]; group?: string; ephemeral?: boolean; disable_update?: boolean;
  user: string; create_user: boolean; workspace?: string; folders?: FolderGrant[]; docker?: boolean; start_at_boot: boolean;
  profile?: '' | 'restricted' | 'standard'; docker_rootful?: boolean; outbound?: '' | 'web'; jit?: boolean; adopt_from?: string;
  env?: Record<string, string>; cpu_percent?: number; memory_mb?: number; // the limits need Linux
  replace?: boolean; // take over the name from a runner GitHub already has; never saved
};
export type DockerInfo = {installed: boolean; mode: string; grant: string; supported: boolean; reason?: string; rootless: boolean; rootless_reason?: string};
export type Isolation = {name: string; available: boolean; enforced: boolean; detail: string};
export type RunnerDefaults = {name: string; os: string; base: string; docker: DockerInfo; supported: boolean; reason?: string; runner_version?: string};
export type TargetInfo = {target: RunnerTarget; url: string; settings_url: string; permission: string; default_user?: string};
export type ReviewItem = {title: string; detail: string; risk?: string};
export type RunnerPlan = {review: ReviewItem[]; dependencies: string[]; docker: DockerInfo; supported: boolean; reason?: string};
export type SetupStep = {name: string; status: 'pending' | 'running' | 'done' | 'failed' | 'cancelled' | 'skipped'; detail?: string};
export type RunnerRecord = {
  request: RunnerRequest; owner_uid: number; user_created: boolean; workspace_created: boolean;
  grants?: {path: string; access: string; traverse?: string[]}[]; docker_group_added?: boolean;
  rootless?: {subids?: string; linger?: boolean}; controls?: Isolation[];
  registered: boolean; installed: boolean; runner_version?: string; previous_runner_version?: string; steps: SetupStep[]; updated: string;
  left?: string[]; // what a forced removal could not undo
};
export type LocalRunner = {
  record: RunnerRecord;
  service: {installed: boolean; running: boolean; start_at_boot: boolean; busy: boolean};
  github?: RunnerDetails;
  problem?: string;
};
export type RemoveOptions = {unregister: boolean; delete_workspace: boolean; delete_user: boolean; force: boolean};
// The copies to add or remove for a number of jobs at the same time, and the numbered name for the runner itself.
export type RunnerScale = {add: RunnerRequest[]; remove: string[]; rename?: string; review: ReviewItem[]};
export type Job = {id: number; name: string; status: string; conclusion?: string; workflow_name?: string; head_branch?: string; started_at?: string; completed_at?: string; html_url?: string};

export type Check = {name: string; ok: boolean; detail: string};
export type Health = {
  time: string; memory: {total_bytes: number; available_bytes: number; unavailable?: string}; load_1m: number; cpus: number;
  disks: {path: string; free_bytes: number; total_bytes: number}[]; runners: LocalRunner[]; alerts: Check[];
};
export type Background = {notify: boolean; at_login: boolean};
export type HelperResult = {error?: string; text?: string};
export type RestoreReport = {format: string; restored: string[] | null; skipped?: Record<string, string>; access_policy: string};
export type RunnerStateResult = {path: string; runners?: number; report?: RestoreReport};
export type AdoptCandidate = {request: RunnerRequest; busy: boolean; checked: boolean};

const service = 'github.com/soykot360/Github-Runner-Manager/internal/desktopbackend.Console';

// The computer whose runners are shown: '' is this one, anything else is an SSH address.
let computer = '';
let computerName = ''; // for people only; calls always go to the address
export function selectComputer(address: string, name: string) { computer = address; computerName = name; }
export const currentAddress = () => computer;
export const here = () => computerName || 'this computer';
// Names another computer in a confirmation; on this one nothing needs saying.
export const onComputer = () => computer && ' on ' + computerName;
export const authorizes = () => computer ? `Changes are made on ${computerName} as root or with sudo.` : 'You authorize as an administrator.';

// While a change runs the computer can't be switched, so its result and progress stay on screen.
const changes = new Set(['AddRunner', 'RemoveRunner', 'ReconfigureRunner', 'ControlRunner', 'RepairRunner', 'UpdateRunner', 'BulkRunners', 'RenameRunner', 'RegisterRunner', 'CleanRunner', 'WhenIdle',
  'InstallRunnerDependencies', 'RunnerState']);
let changing = 0;
const watchers = new Set<() => void>();
export const watchChanges = (update: () => void) => { watchers.add(update); return () => { watchers.delete(update); }; };
export const isChanging = () => changing > 0;
// Told when a change finishes or fails, because one that fails may have changed something too.
const finished = new Set<() => void>();
export const watchFinished = (refresh: () => void) => { finished.add(refresh); return () => { finished.delete(refresh); }; };
const announce = () => finished.forEach((refresh) => refresh());
function count(step: number) { changing += step; watchers.forEach((update) => update()); }

const on = (address: string, method: string, ...args: unknown[]) => {
  const call = address ? Call.ByName(service + '.OnComputer', address, method, args) : Call.ByName(service + '.' + method, ...args);
  if (changes.has(method)) {
    count(1);
    const done = () => { count(-1); announce(); };
    call.then(done, done);
  }
  return call;
};
const changeOnGitHub = (method: string, ...args: unknown[]) => {
  const call = Call.ByName(service + '.' + method, ...args);
  call.then(announce, announce);
  return call;
};
// Calls that act on a computer go to the chosen one. Accounts and settings always stay on this one.
const host = (method: string, ...args: unknown[]) => on(computer, method, ...args);

// With wait (an id from useWaiting), the change starts once the runner's job has finished; cancelling the call stops waiting.
const change = (wait: string, method: string, ...args: unknown[]) => wait ? host('WhenIdle', wait, method, args) : host(method, ...args);

export const api = {
  probeCredential: (token: string, scope: string, owner: string, repo: string) =>
    Call.ByName(service + '.ProbeCredential', token, scope, owner, repo) as Promise<AccessReport>,
  probeAccount: (id: string, scope: string, owner: string, repo: string) =>
    Call.ByName(service + '.ProbeAccount', id, scope, owner, repo) as Promise<AccessReport>,
  updatePreferences: () => Call.ByName(service + '.UpdatePreferences') as Promise<UpdatePreferences>,
  saveUpdatePreferences: (channel: string, hours: number) =>
    Call.ByName(service + '.SaveUpdatePreferences', channel, hours) as Promise<void>,
  checkUpdate: () => Call.ByName(service + '.CheckUpdate') as Promise<UpdateResult>,
  updatePackage: (download: boolean) => Call.ByName(service + '.UpdatePackage', download) as Promise<UpdateResult>,
  installUpdate: (version: string, source: string, digest: string) =>
    Call.ByName(service + '.InstallUpdate', version, source, digest) as Promise<UpdateResult>,
  sshComputers: () => Call.ByName(service + '.SSHComputers') as Promise<string[]>,
  checkComputer: (address: string) => Call.ByName(service + '.OnComputer', address, 'Version', []) as Promise<string>,
  installOnComputer: (address: string, product: 'cli' | 'desktop' | 'installed') => Call.ByName(service + '.InstallOnComputer', address, product) as Promise<string>,
  // For the list of computers, whichever one is chosen; '' is this computer.
  runnersOf: (address: string, accountID: string) => on(address, 'LocalRunners', accountID) as Promise<LocalRunner[] | null>,
  runnerDefaultsOf: (address: string) => on(address, 'RunnerDefaults') as Promise<RunnerDefaults | null>,
  // The version is the one the app there installs; without force, runners with a job are left unchanged.
  updateRunnersOf: (address: string, names: string[], force: boolean) => on(address, 'BulkRunners', 'update', names, force, '') as Promise<HelperResult[] | null>,
  checkComputerUpdate: (address: string) => Call.ByName(service + '.OnComputer', address, 'CheckUpdate', []) as Promise<UpdateResult>,
  installComputerUpdate: (address: string, version: string, source: string, digest: string) =>
    Call.ByName(service + '.OnComputer', address, 'InstallUpdate', [version, source, digest]) as Promise<UpdateResult>,
  version: () => Call.ByName(service + '.Version') as Promise<string>,
  profileBackup: (passphrase: string, restore: boolean) =>
    Call.ByName(service + '.ProfileBackup', passphrase, restore) as Promise<{path: string; restored_profiles: number}>,
  runnerState: (passphrase: string, restore: boolean) =>
    host('RunnerState', passphrase, restore) as Promise<RunnerStateResult>,
  accounts: () => Call.ByName(service + '.Accounts') as Promise<Account[]>,
  browserConfigured: () => Call.ByName(service + '.BrowserAuthorizationConfigured') as Promise<boolean>,
  browserStart: (privateRepos: boolean) => Call.ByName(service + '.StartBrowserAuthorization', privateRepos) as NativeCall<DevicePrompt>,
  browserFinish: (id: string) => Call.ByName(service + '.FinishBrowserAuthorization', id) as NativeCall<Account>,
  cliSessions: () => Call.ByName(service + '.CLISessions') as Promise<CLISession[]>,
  connectCLI: (login: string) => Call.ByName(service + '.ConnectCLI', login) as Promise<Account>,
  add: (token: string) => Call.ByName(service + '.AddAccount', token) as Promise<Account>,
  chooseAppKey: () => Call.ByName(service + '.ChooseAppKey') as Promise<{name: string}>,
  forgetAppKey: () => Call.ByName(service + '.ForgetAppKey') as Promise<void>,
  appInstallations: (appID: number) => Call.ByName(service + '.AppInstallations', appID) as Promise<AppChoice>,
  addApp: (appID: number, installation: number) => Call.ByName(service + '.AddApp', appID, installation) as Promise<Account>,
  rotateAppKey: (id: string) => Call.ByName(service + '.RotateAppKey', id) as Promise<void>,
  rename: (id: string, name: string) => Call.ByName(service + '.RenameAccount', id, name) as Promise<void>,
  setDefault: (id: string) => Call.ByName(service + '.SetDefaultAccount', id) as Promise<void>,
  remove: (id: string) => Call.ByName(service + '.RemoveAccount', id) as Promise<void>,
  rotate: (id: string, token: string) => Call.ByName(service + '.RotateAccount', id, token) as Promise<void>,
  verify: (id: string) => Call.ByName(service + '.VerifyAccount', id) as Promise<{login: string; id: number}>,
  inventory: (id: string, view: InventoryView, scope: string, target: string) =>
    (view === 'groups' ? Call.ByName(service + '.Groups', id, scope, target)
      : Call.ByName(service + '.Inventory', id, view, scope, target)) as Promise<InventoryItem[]>,
  inspectRunner: (id: string, scope: string, target: string, runnerID: string) =>
    Call.ByName(service + '.InspectRunner', id, scope, target, runnerID) as Promise<RunnerDetails>,
  runnerDefaults: () => host('RunnerDefaults') as Promise<RunnerDefaults>,
  parseRunnerTarget: (url: string, name: string) => Call.ByName(service + '.ParseRunnerTarget', url, name) as Promise<TargetInfo>,
  previewRunner: (request: RunnerRequest, accountID: string) => host('PreviewRunner', request, accountID) as Promise<RunnerPlan>,
  // Cancellable: cancelling stops setup before its next step; running it again resumes.
  addRunner: (request: RunnerRequest, accountID: string, token: string) =>
    host('AddRunner', request, accountID, token) as NativeCall<RunnerRecord>,
  localRunners: (accountID: string) => host('LocalRunners', accountID) as Promise<LocalRunner[]>,
  controlRunner: (name: string, action: string, force: boolean, wait = '') => change(wait, 'ControlRunner', name, action, force) as NativeCall<void>,
  repairRunner: (name: string, force: boolean, wait = '') => change(wait, 'RepairRunner', name, force) as NativeCall<RunnerRecord>,
  // Deletes what jobs left in the work folder and says what that freed.
  planRunnerClean: (name: string) => host('PlanRunnerClean', name) as Promise<ReviewItem[]>,
  cleanRunner: (name: string, force: boolean, wait = '') => change(wait, 'CleanRunner', name, force) as NativeCall<string>,
  planRunnerRegister: (name: string) => host('PlanRunnerRegister', name) as Promise<ReviewItem[]>,
  registerRunner: (name: string, accountID: string, token: string, force: boolean) => host('RegisterRunner', name, accountID, token, force) as NativeCall<RunnerRecord>,
  // Describes start, stop, restart, enable, disable or repair before it runs; changes nothing.
  planRunnerControl: (name: string, action: string) => host('PlanRunnerControl', name, action) as Promise<ReviewItem[]>,
  planRunnerUpdate: (name: string, version: string, rollback: boolean) => host('PlanRunnerUpdate', name, version, rollback) as Promise<ReviewItem[]>,
  updateRunner: (name: string, version: string, rollback: boolean, force: boolean, wait = '') => change(wait, 'UpdateRunner', name, version, rollback, force) as NativeCall<RunnerRecord>,
  planRunnerRemoval: (name: string, options: RemoveOptions) => host('PlanRunnerRemoval', name, options) as Promise<ReviewItem[]>,
  removeRunner: (name: string, options: RemoveOptions, accountID: string, token: string) =>
    host('RemoveRunner', name, options, accountID, token) as NativeCall<RunnerRecord>,
  runnerLogs: (name: string) => host('RunnerLogs', name) as Promise<string>,
  runnerDependencies: () => host('RunnerDependencies') as Promise<string[] | null>,
  installRunnerDependencies: () => host('InstallRunnerDependencies') as Promise<string>,
  setRunnerLabels: (accountID: string, scope: string, target: string, runnerID: string, labels: string[]) =>
    changeOnGitHub('SetRunnerLabels', accountID, scope, target, runnerID, labels) as Promise<{id: number; name: string; type: string}[]>,
  deleteRemoteRunner: (accountID: string, scope: string, target: string, runnerID: string) =>
    changeOnGitHub('DeleteRemoteRunner', accountID, scope, target, runnerID) as Promise<void>,
  setRunnerGroup: (accountID: string, scope: string, target: string, groupID: number, runnerID: number, member: boolean) =>
    changeOnGitHub('SetRunnerGroup', accountID, scope, target, groupID, runnerID, member) as Promise<void>,
  runnerJobs: (accountID: string, repository: string, runner: string) =>
    Call.ByName(service + '.RunnerJobs', accountID, repository, runner) as Promise<Job[]>,
  reconfigureRunner: (request: RunnerRequest, accountID: string, force: boolean, wait = '') =>
    change(wait, 'ReconfigureRunner', request, accountID, force) as NativeCall<RunnerRecord>,
  planRunnerRename: (name: string, to: string) => host('PlanRunnerRename', name, to) as Promise<ReviewItem[]>,
  // An account requests both tokens; without one they are pasted from GitHub.
  renameRunner: (name: string, to: string, accountID: string, registration: string, removal: string, force: boolean) =>
    host('RenameRunner', name, to, accountID, registration, removal, force) as NativeCall<RunnerRecord>,
  planRunnerScale: (name: string, jobs: number) => host('PlanRunnerScale', name, jobs) as Promise<RunnerScale>,
  cloneRunnerRequest: (source: string, name: string) => host('CloneRunnerRequest', source, name) as Promise<RunnerRequest>,
  adoptRunnerRequest: (folder: string, accountID: string) => host('AdoptRunnerRequest', folder, accountID) as Promise<AdoptCandidate>,
  bulkRunners: (action: string, names: string[], force: boolean, version: string, wait = '') =>
    change(wait, 'BulkRunners', action, names, force, version) as NativeCall<HelperResult[]>,
  // What the app on this computer does while its window is closed.
  background: () => Call.ByName(service + '.Background') as Promise<Background>,
  setBackground: (value: Background) => Call.ByName(service + '.SetBackground', value) as Promise<void>,
  hostHealth: (accountID: string) => host('HostHealth', accountID) as Promise<Health>,
  preflight: (url: string, workspace: string) => host('Preflight', url, workspace) as Promise<Check[]>,
};

// Profiles and runner records from older versions can name a GitHub Enterprise host. They are kept
// under their original identity for export and local cleanup; nothing here contacts that host.
export const legacyHost = (host?: string) => Boolean(host) && host !== 'github.com';
export const legacyAccount = (account: Account) => legacyHost(account.host);
export const legacyTarget = (target: RunnerTarget) => legacyHost(target.host) || target.scope === 'enterprise';
// A runner whose saved record can't be read: only its name is known, so it can only be removed.
export const damaged = (runner: LocalRunner) => !runner.record.request.target.host;
// Removed, but still listed for the work folder or user it kept.
export const removed = ({ record }: LocalRunner) => {
  const steps = record.steps?.filter((step) => step.name.startsWith('remove: ')) ?? [];
  return !record.installed && steps.length > 0 && steps.every((step) => step.status === 'done' || step.status === 'skipped');
};
// Whether an action now could cancel a job: one runs, or the app can't tell.
export const jobUnknown = (runner: LocalRunner) => Boolean(runner.problem?.startsWith('Could not tell'));
// GitHub answered that it doesn't have this runner any more. Matches FindRemote in internal/runners.
export const droppedByGitHub = (runner: LocalRunner) => runner.record.registered && !runner.record.request.jit && /GitHub has no runner named/.test(runner.problem ?? '');
export const jobAtRisk = (runner: LocalRunner) => runner.service.busy || jobUnknown(runner);
// The app refused because a job started, or may have, after the list was read.
export const needsForce = (error: string) => /or force it/.test(error);
// The name a runner has after a rename that stopped once its files had moved.
export const renamedTo = (error: string) => / is now named (\S+), but/.exec(error)?.[1];
export const accountLabel = (account: Account) => account.display_name ? account.display_name + ' (' + account.login + ')' : account.login;
export const migrationGuide = 'https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/migration.md';
