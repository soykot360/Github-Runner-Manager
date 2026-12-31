//! Toolchains, just-in-time runners and the checks before setup.
use super::*;
use crate::githubapi::{AccessError, JitConfig, Runner, RunnerGroup};
use crate::runners::change_user::change_user;
use crate::runners::autoscale::{AutoScale, autoscale, wanted};
use crate::runners::jit::supervise;
use crate::runners::maintenance::{BackupSchedule, backup_schedule, maintain_with, schedule_backup, schedule_clean};
use crate::runners::native::{memory, parse_meminfo, parse_vm_stat};
use crate::runners::preflight::{disk_checks, health_with, host_health};
use crate::runners::process::capture;
use crate::runners::record::{list, load_record};
use crate::runners::open_state_backup;
use crate::runners::request::{default_workspace, install_dir};
use crate::runners::service::Status;
use crate::runners::target::Target;
use crate::runners::toolchains::{Change, ToolRequest, change_cache, load_tool_state, tool_cache, tool_store, toolchain};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use jiff::Timestamp;
use std::process::Command;

#[test]
fn a_toolchain_comes_and_goes() {
    let request = setup_base();
    let host = Fake::default();
    host.state().newest_go = "1";
    install(&go(), &host, &request, TOKEN, me(), &quiet).unwrap();
    let change = |action: &str, spec: &str, owner: i64| {
        let wanted = ToolRequest { action: action.into(), tool: "go".into(), spec: spec.into(), runners: vec![request.name.clone()], ..ToolRequest::default() };
        let (state, result) = toolchain(&go(), &host, &wanted, owner, &quiet);
        result.map(|()| state)
    };
    let all = ToolRequest { action: "install".into(), tool: "go".into(), spec: "1.1.0".into(), ..ToolRequest::default() };
    refused(toolchain(&go(), &host, &all, me() + 1000, &quiet).1, "every runner");
    refused(change("install", "1.1.0", me() + 1), "another user");
    let state = change("install", "1.1.0", me()).unwrap();
    let store = |version: &str| format!("{}/go/{version}/x64", tool_store());
    assert!(exists(&format!("{}/bin/go", store("1.1.0"))) && state.attached.len() == 1 && state.attached[0].mode == "link", "{state:?}");
    let cache = format!("{}/go/1.1.0/x64", tool_cache(&load_record(&request.name).unwrap()));
    assert!(host.state().ran.join("\n").contains(&cache), "the runner's tool cache is changed as the runner user");

    change("pin", "1", me()).unwrap();
    host.state().newest_go = "2";
    let state = change("update", "", me()).unwrap();
    assert_eq!(state.attached.len(), 2, "an update installs beside the old version");
    let last = state.history.last().unwrap();
    assert_eq!((last.action.as_str(), last.from.as_str(), last.to.as_str()), ("update", "1.1.0", "1.2.0"));
    let state = change("rollback", "", me()).unwrap();
    assert!(matches!(&state.attached[..], [one] if one.version == "1.1.0"), "{state:?}");
    assert!(change("rollback", "", me()).is_err(), "nothing left to roll back");

    refused(change("remove", "1", me()), "name one exactly: 1.1.0");
    let purge = ToolRequest { action: "remove".into(), purge: true, ..all };
    toolchain(&go(), &host, &purge, 0, &quiet).1.unwrap();
    assert!(!exists(&store("1.1.0")) && exists(&store("1.2.0")), "a purge deletes only the unused shared copy");

    // A runner that is gone doesn't hold on to its toolchains.
    let state = change("install", "1.2.0", me()).unwrap();
    assert!(!state.attached.is_empty() && !state.pins.is_empty(), "{state:?}");
    delete(&host, &request.name, &everything()).unwrap();
    let (state, result) = toolchain(&go(), &host, &ToolRequest { spec: "1.2.0".into(), ..purge }, 0, &quiet);
    result.unwrap();
    assert!(state.attached.is_empty() && state.pins.is_empty() && !exists(&store("1.2.0")), "{state:?}");
    // An empty list is null, in the file too, and reads back as empty.
    let shown = serde_json::to_value(&state).unwrap();
    assert!(shown["pins"].is_null() && shown["history"].is_array(), "{shown}");
    assert_eq!(load_tool_state().unwrap(), state);
}

