use crate::accounts::inventory_endpoint;
use crate::computers::{connection_error, valid};
use crate::runners::{bulk_results, default_name};
use crate::serve::PROTOCOL;
use crate::watch::{REMIND_AFTER, Watcher};
use crate::{Backend, Shell, serve_remote, ssh_config};
use anyhow::{Error, Result, anyhow};
use ghrunner_core::runners::{Check, Health, HelperResult, Record, ServiceState, Status};
use ghrunner_core::{platform, runnerpkg, task};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::Write;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const MODE: &str = "GHRUNNER_TEST_REMOTE";

/// The test program stands in for ssh and the ghrunner behind it: it runs
/// only this test, in the mode the environment names.
fn stand_in(mode: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "tests::other_computer", "--nocapture"]).env(MODE, mode);
    command
}

#[test]
fn other_computer() {
    let say = |text: &str| writeln!(std::io::stdout(), "{text}").unwrap();
    let code = match std::env::var(MODE).as_deref() {
        Err(_) => return,
        Ok("serve") => {
            say("Welcome to build-host"); // a shell greeting before the answer
            let runtime = tokio::runtime::Runtime::new().unwrap();
            let served = runtime.block_on(serve_remote(&CancellationToken::new(), "cli", tokio::io::stdin(), std::io::stdout()));
            i32::from(served.is_err())
        }
        Ok("hang") => {
            std::thread::sleep(Duration::from_mins(1));
            0
        }
        Ok("missing") => 127,
        Ok("old") => {
            eprintln!("unknown command \"remote\" for \"ghrunner\"");
            1
        }
        Ok("null") => {
            say(r#"{"done":true}"#);
            0
        }
        Ok("newer") => {
            say(r#"{"done":true,"error":"install the same version on both"}"#);
            0
        }
        Ok("progress") => {
            say(r#"{"progress":{"runner":"build","step":{"name":"user","status":"done"}}}"#);
            say(r#"{"done":true,"error":"setup failed"}"#);
            0
        }
        Ok("older") => {
            // A version that changes one runner at a time.
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            let question: Value = serde_json::from_str(&line).unwrap();
            let name = |name: &str| json!({"request": {"name": name, "target": {"host": "github.com", "scope": "repo", "name": "o/a"}}});
            let answer = match question["method"].as_str().unwrap() {
                "Version" => json!({"done": true, "result": "1.3.0"}),
                "CheckReconfigure" => json!({"done": true, "result": name(question["args"][0]["name"].as_str().unwrap())}),
                "Inventory" => json!({"done": true, "result": (["solo", "build", "build-2"].map(|one| json!({"record": name(one)})))}),
                "ScheduleClean" => json!({"done": true, "result": name(question["args"][0].as_str().unwrap())}),
                "Reconfigure" => json!({"done": true, "result": {"request": question["args"][0]}}),
                _ => json!({"done": true, "error": "this version of GitHub Runner Manager cannot do that for another computer"}),
            };
            say(&answer.to_string());
            0
        }
        Ok(mode) => panic!("{mode}"),
    };
    std::process::exit(code);
}

#[derive(Default)]
struct Window(Mutex<Vec<Value>>);

impl Shell for Window {
    fn progress(&self, event: Value) {
        self.0.lock().unwrap().push(event);
    }
}

fn backend(mode: &'static str) -> Backend {
    Backend { ssh: Box::new(move |_, _| stand_in(mode)), shares: true, ..Backend::new(Arc::<Window>::default()) }
}

/// Counts the connections; the first of them take the mode first.
fn counted(first: &'static str, then: &'static str) -> (Backend, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let made = count.clone();
    let ssh = move |_: &str, _: &str| stand_in(if made.fetch_add(1, Ordering::Relaxed) == 0 { first } else { then });
    (Backend { ssh: Box::new(ssh), ..backend("") }, count)
}

/// After sleep or a change of network, ssh waits on the old connection for a long time.
#[tokio::test]
async fn a_dead_connection_is_left_soon() {
    let ((backend, count), start) = (counted("hang", "serve"), Instant::now());
    assert_eq!(on_laptop(&backend, "RunnerDefaults", json!([])).await.unwrap()["runner_version"], runnerpkg::VERSION);
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
    on_laptop(&backend, "RunnerDefaults", json!([])).await.unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 4, "the dead one, the check, and one for each question");
}

#[tokio::test]
async fn calls_that_come_together_check_the_computer_once() {
    let (backend, count) = counted("null", "null");
    let ask = || on_laptop(&backend, "RunnerDefaults", json!([]));
    let _ = tokio::join!(ask(), ask(), ask());
    assert_eq!(count.load(Ordering::Relaxed), 4);
    let (backend, count) = counted("newer", "newer");
    let ask = || on_laptop(&backend, "RunnerDefaults", json!([]));
    let answers = tokio::join!(ask(), ask(), ask());
    assert!([answers.0, answers.1, answers.2].iter().all(|answer| has(answer.as_ref().unwrap_err(), "same version")));
    assert_eq!(count.load(Ordering::Relaxed), 1, "one that does not answer is not asked again for each call");
}

/// An older version there would change a runner without its copies.
#[tokio::test]
async fn an_older_version_changes_only_runners_without_copies() {
    let backend = backend("older");
    let change = |name: &str| json!([{"name": name, "start_at_boot": true, "target": {"host": "github.com", "scope": "repo", "name": "o/a"}}, "", false, ""]);
    let done = on_laptop(&backend, "ReconfigureRunner", change("solo")).await.unwrap();
    assert_eq!(done["request"]["start_at_boot"], true);
    for (method, args) in [("ReconfigureRunner", change("build")), ("ChangeRunnerUser", json!(["build", "other", false, false])), ("ScheduleClean", json!(["build", 7]))] {
        assert!(has(&on_laptop(&backend, method, args).await.unwrap_err(), "update it under Computers first"), "{method}");
    }
    assert_eq!(on_laptop(&backend, "ScheduleClean", json!(["solo", 7])).await.unwrap()["request"]["name"], "solo");
}

async fn on_laptop(backend: &Backend, method: &str, args: Value) -> Result<Value> {
    backend.call(&CancellationToken::new(), "OnComputer", vec![json!("laptop"), json!(method), args]).await
}

fn has(error: &Error, text: &str) -> bool {
    error.to_string().contains(text)
}

#[tokio::test]
async fn calls_run_on_the_other_computer() {
    let backend = backend("serve");
    assert_eq!(on_laptop(&backend, "Version", json!([])).await.unwrap(), platform::VERSION);
    assert_eq!(on_laptop(&backend, "RunnerDefaults", json!([])).await.unwrap()["runner_version"], runnerpkg::VERSION);
    let refused = on_laptop(&backend, "PlanRunnerControl", json!(["../etc", "stop"])).await.unwrap_err();
    assert!(has(&refused, "invalid runner name"), "its error must come back: {refused}");
    // Accounts, dialogs and settings are never answered for another computer.
    for method in ["Accounts", "AddAccount", "RemoveAccount", "ProfileBackup", "OnComputer", "ProbeCredential", ""] {
        let refused = on_laptop(&backend, method, json!([])).await.unwrap_err();
        assert!(has(&refused, "cannot do that for another computer"), "{method}: {refused}");
    }
    for args in [json!([]), json!([1, 2]), json!(["a", "b", "c"])] {
        assert!(has(&on_laptop(&backend, "PlanRunnerControl", args).await.unwrap_err(), "invalid request"));
    }
}

/// Renaming and scaling another computer's runners is planned there, and a
/// change that waits for a job waits there.
#[tokio::test]
async fn changes_reach_the_other_computer() {
    let backend = backend("serve");
    for (method, args) in [
        ("PlanRunnerRename", json!(["../etc", "web"])),
        ("PlanRunnerScale", json!(["../etc", 2])),
        ("RenameRunner", json!(["../etc", "web", "", "REG", "RM", false])),
    ] {
        let refused = on_laptop(&backend, method, args).await.unwrap_err();
        assert!(has(&refused, "invalid runner name"), "{method}: {refused}");
    }
    // The other computer unpacks the call and runs it: its own check answers.
    let refused = on_laptop(&backend, "WhenIdle", json!(["wait-1", "UpdateRunner", ["../etc", "", false, false]])).await.unwrap_err();
    assert!(!has(&refused, "invalid request") && !has(&refused, "SSH"), "{refused}");
    let refused = on_laptop(&backend, "WhenIdle", json!(["wait-1", "Accounts", []])).await.unwrap_err();
    assert!(has(&refused, "cannot do that for another computer"), "{refused}");
}

#[tokio::test]
async fn only_updating_works_between_versions() {
    #[derive(Clone, Default)]
    struct Output(Arc<Mutex<Vec<u8>>>);
    impl Write for Output {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let ask = async |method: &str, args: Value| {
        let output = Output::default();
        let (mut to, input) = tokio::io::duplex(1024);
        let question = json!({"v": PROTOCOL + 1, "method": method, "args": args});
        to.write_all(format!("{question}\n").as_bytes()).await.unwrap();
        serve_remote(&CancellationToken::new(), "cli", input, output.clone()).await.unwrap();
        String::from_utf8(output.0.lock().unwrap().clone()).unwrap()
    };
    assert!(ask("Version", json!([])).await.contains("\"result\""));
    assert!(ask("CheckAppUpdate", json!(["no-such-channel"])).await.contains("stable or beta"));
    assert!(ask("Inventory", json!([])).await.contains("update GitHub Runner Manager on both"));
}

#[tokio::test]
async fn a_dropped_connection_does_not_kill_a_change() {
    let mut child = stand_in("serve").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    while output.next_line().await.unwrap().unwrap() != "Welcome to build-host" {}
    drop(output);
    // A program another test starts right now holds a copy of the closed end until it runs.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let question = json!({"v": PROTOCOL, "method": "Version", "args": []});
    child.stdin.as_mut().unwrap().write_all(format!("{question}\n").as_bytes()).await.unwrap();
    assert_eq!(child.wait().await.unwrap().code(), Some(1), "it must see that the answer could not be written, not be killed");
}

#[tokio::test]
async fn incomplete_answers_are_refused() {
    let backend = backend("null");
    for (method, args) in [("RemoveRunner", json!(["build", {"unregister": true}, "account", ""])), ("ReconfigureRunner", json!([{}, "account", false, ""]))] {
        let refused = on_laptop(&backend, method, args).await.unwrap_err();
        assert!(has(&refused, "incomplete answer"), "{method}: {refused}");
    }
}

#[tokio::test]
async fn progress_reaches_the_window() {
    let window = Arc::new(Window::default());
    let backend = Backend { ssh: Box::new(|_, _| stand_in("progress")), ..Backend::new(window.clone()) };
    let failed = on_laptop(&backend, "RepairRunner", json!(["build", false])).await.unwrap_err();
    assert_eq!(failed.to_string(), "setup failed");
    assert_eq!(*window.0.lock().unwrap(), [json!({"runner": "build", "step": {"name": "user", "status": "done"}})]);
}

#[tokio::test]
async fn connection_failures_are_explained() {
    for (mode, want) in [("missing", "does not have GitHub Runner Manager"), ("old", "too old"), ("newer", "same version")] {
        let failed = on_laptop(&backend(mode), "Version", json!([])).await.unwrap_err();
        assert!(has(&failed, want), "{mode}: {failed}");
    }
    for (stderr, want) in [
        ("Host key verification failed.", "run ssh laptop once"),
        ("me@laptop: Permission denied (publickey).", "refused the SSH sign-in"),
        ("ssh: Could not resolve hostname laptop: ...", "Could not resolve"),
        ("@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.", "host key of laptop changed"),
        ("", "ended before it answered: exit status: 255"),
    ] {
        let error = connection_error("laptop", stderr, Some(255), "exit status: 255");
        assert!(has(&error, want), "{stderr}: {error}");
    }
    let missing = Backend { ssh: Box::new(|_, _| Command::new("no-such-program")), ..Backend::new(Arc::<Window>::default()) };
    assert!(has(&on_laptop(&missing, "Version", json!([])).await.unwrap_err(), "install the OpenSSH client"));
}

#[tokio::test]
async fn cancelling_ends_the_connection() {
    let (backend, cancel, start) = (backend("hang"), CancellationToken::new(), Instant::now());
    let call = backend.call(&cancel, "OnComputer", vec![json!("laptop"), json!("RunnerLogs"), json!(["build"])]);
    let (answer, ()) = tokio::join!(call, async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        cancel.cancel();
    });
    assert!(answer.unwrap_err().is::<task::Cancelled>());
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[tokio::test]
async fn computer_addresses() {
    for address in ["laptop", "me@10.0.0.5", "ssh://me@host.example:2222", "build-01.lan", "my_server"] {
        assert!(valid(address), "{address}");
    }
    for address in ["", "-oProxyCommand=sh", "host;id", "a b", "me@-host", "$(id)", "host:22", "ssh://-x", "a\nb", "laptop\n"] {
        assert!(!valid(address), "{address:?}");
        let backend = Backend { ssh: Box::new(|_, _| panic!("it was used")), ..Backend::new(Arc::<Window>::default()) };
        for call in [json!(["OnComputer", address, "Version", []]), json!(["InstallOnComputer", address, "cli"])] {
            let args = call.as_array().unwrap();
            let refused = backend.call(&CancellationToken::new(), args[0].as_str().unwrap(), args[1..].to_vec()).await.unwrap_err();
            assert!(has(&refused, "enter an SSH address"), "{refused}");
        }
    }
}

#[tokio::test]
async fn the_window_gets_only_its_own_functions() {
    let backend = Backend::new(Arc::<Window>::default());
    let call = async |method: &str, args: Value| backend.call(&CancellationToken::new(), method, args.as_array().unwrap().clone()).await;
    for method in ["Add", "Record", "BackupState", "InstallAppUpdate", "nothing"] {
        assert!(has(&call(method, json!([])).await.unwrap_err(), "the app has no function"), "{method}");
    }
    assert!(has(&call("WhenIdle", json!(["id", "RemoveRunner", []])).await.unwrap_err(), "cannot wait"));
    assert!(has(&call("Accounts", json!([1])).await.unwrap_err(), "invalid request"));
    assert!(has(&call("BulkRunners", json!(["start", [], false, ""])).await.unwrap_err(), "at least one"));
    let target = call("ParseRunnerTarget", json!(["https://github.com/octo", "build"])).await.unwrap();
    assert_eq!(target["target"], json!({"host": "github.com", "scope": "org", "name": "octo"}));
}

#[test]
fn inventory_endpoints() {
    assert!(inventory_endpoint("repositories", "", "").is_ok() && inventory_endpoint("organizations", "", "").is_ok());
    assert_eq!(inventory_endpoint("runners", "repo", "team/operations").unwrap(), "/repos/team/operations/actions/runners");
    assert_eq!(inventory_endpoint("runners", "org", "team").unwrap(), "/orgs/team/actions/runners");
    assert!(inventory_endpoint("runners", "org", "../user").is_err() && inventory_endpoint("/user", "", "").is_err());
}

#[test]
fn default_names() {
    for (host, name) in [("build-01.lan", "build-01"), ("Someone's MacBook", "Someone-s-MacBook"), ("---", "runner"), ("", "runner")] {
        assert_eq!(default_name(host), name);
    }
    assert_eq!(default_name(&"x".repeat(60)).len(), 40);
}

#[test]
fn bulk_results_keep_each_failure() {
    let failed: HelperResult = serde_json::from_value(json!({"error": "a job is running"})).unwrap();
    let kept = bulk_results(vec![HelperResult::default(), failed], Err(anyhow!("1 of 2 operations failed")), 2).unwrap();
    assert_eq!(kept[1].error, "a job is running");
    assert!(bulk_results(vec![], Err(anyhow!("not allowed")), 2).is_err());
}

#[test]
fn computers_of_the_ssh_configuration() {
    let home = tempfile::tempdir().unwrap();
    assert!(ssh_config::computers_of(home.path()).unwrap().is_empty());
    for (path, text) in [
        (
            "config",
            "Include conf.d/* ~/.ssh/config missing\r\n# Host commented\nHost laptop laptop.lan 10.0.0.2 # note\n  HostName 10.0.0.2\nHost my_server web\n  HostName %h.lan\n\
             Host github.com\n\tUser git\nHOST=\"sun\"\nHost * !bad web-? -oProxyCommand=x laptop\nMatch host other\n  User git\nHost last",
        ),
        ("conf.d/work", "host build\n  User deploy\n"),
    ] {
        let file = home.path().join(".ssh").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let mut found = ssh_config::computers_of(home.path()).unwrap();
    found.sort();
    assert_eq!(found, ["build", "laptop", "last", "my_server", "sun", "web"]);
}

#[test]
fn the_watcher_tells_once_about_real_problems() {
    let health = |running, start_at_boot, disk: &str| {
        let service = ServiceState { installed: true, running, start_at_boot, busy: false };
        let record: Record = serde_json::from_value(json!({"request": {"name": "build"}})).unwrap();
        let mut alerts = vec![];
        if !running {
            alerts.push(Check { name: "Service stopped".into(), detail: "build is not running".into(), ok: false });
        }
        if !disk.is_empty() {
            alerts.push(Check { name: "Low disk".into(), detail: format!("{disk} GiB free at /srv"), ok: false });
        }
        Health { runners: vec![Status { record, service, ..Status::default() }], alerts, ..Health::default() }
    };
    let (mut watcher, mut now) = (Watcher::default(), Instant::now());
    let mut stopped = HashSet::new();
    let mut step = |label: &str, later: Duration, stopped: &HashSet<String>, health: Health, problems: usize, fresh: usize| {
        now += later + Duration::from_mins(1);
        let (p, f) = watcher.check(now, health, stopped);
        assert_eq!((p.len(), f.len()), (problems, fresh), "{label}: problems {p:?}, new {f:?}");
    };
    let soon = Duration::ZERO;
    for (label, running, boot, problems, fresh) in [
        ("never ran and not meant to", false, false, 0, 0),
        ("running", true, false, 0, 0),
        ("a restart", false, false, 1, 0),
        ("back", true, false, 0, 0),
        ("stopped", false, false, 1, 0),
        ("still stopped", false, false, 1, 1),
        ("told already", false, false, 1, 0),
        ("started", true, true, 0, 0),
        ("stopped again", false, true, 1, 0),
        ("is news", false, true, 1, 1),
    ] {
        step(label, soon, &stopped, health(running, boot, ""), problems, fresh);
    }
    stopped.insert("build".into());
    step("stopped by a person here", soon, &stopped, health(false, true, ""), 0, 0);
    for (label, disk, problems, fresh) in [
        ("low disk", "4.9", 1, 0),
        ("low disk again, less free", "4.8", 1, 1),
        ("just above", "", 0, 0),
        ("just below", "4.9", 1, 0),
        ("hovering", "4.9", 1, 0),
    ] {
        step(label, soon, &stopped, health(true, true, disk), problems, fresh);
    }
    step("a day later", REMIND_AFTER, &stopped, health(true, true, "4.9"), 1, 1);
    stopped.clear();
    step("stopped once more", soon, &stopped, health(false, true, ""), 1, 0);
    step("which is told", soon, &stopped, health(false, true, ""), 1, 1);
    let silent = || Health { alerts: vec![Check { name: "Not reachable".into(), detail: "timeout".into(), ok: false }], ..Health::default() };
    step("no answer", soon, &stopped, silent(), 1, 0);
    step("still none", soon, &stopped, silent(), 1, 1);
    step("it answers", soon, &stopped, health(false, true, ""), 1, 0);
    step("and the old problem is no news", soon, &stopped, health(false, true, ""), 1, 0);
}

#[test]
fn runners_stopped_elsewhere_are_expected() {
    let backend = backend("serve");
    backend.stopped_elsewhere("sun", "ControlRunner", vec![json!("build"), json!("stop"), json!(false)], &Value::Null);
    let many = vec![json!("stop"), json!(["a", "b"]), json!(""), json!(false)];
    backend.stopped_elsewhere("sun", "WhenIdle", vec![json!("id"), json!("BulkRunners"), json!(many)], &json!([{}, {"error": "busy"}]));
    let expected = |computer: &str| backend.stopped.lock().unwrap().get(computer).cloned().unwrap_or_default();
    assert_eq!(expected("sun"), HashSet::from(["build".to_owned(), "a".to_owned()]));
    assert!(expected("").is_empty());
    backend.stopped_elsewhere("sun", "ControlRunner", vec![json!("build"), json!("start"), json!(false)], &Value::Null);
    assert_eq!(expected("sun"), HashSet::from(["a".to_owned()]));
}

/// Needs an SSH server on this Windows computer that lets this user in with a key, as the CI job sets up.
#[cfg(windows)]
#[tokio::test]
async fn windows_over_ssh() {
    use crate::computers::powershell;
    use crate::install::WINDOWS_PROBE;
    if std::env::var("GHRM_SSH_TEST").is_err() {
        return;
    }
    let (backend, cancel) = (Backend::new(Arc::<Window>::default()), CancellationToken::new());
    let ask = async || backend.call_host::<String>(&cancel, "localhost", None, "Version", vec![]).await;
    let programs = std::path::Path::new(&std::env::var("LOCALAPPDATA").unwrap()).join("Programs").join("GitHub Runner Manager");
    assert!(!programs.exists(), "the app is installed here already");
    let error = ask().await.unwrap_err().to_string();
    assert!(error.contains("does not have GitHub Runner Manager"), "{error}");
    let probe = backend.run_on("localhost", &powershell(WINDOWS_PROBE), std::process::Stdio::null()).await.0;
    assert!(["windows AMD64", "windows ARM64"].contains(&&*probe), "{probe:?}");
    // It arrives whole and is started; as it is no installer, it ends with a code of its own.
    let program = std::path::Path::new(&std::env::var("SystemRoot").unwrap()).join(r"System32\where.exe");
    let data = std::fs::read(&program).unwrap();
    let digest: String = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &data).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    let error = backend.send_installer("localhost", &program, &digest).await.unwrap_err().to_string();
    assert!(error.contains("ended with code"), "{error}");
    let error = backend.send_installer("localhost", &program, &"0".repeat(64)).await.unwrap_err().to_string();
    assert!(error.contains("did not reach"), "{error}");
    std::fs::create_dir_all(&programs).unwrap();
    std::fs::copy(std::env::var("GHRM_SSH_TEST").unwrap(), programs.join("ghrunner.exe")).unwrap();
    let version = ask().await;
    std::fs::remove_dir_all(&programs).unwrap();
    assert_eq!(version.unwrap(), ghrunner_core::platform::VERSION);
}

#[cfg(unix)]
mod installing {
    use super::Window;
    use crate::Backend;
    use crate::install::{PROBE, ubuntu_system};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Stdio;
    use std::sync::Arc;
    use tokio::process::Command;

    /// Runs the programs meant for another computer in this shell, with
    /// stand-ins for the commands that would change it.
    fn local_shell(commands: &[(&str, &str)]) -> (Backend, tempfile::TempDir) {
        let folder = tempfile::tempdir().unwrap();
        for (name, body) in commands {
            let file = folder.path().join(name);
            std::fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(0o700)).unwrap();
        }
        let path = folder.path().to_owned();
        let ssh = move |_: &str, program: &str| {
            let mut command = Command::new("sh");
            let search = format!("{}:{}", path.display(), std::env::var("PATH").unwrap());
            command.args(["-c", &format!("echo Welcome; {program}")]).env("PATH", search).env("OUT", &path).env("TMPDIR", &path);
            command
        };
        (Backend { ssh: Box::new(ssh), ..Backend::new(Arc::<Window>::default()) }, folder)
    }

    fn sha256(data: &[u8]) -> String {
        aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
    }

    #[tokio::test]
    async fn a_package_is_sent_checked_and_installed() {
        const CHECKSUM: &str = r#"read -r sum file; [ "$(openssl dgst -sha256 -r "$file" | cut -d" " -f1)" = "$sum" ]"#;
        let folder = tempfile::tempdir().unwrap();
        let package = folder.path().join("app.deb");
        std::fs::write(&package, "package").unwrap();
        let (digest, other) = (sha256(b"package"), "0".repeat(64));
        for (label, apt, id, sudo, digest, want, ran) in [
            ("root", r#"echo "$@" >>"$OUT/ran""#, "echo 0", "exit 9", &digest, "", "install"),
            ("sudo", r#"echo "$@" >>"$OUT/ran""#, "echo 1000", r#"shift; exec "$@""#, &digest, "", "install"),
            (
                "stale package lists",
                r#"echo "$@" >>"$OUT/ran"; case "$*" in *update*) touch "$OUT/fresh";; esac; [ -e "$OUT/fresh" ]"#,
                "echo 0",
                "exit 9",
                &digest,
                "",
                "update",
            ),
            ("no rights", r#"echo "$@" >>"$OUT/ran""#, "echo 1000", "exit 1", &digest, "sudo without a password", ""),
            ("damaged transfer", r#"echo "$@" >>"$OUT/ran""#, "echo 0", "exit 9", &other, "did not reach", ""),
            (
                "apt fails",
                r#"echo "$@" >>"$OUT/ran"; echo "E: Permission denied"; exit 100"#,
                "echo 0",
                "exit 9",
                &digest,
                "APT on server could not install the package: E: Permission denied",
                "install",
            ),
            ("connection lost", r#"echo "$@" >>"$OUT/ran"; kill -PIPE $PPID"#, "echo 0", "exit 9", &digest, "may still finish there", "install"),
        ] {
            let (backend, there) = local_shell(&[("apt-get", apt), ("id", id), ("sudo", sudo), ("sha256sum", CHECKSUM)]);
            let outcome = backend.send_package("server", &package, digest).await.map_err(|e| e.to_string());
            match &outcome {
                Ok(()) => assert!(want.is_empty(), "{label}: it was installed"),
                Err(e) => assert!(!want.is_empty() && e.contains(want), "{label}: {e}"),
            }
            let log = std::fs::read_to_string(there.path().join("ran")).unwrap_or_default();
            assert!(log.contains(ran) && log.is_empty() == ran.is_empty(), "{label}: apt-get ran {log:?}");
            let left: Vec<_> = std::fs::read_dir(there.path()).unwrap().map(|f| f.unwrap().file_name()).filter(|n| n.to_string_lossy().starts_with("tmp.")).collect();
            assert!(left.is_empty(), "{label} left {left:?}");
        }
        let (backend, _there) = local_shell(&[]);
        assert!(backend.send_package("server", &package, "x\"; id #").await.is_err(), "a checksum that is not one reached the shell");
        assert!(backend.send_package("server", Path::new("/no/such/file"), &digest).await.is_err());
    }

    #[tokio::test]
    async fn the_other_system() {
        assert_eq!(ubuntu_system("Linux x86_64 ubuntu 26.04").unwrap(), ("26.04", "amd64"));
        assert_eq!(ubuntu_system("Linux aarch64 ubuntu 24.04").unwrap(), ("24.04", "arm64"));
        for answer in ["Linux x86_64 debian 13", "Darwin arm64 unknown unknown", "Linux riscv64 ubuntu 26.04", ""] {
            assert!(ubuntu_system(answer).is_err(), "{answer}");
        }
        let (backend, _there) = local_shell(&[("uname", r#"[ "$1" = -s ] && echo Linux || echo x86_64"#)]);
        let answer = backend.run_on("server", PROBE, Stdio::null()).await.1.unwrap();
        assert!(answer.starts_with("Linux x86_64 ") && answer.split_whitespace().count() == 4, "{answer}");
    }

    #[tokio::test]
    async fn installed_products() {
        for (installed, want) in [("ghrunner-cli", "cli"), ("ghrunner-cli ghrunner-desktop", "desktop cli"), ("", "")] {
            // The real query must arrive unexpanded; a removed package keeps its settings.
            let query = format!(
                "[ \"$3\" = '${{db:Status-Status}}' ] || exit 2\ncase \" {installed} \" in *\" $4 \"*) printf installed;; *) printf config-files;; esac"
            );
            let (backend, _there) = local_shell(&[("dpkg-query", &query)]);
            assert_eq!(backend.installed_products("server").await.unwrap_or_default().join(" "), want, "{installed:?}");
        }
    }
}
