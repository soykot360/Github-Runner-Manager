import { Call } from '@wailsio/runtime';

export type Account = { id: string; login: string; github_id: number; host?: string; method?: string; display_name?: string; default?: boolean };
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
  checkDatabase: () => Call.ByName(service + '.CheckDatabase') as Promise<void>,
  accounts: () => Call.ByName(service + '.Accounts') as Promise<Account[]>,
  browserConfigured: () => Call.ByName(service + '.BrowserAuthorizationConfigured') as Promise<boolean>,
  browserStart: (privateRepos: boolean) => Call.ByName(service + '.StartBrowserAuthorization', privateRepos) as NativeCall<DevicePrompt>,
  browserFinish: (id: string) => Call.ByName(service + '.FinishBrowserAuthorization', id) as NativeCall<Account>,
  cliSessions: () => Call.ByName(service + '.CLISessions') as Promise<CLISession[]>,
  connectCLI: (host: string, login: string) => Call.ByName(service + '.ConnectCLI', host, login) as Promise<Account>,
  add: (token: string) => Call.ByName(service + '.AddAccount', token) as Promise<Account>,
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
};
