import { Call } from '@wailsio/runtime';

export type Account = { id: string; login: string; github_id: number };
export type View = 'accounts' | 'repositories' | 'organizations' | 'runners' | 'groups' | 'packages';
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

const service = 'github.com/soykot360/Github-Runner-Manager/internal/desktopbackend.Console';

export const api = {
  version: () => Call.ByName(service + '.Version') as Promise<string>,
  profileBackup: (passphrase: string, restore: boolean) =>
    Call.ByName(service + '.ProfileBackup', passphrase, restore) as Promise<{path: string; restored_profiles: number}>,
  checkDatabase: () => Call.ByName(service + '.CheckDatabase') as Promise<void>,
  accounts: () => Call.ByName(service + '.Accounts') as Promise<Account[]>,
  add: (token: string) => Call.ByName(service + '.AddAccount', token) as Promise<Account>,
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
