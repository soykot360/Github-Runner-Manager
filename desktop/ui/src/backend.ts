import { Call } from '@wailsio/runtime';

export type Account = { id: string; login: string; github_id: number; host?: string; method?: string; display_name?: string; default?: boolean };
export type AppInstallation = { id: number; account: { login: string; id: number }; target_type: string; repository_selection: string };
export type AppChoice = { app: { id: number; slug: string; name: string }; installations: AppInstallation[] };
export type DevicePrompt = {id: string; user_code: string; expires_at: string};
type NativeCall<T> = ReturnType<typeof Call.ByName> & Promise<T>;
export type CLISession = {host: string; login: string; state: string; active: boolean};
export type View = 'local' | 'accounts' | 'repositories' | 'organizations' | 'runners' | 'groups' | 'operations' | 'packages' | 'updates';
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
  visibility?: string;
  default?: boolean;
  inherited?: boolean;
  allows_public_repositories?: boolean;
  labels?: {name: string}[];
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
};
export type DockerInfo = {installed: boolean; mode: string; grant: string; supported: boolean; reason?: string; rootless: boolean; rootless_reason?: string};
export type Isolation = {name: string; available: boolean; enforced: boolean; detail: string};
export type RunnerDefaults = {name: string; os: string; base: string; docker: DockerInfo; supported: boolean; reason?: string};
export type TargetInfo = {target: RunnerTarget; url: string; settings_url: string; permission: string; default_user?: string};
export type ReviewItem = {title: string; detail: string; risk?: string};
export type RunnerPlan = {review: ReviewItem[]; dependencies: string[]; docker: DockerInfo; supported: boolean; reason?: string};
export type SetupStep = {name: string; status: 'pending' | 'running' | 'done' | 'failed' | 'cancelled' | 'skipped'; detail?: string};
export type RunnerRecord = {
  request: RunnerRequest; owner_uid: number; user_created: boolean; workspace_created: boolean;
  grants?: {path: string; access: string; traverse?: string[]}[]; docker_group_added?: boolean;
  rootless?: {subids?: string; linger?: boolean}; controls?: Isolation[];
  registered: boolean; installed: boolean; runner_version?: string; previous_runner_version?: string; steps: SetupStep[]; updated: string;
};
export type LocalRunner = {
  record: RunnerRecord;
  service: {installed: boolean; running: boolean; start_at_boot: boolean; busy: boolean};
  github?: RunnerDetails;
  problem?: string;
};
export type RemoveOptions = {unregister: boolean; delete_workspace: boolean; delete_user: boolean; force: boolean};
export type Job = {id: number; name: string; status: string; conclusion?: string; workflow_name?: string; head_branch?: string; started_at?: string; html_url?: string};

export type Check = {name: string; ok: boolean; detail: string};
export type Health = {
  time: string; memory: {total_bytes: number; available_bytes: number; unavailable?: string}; load_1m: number; cpus: number;
  disks: {path: string; free_bytes: number; total_bytes: number}[]; runners: LocalRunner[]; alerts: Check[];
};
export type HelperResult = {error?: string; text?: string};
export type ToolRequest = {action: string; tool: string; spec?: string; runners?: string[]; copy?: boolean; purge?: boolean};
export type ToolState = {
  store: {tool: string; version: string; arch: string; path: string; digest: string; installed: string}[] | null;
  attached: {runner: string; tool: string; version: string; arch: string; mode: string; verified: string}[] | null;
  pins: {runner: string; tool: string; spec: string}[] | null;
  history: {time: string; action: string; runner?: string; tool: string; from?: string; to?: string; detail?: string}[] | null;
};
export type AccessView = {grants: {role: string; kind: string; name: string; id: string}[] | null; sudoers?: string};
export type FleetChange = {runner: string; action: 'add' | 'reconfigure' | 'unchanged' | 'remove' | 'conflict'; detail?: string};
export type WorkflowRun = {id: number; name: string; display_title?: string; status: string; conclusion?: string; head_branch: string; event: string; html_url: string; created_at: string; run_attempt: number};
export type RestoreReport = {format: string; restored: string[] | null; skipped?: Record<string, string>; access_policy: string};
export type RunnerStateResult = {path: string; runners?: number; report?: RestoreReport};
export type AdoptCandidate = {request: RunnerRequest; busy: boolean; checked: boolean};

