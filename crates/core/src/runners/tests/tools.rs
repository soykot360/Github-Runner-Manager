//! Toolchains, just-in-time runners and the checks before setup.
use super::*;
use crate::githubapi::{AccessError, JitConfig, Runner, RunnerGroup};
use crate::runners::jit::supervise;
use crate::runners::native::{memory, parse_meminfo, parse_vm_stat};
use crate::runners::preflight::{disk_checks, health_with};
use crate::runners::process::capture;
use crate::runners::record::load_record;
use crate::runners::request::install_dir;
use crate::runners::service::Status;
use crate::runners::target::Target;
use crate::runners::toolchains::{Change, ToolRequest, change_cache, load_tool_state, tool_cache, tool_store, toolchain};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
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