#[test]
fn the_tool_cache_scripts() {
    setup_base();
    let store = format!("{}/x64", scratch("store"));
    put(&format!("{store}/bin/tool"), "x");
    let cached = format!("{}/_tool/go/1.1.0/x64", scratch("runner"));
    let change = |change| {
        // As the person running the tests.
        let host = Fake::default();
        change_cache(&go(), &host, &Account::default(), change, &cached, &store).unwrap();
        let mut command = Command::new("/bin/sh");
        command.args(&host.state().args);
        capture(command, &go(), None).unwrap();
    };
    for (mode, link) in [(Change::Link, true), (Change::Copy, false)] {
        change(mode);
        assert_eq!(std::fs::symlink_metadata(&cached).unwrap().is_symlink(), link);
        assert!(exists(&format!("{cached}/bin/tool")) && exists(&format!("{cached}.complete")), "setup-* actions need the marker");
    }
    change(Change::Link);
    change(Change::Remove);
    assert!(!exists(&cached) && exists(&format!("{store}/bin/tool")), "removing a link must never touch the shared copy");
}

#[derive(Clone, Default)]
struct FakeJit {
    generated: Arc<Mutex<Vec<String>>>,
    deleted: Arc<Mutex<Vec<String>>>,
    seen: Arc<Mutex<BTreeSet<String>>>,
    /// The files the next configuration carries, instead of a runner's three.
    files: Arc<Mutex<Option<(&'static str, &'static str)>>>,
    /// The credential ran out.
    expired: Arc<Mutex<bool>>,
    /// How many jobs wait at each look.
    waits: Arc<Mutex<std::vec::IntoIter<usize>>>,
}

impl JitApi for FakeJit {
    fn generate(&self, _: &CancellationToken, _: &Target, name: &str, group: i64, labels: &[String], _: &str) -> Result<JitConfig> {
        assert!(group == 1 && labels[0] == "self-hosted");
        let mut generated = self.generated.lock().unwrap();
        generated.push(name.into());
        let own = format!(r#"{{"agentName":"{name}","workFolder":"_work"}}"#);
        let files = match *self.files.lock().unwrap() {
            Some(file) => vec![file],
            None => vec![(".runner", own.as_str()), (".credentials", "{}"), (".credentials_rsaparams", "{}")],
        };
        let files: BTreeMap<_, _> = files.into_iter().map(|(k, v)| (k, BASE64_STANDARD.encode(v))).collect();
        let runner = Runner { id: generated.len() as i64, name: name.into(), ..Runner::default() };
        Ok(JitConfig { runner, encoded: BASE64_STANDARD.encode(serde_json::to_string(&files)?) })
    }
    fn inspect(&self, _: &CancellationToken, _: &Target, id: &str) -> Result<Runner> {
        if *self.expired.lock().unwrap() {
            return Err(AccessError { http: 401, status: "invalid_credential" }.into());
        }
        if self.seen.lock().unwrap().insert(id.into()) {
            return Ok(Runner { busy: true, ..Runner::default() });
        }
        Err(AccessError { http: 404, status: "" }.into()) // the job ran and the ephemeral runner is gone
    }
    fn delete(&self, _: &CancellationToken, _: &Target, id: &str) -> Result<()> {
        self.deleted.lock().unwrap().push(id.into());
        Ok(())
    }
    fn groups(&self, _: &CancellationToken, _: &Target) -> Result<Vec<RunnerGroup>> {
        Ok(vec![])
    }
    fn waiting(&self, _: &CancellationToken, _: &Target, labels: &[String]) -> Result<usize> {
        assert_eq!(labels[0], "self-hosted");
        self.waits.lock().unwrap().next().ok_or_else(|| anyhow::anyhow!("no more looks"))
    }
    fn runner_token(&self, _: &CancellationToken, _: &Target, _: bool) -> Result<String> {
        Ok(TOKEN.into())
    }
}

#[test]
fn a_runner_registered_for_each_job() {
    let request = Request { jit: true, start_at_boot: false, ..setup_base() };
    let name = request.name.as_str();
    let api = FakeJit::default();
    let shared = api.clone();
    let host = Fake { jit: Some(Arc::new(move || Box::new(shared.clone()))), ..Fake::default() };
    let record = install(&go(), &host, &request, "", 0, &quiet).unwrap();
    assert!(!record.registered && host.state().registered.is_empty() && !host.state().service.running, "setup must not register or start it");

    let notes = Mutex::new(vec![]);
    supervise(&go(), &host, name, "tok", 2, 0, false, &|step| notes.lock().unwrap().push(step.detail)).unwrap();
    let generated = api.generated.lock().unwrap().clone();
    assert!(generated.len() == 2 && generated[0].starts_with(&format!("{name}-")) && generated[0] != generated[1], "{generated:?}");
    assert!(api.deleted.lock().unwrap().is_empty() && !host.state().service.running);
    assert!(!exists(&format!("{}/.credentials", install_dir(name))), "registration files must not outlive the job");
    assert!(notes.lock().unwrap().join("\n").contains("Job 2 finished"));
    // A configuration carrying anything but the registration files is refused, and its registration removed.
    *api.files.lock().unwrap() = Some(("../../evil", "x"));
    refused(supervise(&go(), &host, name, "tok", 1, 0, false, &quiet), "unexpected file");
    assert_eq!(api.deleted.lock().unwrap().len(), 1);
    // Cancelling while waiting stops the service and removes the runner.
    *api.files.lock().unwrap() = None;
    assert!(supervise(&cancelled(), &host, name, "tok", 1, 0, false, &quiet).is_err());
    assert!(api.deleted.lock().unwrap().len() == 2 && !host.state().service.running);
    // Without a valid credential it ends when the runner stops, instead of waiting for ever.
    *api.expired.lock().unwrap() = true;
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let until = std::time::Instant::now() + Duration::from_secs(60);
            while !std::mem::take(&mut host.state().service.running) && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        refused(supervise(&go(), &host, name, "tok", 1, 0, false, &quiet), "no longer accepts");
    });
}

