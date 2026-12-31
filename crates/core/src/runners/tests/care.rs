//! Waiting for a job, registering again, cleaning, variables and limits.
use super::*;
use crate::runners::adopt::REGISTRATION_FILES;
use crate::runners::care::{ENV_FILE, WAIT, clean, limits_supported, reregister, wait_idle, waiting, when_idle};
use crate::runners::ipc::{HelperRequest, dispatch};
use crate::runners::settings::reconfigure;
use crate::runners::record::{DONE, PENDING, REGISTER, RUNNING, load_record};
use crate::runners::request::{default_workspace, install_dir, user_home};
use std::os::unix::fs::symlink;

fn own_user(host: &Fake, request: &Request) {
    let account = Account { home: user_home(&request.user), ..own_account(&request.user) };
    host.state().users.insert(request.user.clone(), account);
}

#[test]
fn waits_for_the_job() {
    let (host, _) = installed("build");
    host.state().busy_left = 3;
    let said = Mutex::new(vec![]);
    let stop = HelperRequest { action: "stop".into(), wait: true, ..HelperRequest::new("control", "build") };
    let result = dispatch(&go(), &host, stop.clone(), 0, &|step| said.lock().unwrap().push(step.detail));
    assert_eq!(result.error, "");
    assert!(!host.state().service.running && host.state().busy_calls >= 4 && said.lock().unwrap().len() == 2, "{said:?}");

    // Cancelled while it waits: nothing changes.
    host.state().service.running = true;
    host.state().busy = true;
    let cancel = go();
    std::thread::scope(|threads| {
        threads.spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            cancel.cancel();
        });
        let error = dispatch(&cancel, &host, stop, 0, &quiet).error;
        assert!(error.contains("was not changed") && host.state().service.running, "{error}");
    });
    refused(wait_idle(&cancelled(), &host, "build", 0, &quiet), "was not changed");
    refused(wait_idle(&go(), &host, "build", 12345, &quiet), "another user");
    // A one-hour token could expire while it waits.
    let removal = dispatch(&go(), &host, HelperRequest { wait: true, ..HelperRequest::new("remove", "build") }, 0, &quiet);
    assert!(removal.error.contains("cannot wait"), "{removal:?}");
}

#[tokio::test]
async fn the_wait_travels_with_its_work() {
    assert!(waiting().is_none());
    let heard = Arc::new(Mutex::new(vec![]));
    let list = heard.clone();
    when_idle(move |step| list.lock().unwrap().push(step.status.clone()), async {
        let follow = waiting().unwrap();
        for status in [RUNNING, DONE] {
            follow(&Step { name: WAIT.into(), status: status.into(), detail: String::new() });
        }
    })
    .await;
    assert_eq!(*heard.lock().unwrap(), [RUNNING, DONE]);
}

#[test]
fn registers_again() {
    let (host, _) = installed("build");
    let file = |name: &str| format!("{}/{name}", install_dir("build"));
    for name in REGISTRATION_FILES {
        put(&file(name), "old");
    }
    let register = |token: &str, owner| reregister(&go(), &host, "build", token, owner, false, &quiet);
    refused(register("", 0), "registration token");
    refused(register(TOKEN, 12345), "another user");
    assert_eq!(read(&file(".runner")), "old");
    host.state().fail_token = true;
    let error = refused(register(TOKEN, 0), "as it was before");
    let mut record = load_record("build").unwrap();
    assert!(!format!("{error:#}").contains(TOKEN) && record.registered && record.complete() && record.installed);
    assert!(read(&file(".runner")) == "old" && host.state().service.running, "a refused token cost the registration");
    host.state().fail_token = false;
    // One cut off partway goes on where it stopped, and still takes over the name.
    (record.registered, record.installed, record.replace) = (false, false, true);
    record.step(REGISTER).status = PENDING.into();
    record.save().unwrap();
    let record = register(TOKEN, 0).unwrap();
    assert!(record.registered && !record.replace && host.state().registered.last().unwrap().ends_with("--replace"));
    let record = register(TOKEN, 0).unwrap();
    assert!(record.complete() && host.state().service.running && !exists(&file(".runner.old")));
}