const service = 'github.com/soykot360/Github-Runner-Manager/internal/desktopbackend.Console';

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
  version: () => Call.ByName(service + '.Version') as Promise<string>,
  profileBackup: (passphrase: string, restore: boolean) =>
    Call.ByName(service + '.ProfileBackup', passphrase, restore) as Promise<{path: string; restored_profiles: number}>,
  runnerState: (passphrase: string, restore: boolean) =>
    Call.ByName(service + '.RunnerState', passphrase, restore) as Promise<RunnerStateResult>,
  checkDatabase: () => Call.ByName(service + '.CheckDatabase') as Promise<void>,
  rotateDatabaseKey: () => Call.ByName(service + '.RotateDatabaseKey') as Promise<void>,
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
  stage: () => Call.ByName(service + '.StageRunner') as Promise<{path: string; version: string}>,
  download: () => Call.ByName(service + '.DownloadRunner') as Promise<{path: string; version: string}>,
  runnerDefaults: () => Call.ByName(service + '.RunnerDefaults') as Promise<RunnerDefaults>,
  parseRunnerTarget: (url: string, name: string) => Call.ByName(service + '.ParseRunnerTarget', url, name) as Promise<TargetInfo>,
  previewRunner: (request: RunnerRequest, accountID: string) => Call.ByName(service + '.PreviewRunner', request, accountID) as Promise<RunnerPlan>,
  // Cancellable: cancelling stops setup before its next step; running it again resumes.
  addRunner: (request: RunnerRequest, accountID: string, token: string) =>
    Call.ByName(service + '.AddRunner', request, accountID, token) as NativeCall<RunnerRecord>,
  localRunners: (accountID: string) => Call.ByName(service + '.LocalRunners', accountID) as Promise<LocalRunner[]>,
  controlRunner: (name: string, action: string, force: boolean) => Call.ByName(service + '.ControlRunner', name, action, force) as Promise<void>,
  repairRunner: (name: string, force: boolean) => Call.ByName(service + '.RepairRunner', name, force) as NativeCall<RunnerRecord>,
  // Describes start, stop, restart, enable, disable or repair before it runs; changes nothing.
  planRunnerControl: (name: string, action: string) => Call.ByName(service + '.PlanRunnerControl', name, action) as Promise<ReviewItem[]>,
  planRunnerUpdate: (name: string, version: string, rollback: boolean) => Call.ByName(service + '.PlanRunnerUpdate', name, version, rollback) as Promise<ReviewItem[]>,
  updateRunner: (name: string, version: string, rollback: boolean, force: boolean) => Call.ByName(service + '.UpdateRunner', name, version, rollback, force) as NativeCall<RunnerRecord>,
  planRunnerRemoval: (name: string, options: RemoveOptions) => Call.ByName(service + '.PlanRunnerRemoval', name, options) as Promise<ReviewItem[]>,
  removeRunner: (name: string, options: RemoveOptions, accountID: string, token: string) =>
    Call.ByName(service + '.RemoveRunner', name, options, accountID, token) as NativeCall<RunnerRecord>,
  runnerLogs: (name: string) => Call.ByName(service + '.RunnerLogs', name) as Promise<string>,
  runnerDependencies: () => Call.ByName(service + '.RunnerDependencies') as Promise<string[] | null>,
  installRunnerDependencies: () => Call.ByName(service + '.InstallRunnerDependencies') as Promise<string>,
  setRunnerLabels: (accountID: string, scope: string, target: string, runnerID: string, labels: string[]) =>
    Call.ByName(service + '.SetRunnerLabels', accountID, scope, target, runnerID, labels) as Promise<{id: number; name: string; type: string}[]>,
  deleteRemoteRunner: (accountID: string, scope: string, target: string, runnerID: string) =>
    Call.ByName(service + '.DeleteRemoteRunner', accountID, scope, target, runnerID) as Promise<void>,
  setRunnerGroup: (accountID: string, scope: string, target: string, groupID: number, runnerID: number, member: boolean) =>
    Call.ByName(service + '.SetRunnerGroup', accountID, scope, target, groupID, runnerID, member) as Promise<void>,
  setGroupRepository: (accountID: string, org: string, groupID: number, repository: string, allowed: boolean) =>
    Call.ByName(service + '.SetGroupRepository', accountID, org, groupID, repository, allowed) as Promise<void>,
  runnerJobs: (accountID: string, repository: string, runner: string) =>
    Call.ByName(service + '.RunnerJobs', accountID, repository, runner) as Promise<Job[]>,
  reconfigureRunner: (request: RunnerRequest, accountID: string, force: boolean) =>
    Call.ByName(service + '.ReconfigureRunner', request, accountID, force) as NativeCall<RunnerRecord>,
  cloneRunnerRequest: (source: string, name: string) => Call.ByName(service + '.CloneRunnerRequest', source, name) as Promise<RunnerRequest>,
  adoptRunnerRequest: (folder: string, accountID: string) => Call.ByName(service + '.AdoptRunnerRequest', folder, accountID) as Promise<AdoptCandidate>,
  // Cancellable: runs until the job count is reached or the call is cancelled.
  superviseJIT: (name: string, accountID: string, jobs: number) => Call.ByName(service + '.SuperviseJIT', name, accountID, jobs) as NativeCall<RunnerRecord>,
  bulkRunners: (action: string, names: string[], force: boolean, version: string) =>
    Call.ByName(service + '.BulkRunners', action, names, force, version) as Promise<HelperResult[]>,
  hostHealth: (accountID: string) => Call.ByName(service + '.HostHealth', accountID) as Promise<Health>,
  preflight: (url: string, workspace: string) => Call.ByName(service + '.Preflight', url, workspace) as Promise<Check[]>,
  toolchainVersions: (tool: string) => Call.ByName(service + '.ToolchainVersions', tool) as Promise<string[]>,
  toolchainState: () => Call.ByName(service + '.ToolchainState') as Promise<ToolState>,
  changeToolchain: (request: ToolRequest) => Call.ByName(service + '.ChangeToolchain', request) as NativeCall<ToolState>,
  audit: (action: string, limit: number) => Call.ByName(service + '.Audit', action, limit) as Promise<string>,
  access: (action: string, role: string, kind: string, name: string) => Call.ByName(service + '.Access', action, role, kind, name) as Promise<AccessView>,
  exportFleet: () => Call.ByName(service + '.ExportFleet') as Promise<string>,
  planFleet: (text: string) => Call.ByName(service + '.PlanFleet', text) as Promise<FleetChange[]>,
  applyFleet: (text: string, accountID: string, force: boolean) => Call.ByName(service + '.ApplyFleet', text, accountID, force) as NativeCall<FleetChange[]>,
  workflowRuns: (accountID: string, repository: string, status: string) =>
    Call.ByName(service + '.WorkflowRuns', accountID, repository, status) as Promise<WorkflowRun[]>,
  dispatchWorkflow: (accountID: string, repository: string, workflow: string, ref: string, inputs: Record<string, string>) =>
    Call.ByName(service + '.DispatchWorkflow', accountID, repository, workflow, ref, inputs) as Promise<number>,
  workflowRunAction: (accountID: string, repository: string, runID: number, action: string) =>
    Call.ByName(service + '.WorkflowRunAction', accountID, repository, runID, action) as Promise<void>,
};

// Profiles and runner records from older versions can name a GitHub Enterprise host. They are kept
// under their original identity for export and local cleanup; nothing here contacts that host.
export const legacyHost = (host?: string) => Boolean(host) && host !== 'github.com';
export const legacyAccount = (account: Account) => legacyHost(account.host);
export const legacyTarget = (target: RunnerTarget) => legacyHost(target.host) || target.scope === 'enterprise';
export const accountLabel = (account: Account) => account.display_name ? account.display_name + ' (' + account.login + ')' : account.login;
export const migrationGuide = 'https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/migration.md';