#[test]
fn disks_and_runner_alerts() {
    let request = setup_base();
    let names: Vec<_> = disk_checks(&request).into_iter().map(|c| c.name).collect();
    assert!(names.contains(&"Workspace disk".to_owned()), "{names:?}");
    let row = |running, github: Option<&str>| Status {
        record: Record { request: request.clone(), installed: true, ..Record::default() },
        service: ServiceState { running, ..ServiceState::default() },
        github: github.map(|status| Runner { status: status.into(), ..Runner::default() }),
        problem: String::new(),
    };
    let health = health_with(vec![row(false, None), row(true, Some("offline"))], Ok((8 << 30, 4 << 30)));
    let alerts: Vec<_> = health.alerts.iter().map(|a| a.name.as_str()).collect();
    assert!(alerts.contains(&"Service stopped") && alerts.contains(&"Offline on GitHub") && !health.disks.is_empty(), "{alerts:?}");
}

#[test]
fn memory_figures() {
    assert_eq!(parse_meminfo("MemTotal:       16384 kB\nMemFree: 1 kB\nMemAvailable:    8192 kB\n").unwrap(), (16384 << 10, 8192 << 10));
    assert!(parse_meminfo("MemTotal: 16384 kB\n").is_err(), "without MemAvailable it is unknown, not 0 bytes free");
    let pages = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:      10.\nPages inactive:  5.\nPages speculative: 1.\n";
    assert_eq!(parse_vm_stat(pages).unwrap(), 16 * 16384);
    for bad in ["", "Pages free: lots.\n"] {
        assert!(parse_vm_stat(bad).is_err(), "{bad:?}");
    }
    let (total, available) = memory().unwrap(); // this computer's own
    assert!(total > 0 && available > 0 && available <= total, "{available} of {total}");
}

#[test]
fn copies_come_and_go_with_the_waiting_jobs() {
    let request = setup_base();
    let api = FakeJit { waits: Arc::new(Mutex::new(vec![0, 3, 9, 1, 0].into_iter())), ..FakeJit::default() };
    let shared = api.clone();
    let host = Fake { jit: Some(Arc::new(move || Box::new(shared.clone()))), ..Fake::default() };
    install(&go(), &host, &request, TOKEN, 0, &quiet).unwrap();
    let (cancel, name, sizes) = (go(), request.name.as_str(), Mutex::new(vec![]));
    let count = || list().iter().filter(|r| r.registered).count();
    let told = |step: Step| {
        if step.detail.starts_with("Trying again") {
            cancel.cancel(); // no more looks
        } else if step.detail.contains("jobs waiting") {
            sizes.lock().unwrap().push(count());
        }
    };
    let want = AutoScale { min: 1, max: 4, idle_minutes: 5 };
    refused(autoscale(&cancel, &host, name, TOKEN, AutoScale { min: 0, ..want }, 0, &told), "the least");
    refused(autoscale(&cancel, &host, name, TOKEN, AutoScale { max: 99, ..want }, 0, &told), "the least");
    refused(autoscale(&cancel, &host, name, TOKEN, want, 12345, &told), "another user");
    autoscale(&cancel, &host, name, TOKEN, want, 0, &told).unwrap();
    assert_eq!((sizes.lock().unwrap().as_slice(), count()), (&[1, 1, 3, 4, 1][..], 1));

    // A copy whose setup did not finish is finished when it is needed, not counted as one that waits for jobs.
    let copy = crate::runners::rename::plan_scale(name, 2).unwrap().add.remove(0);
    let mut record = install(&go(), &host, &copy, TOKEN, 0, &quiet).unwrap();
    record.registered = false;
    record.save().unwrap();
    let api = FakeJit { waits: Arc::new(Mutex::new(vec![2].into_iter())), ..FakeJit::default() };
    let host = Fake { jit: Some(Arc::new(move || Box::new(api.clone()))), ..host };
    let cancel = go();
    let told = |step: Step| if step.detail.starts_with("Trying again") { cancel.cancel() };
    autoscale(&cancel, &host, name, TOKEN, want, 0, &told).unwrap();
    assert!(load_record(&copy.name).unwrap().complete());

    let labels = ["self-hosted", "Linux", "gpu"].map(str::to_owned);
    assert!(wanted(&["LINUX".into(), "gpu".into()], &labels) && !wanted(&["gpu".into(), "arm64".into()], &labels) && !wanted(&[], &labels));
}