#[test]
fn cleans_only_what_jobs_left() {
    let (host, request) = installed("build");
    own_user(&host, &request);
    let folder = default_workspace("build");
    for path in ["_tool/node/keep", "app/app/big", "_temp/x"] {
        put(&format!("{folder}/{path}"), &"x".repeat(1000));
    }
    let outside = scratch("outside");
    let precious = format!("{outside}/precious");
    put(&precious, "x");
    symlink(&outside, format!("{folder}/link")).unwrap();
    let clean = || {
        let mut freed = 0;
        clean(&go(), &host, "build", 0, false, &mut freed, &quiet).map(|()| freed)
    };
    host.state().busy = true;
    refused(clean(), "running a job");
    host.state().busy = false;
    assert_eq!(clean().unwrap(), 2000);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    assert!(exists(&format!("{folder}/_tool/node/keep")) && exists(&precious) && host.state().service.running);
    // A job that can swap its work folder must not send root elsewhere.
    let real = format!("{folder}.real");
    std::fs::rename(&folder, &real).unwrap();
    symlink(&outside, &folder).unwrap();
    refused(clean(), "not the work folder");
    assert!(exists(&precious) && host.state().service.running);
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&real, &folder).unwrap();
    host.state().users.get_mut(&request.user).unwrap().uid += 1;
    refused(clean(), "not the work folder");

    let mut record = load_record("build").unwrap();
    let mut nested = record.clone();
    (nested.request.name, nested.workspace) = ("nested".into(), format!("{}/nested", record.workspace));
    nested.save().unwrap();
    refused(clean(), "shared with the runner nested");
    nested.delete().unwrap();
    record.workspace_created = false;
    record.save().unwrap();
    refused(clean(), "existed before setup");
}

#[test]
fn variables_and_limits() {
    let (host, mut request) = installed("build");
    own_user(&host, &request);
    let path = format!("{}/{ENV_FILE}", install_dir("build"));
    put(&path, "LANG=C.UTF-8\n");
    let change = |request: &Request| reconfigure(&go(), &host, request, "", 0, false, &quiet);
    request.env = [("CI_MIRROR", "https://a=b"), ("NO_COLOR", "1")].map(|(k, v)| (k.to_owned(), v.to_owned())).into();
    (request.cpu_percent, request.memory_mb) = (150, 2048);
    assert_eq!(change(&request).unwrap().request.cpu_percent, 150);
    assert_eq!(read(&path), "LANG=C.UTF-8\nCI_MIRROR=https://a=b\nNO_COLOR=1\n");
    // Root must not copy another file it was given a second name for.
    let (secret, real) = (format!("{}/secret", scratch("files")), format!("{path}.real"));
    put(&secret, "hidden");
    std::fs::rename(&path, &real).unwrap();
    std::fs::hard_link(&secret, &path).unwrap();
    request.env = BTreeMap::from([("NO_COLOR".into(), "2".into())]);
    refused(change(&request), "hard link");
    assert_eq!(read(&path), "hidden");
    std::fs::rename(&real, &path).unwrap();
    change(&request).unwrap();
    assert_eq!(read(&path), "LANG=C.UTF-8\nNO_COLOR=2\n");
    // A link the runner left there is not followed.
    let target = format!("{}/target", scratch("files"));
    put(&target, "KEEP=1\n");
    std::fs::remove_file(&path).unwrap();
    symlink(&target, &path).unwrap();
    assert!(change(&request).is_err());
    assert_eq!(read(&target), "KEEP=1\n");
    assert!(limits_supported("darwin", &request).is_err() && ["linux", "windows"].iter().all(|os| limits_supported(os, &request).is_ok()));
}
