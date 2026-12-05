import { Call } from '@wailsio/runtime';

export type Account = { id: string; login: string; github_id: number; host?: string; method?: string; display_name?: string; default?: boolean };
export type AppInstallation = { id: number; account: { login: string; id: number }; target_type: string; repository_selection: string };
export type AppChoice = { app: { id: number; slug: string; name: string }; installations: AppInstallation[] };
export type DevicePrompt = {id: string; user_code: string; expires_at: string};
type NativeCall<T> = ReturnType<typeof Call.ByName> & Promise<T>;
export type CLISession = {host: string; login: string; state: string; active: boolean};
export type View = 'accounts' | 'repositories' | 'organizations' | 'runners' | 'groups' | 'packages' | 'updates';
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

export type RunnerTarget = {host: string; scope: 'repo' | 'org' | 'enterprise'; name: string};
export type FolderGrant = {path: string; access: 'read' | 'write'};
export type RunnerRequest = {
  target: RunnerTarget; name: string; labels?: string[]; group?: string; ephemeral?: boolean; disable_update?: boolean;
  user: string; create_user: boolean; workspace?: string; folders?: FolderGrant[]; docker?: boolean; start_at_boot: boolean;
  profile?: '' | 'restricted' | 'standard'; docker_rootful?: boolean; outbound?: '' | 'web';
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

const service = 'github.com/soykot360/Github-Runner-Manager/internal/desktopbackend.Console';

export const api = {
  probeCredential: (token: string, host: string, scope: string, owner: string, repo: string) =>
    Call.ByName(service + '.ProbeCredential', token, host, scope, owner, repo) as Promise<AccessReport>,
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
  checkDatabase: () => Call.ByName(service + '.CheckDatabase') as Promise<void>,
  rotateDatabaseKey: () => Call.ByName(service + '.RotateDatabaseKey') as Promise<void>,
  accounts: () => Call.ByName(service + '.Accounts') as Promise<Account[]>,
  browserConfigured: () => Call.ByName(service + '.BrowserAuthorizationConfigured') as Promise<boolean>,
  browserStart: (privateRepos: boolean) => Call.ByName(service + '.StartBrowserAuthorization', privateRepos) as NativeCall<DevicePrompt>,
  browserFinish: (id: string) => Call.ByName(service + '.FinishBrowserAuthorization', id) as NativeCall<Account>,
  cliSessions: () => Call.ByName(service + '.CLISessions') as Promise<CLISession[]>,
  connectCLI: (host: string, login: string) => Call.ByName(service + '.ConnectCLI', host, login) as Promise<Account>,
  add: (token: string, host: string) => Call.ByName(service + '.AddAccount', token, host) as Promise<Account>,
  chooseAppKey: () => Call.ByName(service + '.ChooseAppKey') as Promise<{name: string}>,
  forgetAppKey: () => Call.ByName(service + '.ForgetAppKey') as Promise<void>,
  appInstallations: (host: string, appID: number) => Call.ByName(service + '.AppInstallations', host, appID) as Promise<AppChoice>,
  addApp: (host: string, appID: number, installation: number) => Call.ByName(service + '.AddApp', host, appID, installation) as Promise<Account>,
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
  planRunnerUpdate: (name: string, version: string, rollback: boolean) => Call.ByName(service + '.PlanRunnerUpdate', name, version, rollback) as Promise<ReviewItem[]>,
  updateRunner: (name: string, version: string, rollback: boolean, force: boolean) => Call.ByName(service + '.UpdateRunner', name, version, rollback, force) as NativeCall<RunnerRecord>,
  planRunnerRemoval: (name: string, options: RemoveOptions) => Call.ByName(service + '.PlanRunnerRemoval', name, options) as Promise<ReviewItem[]>,
  removeRunner: (name: string, options: RemoveOptions, accountID: string, token: string) =>
    Call.ByName(service + '.RemoveRunner', name, options, accountID, token) as NativeCall<RunnerRecord>,
  runnerLogs: (name: string) => Call.ByName(service + '.RunnerLogs', name) as Promise<string>,
  installRunnerDependencies: () => Call.ByName(service + '.InstallRunnerDependencies') as Promise<string>,
  setRunnerLabels: (accountID: string, host: string, scope: string, target: string, runnerID: string, labels: string[]) =>
    Call.ByName(service + '.SetRunnerLabels', accountID, host, scope, target, runnerID, labels) as Promise<{id: number; name: string; type: string}[]>,
  deleteRemoteRunner: (accountID: string, host: string, scope: string, target: string, runnerID: string) =>
    Call.ByName(service + '.DeleteRemoteRunner', accountID, host, scope, target, runnerID) as Promise<void>,
  setRunnerGroup: (accountID: string, host: string, scope: string, target: string, groupID: number, runnerID: number, member: boolean) =>
    Call.ByName(service + '.SetRunnerGroup', accountID, host, scope, target, groupID, runnerID, member) as Promise<void>,
  setGroupRepository: (accountID: string, host: string, org: string, groupID: number, repository: string, allowed: boolean) =>
    Call.ByName(service + '.SetGroupRepository', accountID, host, org, groupID, repository, allowed) as Promise<void>,
  runnerJobs: (accountID: string, host: string, repository: string, runner: string) =>
    Call.ByName(service + '.RunnerJobs', accountID, host, repository, runner) as Promise<Job[]>,
};