#[test]
fn schedules_clean_and_back_up_when_due() {
    let (host, request) = installed("build");
    let name = request.name.as_str();
    let folder = scratch("backups");
    let folder = &folder;
    let state = |host: &Fake| host.state().maintenance.clone();
    refused(schedule_clean(&host, name, 7, 12345), "another user");
    refused(schedule_clean(&host, name, 9999, 0), "365");
    schedule_clean(&host, name, 7, 0).unwrap();
    let command = state(&host).unwrap();
    assert!(command[1] == "maintain" && exists(&command[0]), "{command:?}");

    let want = BackupSchedule { folder: folder.clone(), days: 1, keep: 2, ..BackupSchedule::default() };
    refused(schedule_backup(&host, &want, ""), "passphrase");
    refused(schedule_backup(&host, &want, "short"), "passphrase");
    let pass = "a long enough passphrase";
    refused(schedule_backup(&host, &BackupSchedule { folder: format!("{folder}/none"), ..want.clone() }, pass), "existing folder");
    schedule_backup(&host, &want, pass).unwrap();
    #[cfg(unix)]
    if !crate::runners::native::privileged() {
        let closed = scratch("closed");
        std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o500)).unwrap();
        refused(schedule_backup(&host, &BackupSchedule { folder: closed, ..want.clone() }, "another long passphrase"), "could not write");
    }
    put(&format!("{folder}/runners-mine.grmstate"), "not one of ours");
    let backups = || std::fs::read_dir(folder).unwrap().count() - 1;
    let sealed = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).find(|p| !p.ends_with("runners-mine.grmstate")).unwrap();
    let opened = open_state_backup(&std::fs::read(sealed).unwrap(), pass.as_bytes()).unwrap();
    assert_eq!(opened.records[0].request.name, "build");

    let work = default_workspace(name);
    let now = Timestamp::now();
    let day = |days: i64| now + jiff::SignedDuration::from_hours(24 * days);
    put(&format!("{work}/repo/file"), "x");
    maintain_with(&go(), &host, now).unwrap();
    assert!(exists(&format!("{work}/repo")) && backups() == 1, "nothing is due");
    host.state().busy = true;
    std::thread::sleep(Duration::from_millis(1100)); // backups are named by the second
    maintain_with(&go(), &host, day(8)).unwrap();
    assert!(exists(&format!("{work}/repo")) && backups() == 2, "a job runs, so only the backup is made");
    let all = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).filter(|p| !p.ends_with("runners-mine.grmstate"));
    all.for_each(|p| _ = open_state_backup(&std::fs::read(p).unwrap(), pass.as_bytes()).expect("a refused change keeps the passphrase"));
    host.state().busy = false;
    maintain_with(&go(), &host, day(8)).unwrap();
    assert!(!exists(&format!("{work}/repo")) && backups() == 2 && load_record(name).unwrap().cleaned == Some(day(8)));
    std::thread::sleep(Duration::from_millis(1100));
    maintain_with(&go(), &host, day(9)).unwrap();
    assert!(backups() == 2 && exists(&format!("{folder}/runners-mine.grmstate")), "only the newest two of ours stay");

    std::fs::remove_dir_all(folder).unwrap();
    maintain_with(&go(), &host, day(10)).unwrap();
    assert!(!backup_schedule().unwrap().error.is_empty());
    assert!(host_health(vec![]).alerts.iter().any(|a| a.name == "Backup failed"));

    schedule_backup(&host, &BackupSchedule::default(), "").unwrap();
    assert!(state(&host).is_some(), "the cleaning still needs it");
    schedule_clean(&host, name, 0, 0).unwrap();
    assert!(state(&host).is_none());

    schedule_clean(&host, name, 7, 0).unwrap();
    let program = state(&host).unwrap().swap_remove(0);
    super::change_user::register(&request, name);
    change_user(&go(), &host, name, &Request { name: name.into(), user: "ghr-other".into(), create_user: true, ..Request::default() }, 0, false, &quiet).unwrap();
    assert!(state(&host).is_some() && exists(&program), "another user changes no schedule");
    crate::runners::setup::remove(&go(), &host, name, &RemoveOptions { force: true, ..RemoveOptions::default() }, 0, &quiet).unwrap();
    assert!(state(&host).is_none() && !exists(&program), "nothing needs it after the last runner");
}
