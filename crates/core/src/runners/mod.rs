//! Self-hosted runners on this computer: setup, service, access, updates and
//! removal, performed by a privileged helper.
mod adopt;
mod audit;
mod autoscale;
mod backup;
mod care;
mod change_user;
mod filter;
mod fleet;
mod host;
mod ipc;
mod jit;
mod lifecycle;
mod maintenance;
#[cfg_attr(windows, path = "native_windows/mod.rs")]
#[cfg_attr(unix, path = "native_unix/mod.rs")]
mod native;
mod paths;
mod preflight;
mod process;
mod rbac;
mod record;
mod rename;
mod request;
mod service;
mod settings;
mod setup;
mod shared;
#[cfg(unix)]
mod share;
#[cfg(windows)]
mod share {
    //! Runners on Windows keep private copies of GitHub's files.
    use tokio_util::sync::CancellationToken;

    pub(super) fn share_runner_files(_: &CancellationToken, _: &str, _: &str) -> anyhow::Result<()> {
        Ok(())
    }

    pub(super) fn prune_shared_files(_: &CancellationToken) -> anyhow::Result<()> {
        Ok(())
    }
}
mod target;
mod sync;
#[cfg(test)]
mod tests;
mod toolchains;
mod usage;

pub use adopt::{RunnerSettings, adopt_request, read_runner_folder};
pub use audit::{AuditEntry, AuditReport};
pub use autoscale::{AutoScale, autoscale_host};
pub use backup::{MAX_STATE_FILE, RestoreReport, StateBackup, is_legacy_state_backup, open_state_backup, seal_state_backup};
pub use care::{clean_host, plan_clean, plan_register, register_host, when_idle};
pub use fleet::{FleetChange, apply_fleet, export_fleet, parse_fleet, plan_fleet};
pub use host::{Account, DockerInfo, Host, ServiceState};
pub use ipc::{HelperRequest, HelperResult, UNATTENDED, serve, set_helper_command};
#[cfg(unix)]
pub(crate) use ipc::unattended;
pub use lifecycle::{clone_request, plan_update};
pub use filter::filter;
pub use maintenance::{BackupSchedule, backup_schedule, maintain, schedule_backup_host, schedule_clean_host};
pub use native::{host as native_host, hostname};
#[cfg(windows)]
pub(crate) use native::known_folder;
pub(crate) use paths::resolve;
pub use preflight::{Check, Disk, Health, Memory, host_health, preflight};
pub use rbac::{AccessGrant, AccessPolicy, AccessView};
pub use record::{
    AppliedGrant, CANCELLED, DONE, DamagedJournal, DependenciesUnknown, FAILED, Incomplete, Isolation, PENDING, Person, RUNNING, Record, RootlessState, SKIPPED, Step, is_missing,
    list, list_strict, load_record,
};
pub use rename::{MAX_JOBS, PreparedRename, ScalePlan, has_copies, plan_rename, plan_scale, prepare_rename, remove_copy, rename_host, renamed_request};
pub use request::{FolderGrant, OUTBOUND_SITES, OUTBOUND_WEB, READ_ONLY, READ_WRITE, RESTRICTED, Request, ReviewItem, STANDARD, base, default_user, default_workspace, install_dir, own_label, service_name};
pub use service::*;
pub use settings::{delete_left_registration, edit_user_host, leaves_registration, plan_edit_user, registers_again};
pub use sync::{Synced, change_user_host, needs_github, plan_change_user, plan_sync, sync, sync_host, synced};
pub use setup::{RemoveOptions, grant_problem, redact};
pub use target::{Target, parse_target};
pub use usage::{FolderUse, Usage, runner_usage};
pub use toolchains::{AttachedTool, StoredTool, ToolEvent, ToolPin, ToolRequest, ToolState, load_tool_state, tool_platform};

/// Receives steps as they happen.
pub type Progress<'a> = &'a (dyn Fn(Step) + Send + Sync);

fn note(progress: Progress, name: &str, detail: impl Into<String>) {
    progress(Step { name: name.into(), status: RUNNING.into(), detail: detail.into() });
}
