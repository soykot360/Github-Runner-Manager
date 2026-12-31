//! What one runner uses now: its processes with those of its job, and its folders.
use super::care::{folder_size, open_workspace};
use super::native;
use super::ipc::{HelperRequest, call};
use super::record::load_record;
use super::request::{first_set, install_dir};
use super::service::decoded;
use anyhow::Result;
use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub processes: usize,
    /// 100 is one processor core.
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub folders: Vec<FolderUse>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderUse {
    pub path: String,
    pub bytes: u64,
}

/// Reads the usage in this process; other users' processes and folders need its rights.
pub(super) fn usage(name: &str, owner: i64) -> Result<Usage> {
    let record = load_record(name)?;
    record.check_owner(owner)?;
    let installed = install_dir(name);
    let work = first_set(&record.workspace, &record.request.workspace_for()).to_owned();
    let mut usage = processes_of(&installed)?;
    if let Ok(folder) = native::open_folder(&installed) {
        usage.folders.push(FolderUse { bytes: folder_size(&Dir::from_std_file(folder)), path: installed.clone() });
    }
    // A folder inside the other one is already counted. On Windows a job could put a link in place of one outside the app's own.
    if !Path::new(&work).starts_with(&installed)
        && (cfg!(unix) || record.request.workspace.is_empty())
        && let Some(account) = native::host().lookup_user(&record.request.user)?
        && let Ok(folder) = open_workspace(&work, &account)
    {
        usage.folders.push(FolderUse { bytes: folder_size(&folder), path: work });
    }
    Ok(usage)
}

/// The processes that run in or from folder, and everything they started.
fn processes_of(folder: &str) -> Result<Usage> {
    let what = ProcessRefreshKind::nothing().with_cpu().with_memory().with_cmd(UpdateKind::Always).with_cwd(UpdateKind::Always).with_exe(UpdateKind::Always).without_tasks();
    let mut system = System::new()?;
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    std::thread::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL * 2); // the load is what happens between two looks
    system.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
    let inside = |path: &Path| path.starts_with(folder);
    let all = system.processes();
    let mut found: HashSet<Pid> = all.iter().filter(|(_, p)| p.cwd().is_some_and(inside) || p.exe().is_some_and(inside) || p.cmd().iter().any(|part| inside(Path::new(part)))).map(|(id, _)| *id).collect();
    found.remove(&Pid::from_u32(std::process::id()));
    loop {
        let before = found.len();
        found.extend(all.iter().filter(|(_, p)| p.parent().is_some_and(|parent| found.contains(&parent))).map(|(id, _)| *id).collect::<Vec<_>>());
        if found.len() == before {
            break;
        }
    }
    let found = found.iter().filter_map(|id| all.get(id));
    Ok(found.fold(Usage::default(), |sum, p| Usage { processes: sum.processes + 1, cpu_percent: sum.cpu_percent + p.cpu_usage(), memory_bytes: sum.memory_bytes + p.memory(), ..sum }))
}

/// What a runner uses, through the helper.
pub async fn runner_usage(cancel: &CancellationToken, name: &str) -> Result<Usage> {
    decoded(call(cancel, HelperRequest::new("usage", name), &|_| {}).await?)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn a_runner_uses_what_its_processes_use() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().canonicalize().unwrap();
        assert_eq!(processes_of(folder.to_str().unwrap()).unwrap(), Usage::default());
        // The second one runs elsewhere, as the steps of a job do.
        let mut shell = Command::new("sh").args(["-c", "(cd / && exec sleep 30) & wait"]).current_dir(&folder).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let used = processes_of(folder.to_str().unwrap()).unwrap();
        let children = Command::new("pkill").args(["-P", &shell.id().to_string()]).status();
        shell.kill().unwrap();
        shell.wait().unwrap();
        children.unwrap();
        assert!(used.processes == 2 && used.memory_bytes > 0, "{used:?}");
    }
}
