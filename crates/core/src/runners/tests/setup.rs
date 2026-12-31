//! Setup, retry, update and removal.
use super::*;
use crate::runners::ipc::{HelperRequest, HelperResult, MAX_REQUEST, Message, PROTOCOL, dispatch, exchange, read_request};
use crate::runners::lifecycle::{clone_request, rollback_runner, update_runner};
use crate::runners::settings::reconfigure;
use crate::runners::native::{apple_script_string, shell_quote, socket_owner, trusted_executable};
use crate::runners::record::*;
use crate::runners::request::{FolderGrant, OUTBOUND_WEB, READ_ONLY, READ_WRITE, base, check_path_syntax, default_workspace, install_dir};
use crate::runners::setup::{control, grant_problem, repair, workspace_parent_problem};
use crate::runners::shared::{load_priors, priors_path};
use crate::runners::target::Target;
use crate::runners::{Person, find_remote, plan_removal, service, static_token, uninstall};
use crate::task::Cancelled;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use tokio::io::AsyncWriteExt;

fn mode(path: &str) -> u32 {
    std::fs::metadata(path).unwrap().mode() & 0o777
}

fn unregister() -> RemoveOptions {
    RemoveOptions { unregister: true, token: TOKEN.into(), ..everything() }
}

/// An existing folder of root that a runner may be granted. The fake never
/// changes it.
pub(super) fn root_folder() -> Option<&'static str> {
    ["/opt", "/srv", "/mnt"].into_iter().find(|d| std::fs::metadata(d).is_ok_and(|i| i.is_dir() && i.uid() == 0))
}

#[test]
fn install_retry_and_remove() {
    let request = setup_base();
    let name = request.name.as_str();
    let host = Fake::default();
    host.state().fail_token = true;
    let seen = Mutex::new(vec![]);
    let set_up = |request: &Request, token: &str| install(&go(), &host, request, token, me(), &|step| seen.lock().unwrap().push(step));
    let mut record = unfinished(set_up(&request, TOKEN), "registration failed");
    assert_eq!([REGISTER, USER].map(|s| record.step(s).status.clone()), [FAILED, DONE]);
    assert!(!seen.lock().unwrap().is_empty() && !format!("{seen:?} {record:?}").contains(TOKEN));
    let copies = [journal_dir(), owner_dir(me())].map(|d| format!("{d}/{name}.json"));
    for copy in &copies {
        assert!(!read(copy).contains(TOKEN), "{copy} contains the registration token");
    }
    let ran = host.state().registered[0].clone();
    assert!(ran.starts_with(&format!("ACTIONS_RUNNER_INPUT_TOKEN={TOKEN} --unattended")), "the token must travel in the environment: {ran}");

    refused(set_up(&Request { labels: vec!["different".into()], ..request.clone() }, TOKEN), "different settings");
    refused(set_up(&request, ""), "registration token is needed");
    host.state().fail_token = false;
    let record = set_up(&request, TOKEN).unwrap();
    assert!(record.installed && record.complete());
    assert!(host.state().created == 1 && host.state().docker_adds == 1);
    assert_eq!([owner_dir(me()), journal_dir()].map(|d| mode(&d)), [0o700; 2], "both journal folders are private");
    // The owner's copy is for display: editing it must not change what the helper acts on.
    put(&copies[1], &read(&copies[1]).replacen(r#""workspace_created": true"#, r#""workspace_created": false"#, 1));
    let loaded = load_record(name).unwrap();
    assert!(loaded.workspace_created && !loaded.workspace.is_empty());
    assert!(lock_runner("../../etc/x").is_err(), "a name with a path must not reach the lock path");
    assert_eq!((mode(&base()), mode(&state_dir())), (0o755, 0o711), "the base stays listable and the state folder traverse-only");
    assert_eq!(list().iter().map(|r| r.request.name.as_str()).collect::<Vec<_>>(), [name]);

    control(&host, name, "stop", false, me()).unwrap();
    assert!(!host.state().service.running);
    host.state().busy = true;
    refused(control(&host, name, "restart", false, me()), "running a job");
    refused(control(&host, name, "restart", false, me() + 1), "another user");
    let take_away = |options: &RemoveOptions| remove(&go(), &host, name, options, me(), &quiet);
    refused(take_away(&unregister()), "running a job");
    host.state().busy = false;
    refused(take_away(&RemoveOptions { unregister: true, ..RemoveOptions::default() }), "removal token");
    take_away(&unregister()).unwrap();
    assert!(host.state().users.is_empty() && host.state().grants.is_empty() && host.state().docker_adds == 1);
    assert!(is_missing(&load_record(name).unwrap_err()) && !exists(&install_dir(name)));
}

// A runner saved by a version that managed GitHub Enterprise keeps its host: nothing reaches that
// host or github.com, and it can still be removed from this computer.
#[tokio::test]
async fn legacy_enterprise_runner() {
    let (host, request) = installed("build");
    let mut record = load_record("build").unwrap();
    for (legacy_host, scope, name) in [("ghe.example.com", "repo", "octo/app"), ("github.com", "enterprise", "acme")] {
        let legacy = Target { host: legacy_host.into(), scope: scope.into(), name: name.into() };
        record.request.target = legacy.clone();
        record.save().unwrap();
        let loaded = load_record("build").unwrap();
        assert_eq!(loaded.request.target, legacy);
        refused(add(&host, &loaded.request), "migration");
        assert_eq!(host.state().registered.len(), 1, "a legacy setup was resumed");
        let options = RemoveOptions { unregister: true, token: TOKEN.into(), ..RemoveOptions::default() };
        refused(delete(&host, "build", &options), "without unregistering");
        refused(uninstall(&go(), "build", options, Some(static_token(TOKEN.into())), &quiet).await, "without unregistering");
        let client = crate::githubapi::Client::new("x").unwrap();
        refused(find_remote(&client, &legacy, "build").await, "migration");
    }
    delete(&host, "build", &everything()).unwrap();
    drop(request);
}

// A removal that failed at the user step finishes on retry and says the workspace it already
// deleted is gone, not that it is kept.
#[test]
fn removal_retry_after_the_user_step_failed() {
    let (host, _) = installed("build");
    host.state().delete_error = Some("the profile is in use");
    refused(delete(&host, "build", &everything()), "in use");
    host.state().delete_error = None;
    let mut record = delete(&host, "build", &everything()).unwrap();
    assert!(record.step("remove: workspace").detail.starts_with("Already deleted"));
    assert!(host.state().users.is_empty() && record.step("remove: user").status == DONE);
}

#[test]
fn an_unknown_user_is_not_an_error() {
    assert_eq!(crate::runners::native_host().lookup_user("ghr-no-such-user").unwrap(), None);
}

#[test]
fn an_existing_user_is_kept_on_removal() {
    let mut request = Request { create_user: false, docker: false, ..setup_base() };
    let host = Fake::default();
    host.state().users.insert(request.user.clone(), own_account(&request.user));
    add(&host, &request).unwrap();
    let mut record = delete(&host, &request.name, &RemoveOptions { delete_user: true, ..RemoveOptions::default() }).unwrap();
    assert!(host.state().users.contains_key(&request.user) && record.step("remove: user").detail.contains("existed before"));
    assert_eq!(record.step("remove: unregister").status, SKIPPED);
    host.state().users.insert("boss".into(), Account { name: "boss".into(), uid: 501, admin: true, ..Account::default() });
    (request.name, request.user) = ("other".into(), "boss".into());
    refused(add(&host, &request), "administrator");
}

#[test]
fn cancel_and_lock() {
    let request = setup_base();
    let mut error = install(&cancelled(), &Fake::default(), &request, TOKEN, 0, &quiet).unwrap_err().downcast::<Incomplete>().unwrap();
    assert!(error.cause.is::<Cancelled>());
    assert_eq!(error.record.step(USER).status, CANCELLED);
    let _lock = lock_runner(&request.name).unwrap();
    refused(add(&Fake::default(), &request), "in progress");
}

#[test]
fn folders_that_may_be_granted() {
    setup_base();
    // Not in the temporary folder: macOS keeps it under /private, which is never grantable.
    let home = tempfile::tempdir_in(".").unwrap();
    let home = std::fs::canonicalize(home.path()).map(|p| (p.to_str().unwrap().to_owned(), home)).unwrap();
    let (home, _keep) = (&home.0, &home.1);
    let person = Person { id: me().to_string(), name: "me".into(), home: home.clone() };
    for folder in ["project", ".ssh", ".config/github-runner-manager"] {
        std::fs::create_dir_all(format!("{home}/{folder}")).unwrap();
    }
    assert!(!grant_problem(&format!("{home}/project"), Some(&person)).unwrap().is_empty());
    symlink("/etc", format!("{home}/etc-link")).unwrap();
    for (path, want) in [
        (format!("{home}/etc-link"), "system location"),
        (home.clone(), "not the whole home"),
        (format!("{home}/.ssh"), "credentials"),
        (format!("{home}/.config"), "credentials"),
        (format!("{home}/missing"), "No such file"),
        ("/Users/somebody-else/x".into(), "No such file"),
    ] {
        refused(grant_problem(&path, Some(&person)), want);
    }
    BASE.set(Some("/opt/github-runner-manager".into()));
    refused(check_path_syntax("/opt"), "own files"); // a parent of every runner's credentials
}

#[test]
fn the_helper_answers_only_known_operations() {
    let request = setup_base();
    let host = Fake::default();
    let ask = |request: HelperRequest| dispatch(&go(), &host, request, 0, &quiet);
    assert_eq!(ask(HelperRequest::new("shell", "")).error, "unknown helper operation");
    assert!(!ask(HelperRequest::new("install", "")).error.is_empty(), "installed without settings");
    let install = HelperRequest { request: Some(request.clone()), token: TOKEN.into(), ..HelperRequest::new("install", "") };
    assert_eq!(ask(install).error, "");
    let logs = ask(HelperRequest::new("logs", &request.name));
    assert!(!logs.text.is_empty() && !logs.text.contains("AABBCCDDEEFFGGHHIIJJKKLLMMNNO"), "{logs:?}");
}

#[tokio::test]
async fn requests_and_steps_travel_over_the_socket() {
    let (client, server) = tokio::io::duplex(1 << 16);
    let helper = async {
        let (reader, mut writer) = tokio::io::split(server);
        let request = read_request(&mut tokio::io::BufReader::new(reader)).await.unwrap();
        let step = Message { step: Some(Step { name: USER.into(), status: DONE.into(), detail: String::new() }), result: None };
        let result = Message { step: None, result: Some(HelperResult { text: request.op, ..HelperResult::default() }) };
        for message in [step, result] {
            writer.write_all(format!("{}\n", serde_json::to_string(&message).unwrap()).as_bytes()).await.unwrap();
        }
    };
    let steps = Mutex::new(0);
    let count = |_| *steps.lock().unwrap() += 1;
    let cancel = go();
    let ((), result) = tokio::join!(helper, exchange(&cancel, client, HelperRequest::new("logs", ""), &count));
    assert_eq!((result.unwrap().text.as_str(), *steps.lock().unwrap()), ("logs", 1));

    for (payload, want) in [
        ([vec![0; MAX_REQUEST + 10], b"\n".to_vec()].concat(), "oversized"),
        (b"{\"v\":1,\"op\":\"logs\"}\n".to_vec(), "different versions"),
        (format!("{{\"v\":{PROTOCOL},\"op\":\"logs\"}}\n").into_bytes(), ""),
    ] {
        let read = read_request(&mut &payload[..]).await;
        if want.is_empty() { assert_eq!(read.unwrap().op, "logs") } else { _ = refused(read, want) }
    }
}

#[test]
fn the_helper_checks_its_socket_and_program() {
    setup_base();
    let folder = scratch("socket");
    let set = |path: &str, mode| std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    let socket = format!("{folder}/s");
    let _listener = UnixListener::bind(&socket).unwrap();
    set(&folder, 0o755);
    refused(socket_owner(&socket), "private folder");
    set(&folder, 0o700);
    if me() != 0 {
        assert_eq!(i64::from(socket_owner(&socket).unwrap()), me());
    }
    assert_eq!(shell_quote(&["/Applications/My App.app/x".into(), "it's".into()]), r"'/Applications/My App.app/x' 'it'\''s'");
    assert_eq!(apple_script_string(r#"a "b" \c"#), r#""a \"b\" \\c""#);

    let program = format!("{folder}/ghrunner");
    put(&program, "");
    set(&program, 0o775);
    let user = u32::try_from(me()).unwrap();
    assert!(trusted_executable(Path::new(&program), user).is_err(), "a group-writable program was trusted");
    set(&program, 0o755);
    if cfg!(target_os = "linux") && me() != 0 {
        assert!(trusted_executable(Path::new(&program), user).is_err(), "on Linux the program must belong to root");
    }
}

// Two runners share one user, its Docker access and a folder. Removing the first keeps everything
// the second needs and hands over ownership; the last removal undoes it all.
#[test]
fn a_shared_user() {
    let Some(shared) = root_folder() else { return };
    let folder = |access: &str| vec![FolderGrant { path: shared.into(), access: access.into() }];
    let first = Request { folders: folder(READ_WRITE), outbound: OUTBOUND_WEB.into(), cpu_percent: 100, memory_mb: 1024, ..setup_base() };
    let host = Fake::default();
    add(&host, &first).unwrap();
    let second = Request { name: "build-02".into(), create_user: false, folders: folder(READ_ONLY), cpu_percent: 50, memory_mb: 0, ..first.clone() };
    refused(add(&host, &Request { outbound: String::new(), ..second.clone() }), "separate user");
    for folder in [journal_dir(), owner_dir(0)] {
        let _ = std::fs::remove_file(format!("{folder}/build-02.json"));
    }
    add(&host, &second).unwrap();
    {
        let state = host.state();
        assert_eq!(state.grants[shared], READ_WRITE, "a read-only runner took write access away from build-01");
        assert_eq!((state.snapshots, state.logins.len(), state.outbound.len()), (1, 1, 1));
        assert_eq!(state.limits.values().collect::<Vec<_>>(), [&(150, 0)], "one runner has no memory limit, so their containers have none");
    }
    let plan = plan_removal(&first.name, &RemoveOptions { delete_user: true, ..RemoveOptions::default() }).unwrap();
    assert!(format!("{plan:?}").contains("other runners use it (build-02)"), "{plan:?}");
    delete(&host, &first.name, &everything()).unwrap();
    {
        let state = host.state();
        assert!(state.users.contains_key(&first.user) && state.rootless.contains(&first.user), "the second runner lost its user or Docker");
        assert_eq!((state.grants[shared].as_str(), state.logins.len(), state.outbound.len()), (READ_ONLY, 1, 1));
        assert_eq!(state.limits.values().collect::<Vec<_>>(), [&(50, 0)]);
    }
    let heir = load_record("build-02").unwrap();
    assert!(heir.user_created && heir.rootless.is_some_and(|r| !r.subids.is_empty()), "ownership was not handed over");
    assert!(!load_priors(&first.user).unwrap().is_empty(), "the original permissions were forgotten");
    delete(&host, "build-02", &everything()).unwrap();
    let state = host.state();
    assert!(state.users.is_empty() && state.rootless.is_empty() && state.grants.is_empty() && state.logins.is_empty() && state.outbound.is_empty() && state.limits.is_empty());
    assert!(!exists(&priors_path(&first.user)));
}

// A grant that fails partway is in the journal and its original permissions are saved, so removal
// can undo the partial change.
#[test]
fn a_partial_grant_is_undone() {
    let Some(folder) = root_folder() else { return };
    let request = Request { folders: vec![FolderGrant { path: folder.into(), access: READ_ONLY.into() }], ..setup_base() };
    let host = Fake::default();
    host.state().fail_grant = true;
    let mut record = unfinished(add(&host, &request), "partway");
    assert_eq!(record.step(FOLDERS).status, FAILED);
    assert_eq!(record.grants.iter().map(|g| g.path.as_str()).collect::<Vec<_>>(), [folder]);
    assert_eq!(load_priors(&request.user).unwrap().len(), 1);
    host.state().fail_grant = false;
    host.state().grants.insert(folder.into(), "partial".into());
    delete(&host, &request.name, &RemoveOptions::default()).unwrap();
    assert!(host.state().grants.is_empty());
}

#[test]
fn a_running_job_is_protected() {
    let (host, _) = installed("build");
    host.state().busy = true;
    refused(repair(&go(), &host, "build", 0, false, &quiet), "running a job");
    repair(&go(), &host, "build", 0, true, &quiet).unwrap();
    host.state().busy = false;
    host.state().busy_error = Some("pgrep missing");
    refused(control(&host, "build", "stop", false, 0), "could not tell");
    control(&host, "build", "disable", false, 0).unwrap(); // interrupts nothing
}

#[test]
fn start_at_boot_stays_as_it_was_last_set() {
    let (host, _) = installed("build");
    let boot = || (host.state().service.start_at_boot, load_record("build").unwrap().request.start_at_boot);
    let again = || drop(repair(&go(), &host, "build", 0, false, &quiet).unwrap());
    control(&host, "build", "disable", false, 0).unwrap();
    again();
    assert_eq!(boot(), (false, false));
    host.state().service.start_at_boot = true; // as earlier versions left it: turned on, but not saved
    again();
    assert_eq!(boot(), (true, true));
    let mut saved = load_record("build").unwrap();
    saved.request.start_at_boot = false;
    saved.save().unwrap();
    let shown = service::inventory_on(&host).remove(0).record.request;
    assert!(shown.start_at_boot, "settings are edited as the service has them");
    reconfigure(&go(), &host, &saved.request, "", 0, false, &quiet).unwrap();
    assert_eq!(boot(), (false, false), "an explicit no counts");
    refused(add(&host, &Request { start_at_boot: true, ..saved.request.clone() }), "runner enable build");
    host.state().service.start_at_boot = true; // turned on by an earlier version again
    add(&host, &Request { start_at_boot: true, ..saved.request }).unwrap();
    assert_eq!(boot(), (true, true));
    // A setup that stopped after installing the service takes the new choice.
    let retry = |on: bool| {
        let mut record = load_record("build").unwrap();
        record.installed = false;
        record.save().unwrap();
        add(&host, &Request { start_at_boot: on, ..record.request }).unwrap();
        assert_eq!(boot(), (on, on));
    };
    retry(true);
    refused(add(&host, &Request { start_at_boot: false, ..load_record("build").unwrap().request }), "runner disable build");
    retry(false);
}

#[test]
fn update_and_rollback() {
    let (host, _) = installed("build");
    let install = install_dir("build");
    put(&format!("{install}/.runner"), "registration");
    put(&format!("{install}/bin/v"), "pinned");
    std::fs::create_dir_all(format!("{install}/externals")).unwrap();
    let marker = || read(&format!("{install}/bin/v"));
    let update = |version: &str| update_runner(&go(), &host, "build", version, 0, false, &quiet);
    host.state().busy = true;
    refused(update("9.9.9"), "running a job");
    host.state().busy = false;
    host.state().stage_hook = Some(Arc::new(|dir| {
        put(&format!("{dir}/bin/v"), "new");
        std::fs::create_dir_all(format!("{dir}/externals")).unwrap();
    }));
    let record = update("9.9.9").unwrap();
    let pinned = crate::runnerpkg::VERSION;
    assert_eq!((record.version.as_str(), record.previous_version.as_str(), marker().as_str()), ("9.9.9", pinned, "new"));
    assert!(host.state().service.running);
    assert_eq!(read(&format!("{install}/.runner")), "registration");
    assert_eq!(load_record("build").unwrap().version, "9.9.9");
    let record = rollback_runner(&host, "build", 0, false, &quiet).unwrap();
    assert_eq!((record.version.as_str(), record.previous_version.as_str(), marker().as_str()), (pinned, "9.9.9", "pinned"));
    assert!(exists(&format!("{install}/bin.9.9.9")), "the rolled-back version stays available");
    update("").unwrap(); // already current
}

#[test]
fn settings_change_in_place() {
    let Some(folder) = root_folder() else { return };
    let grant = |access: &str| vec![FolderGrant { path: folder.into(), access: access.into() }];
    let request = Request { folders: grant(READ_WRITE), ..setup_base() };
    let host = Fake::default();
    add(&host, &request).unwrap();
    assert!(host.state().grants[folder] == READ_WRITE && host.state().rootless.contains(&request.user));
    let change = |want: &Request| reconfigure(&go(), &host, want, "", 0, false, &quiet);
    refused(change(&Request { user: "someone-else".into(), create_user: false, ..request.clone() }), "does not exist");
    let mut want = Request { folders: grant(READ_ONLY), docker: false, labels: vec!["gpu".into()], start_at_boot: !request.start_at_boot, ..request.clone() };
    let record = change(&want).unwrap();
    assert!(host.state().grants[folder] == READ_ONLY && host.state().rootless.is_empty() && record.rootless.is_none());
    assert!(record.complete() && record.request.labels == ["gpu"] && record.request.start_at_boot != request.start_at_boot);
    want.folders.clear();
    change(&want).unwrap();
    delete(&host, &request.name, &RemoveOptions::default()).unwrap();
    assert!(host.state().grants.is_empty());
}

#[test]
fn clones_get_a_user_each() {
    let (host, request) = installed("build-01");
    let clone = clone_request("build-01", "build-02").unwrap();
    assert_eq!((clone.name.as_str(), clone.workspace.as_str(), clone.user.as_str(), &clone.labels, &clone.target), ("build-02", "", "ghr-build-02", &request.labels, &request.target));
    // Names cut to the same user name must still get a user each.
    let name = "build-with-a-very-long-runner-name";
    let long = Request { name: name.into(), user: default_user(name), ..request };
    add(&host, &long).unwrap();
    let mut users = BTreeSet::from([long.user]);
    for i in 2..4 {
        let copy = clone_request(name, &format!("{name}-{i}")).unwrap();
        assert!(users.insert(copy.user.clone()), "{copy:?}");
    }
    assert!(clone_request("build-01", "build-01").is_err());
}

// A user created under a name of its own is shared with the clone, not created again.
#[test]
fn clones_share_a_custom_user() {
    let request = Request { user: "github".into(), ..setup_base() };
    let host = Fake::default();
    add(&host, &request).unwrap();
    for name in ["build-01-2", "build-01-3"] {
        let clone = clone_request("build-01", name).unwrap();
        assert!(clone.user == "github" && !clone.create_user, "{clone:?}");
        add(&host, &clone).unwrap();
    }
    delete(&host, "build-01-3", &everything()).unwrap();
    assert!(host.state().users.contains_key("github"));
}

// A runner removed with its workspace kept leaves its record behind; adding it again must reinstall
// it, not replay the old steps as done.
#[test]
fn reinstall_after_keeping_the_workspace() {
    let (host, request) = installed("build");
    let record = delete(&host, "build", &RemoveOptions { unregister: true, token: TOKEN.into(), ..RemoveOptions::default() }).unwrap();
    assert!(!record.installed && !record.registered);
    load_record("build").unwrap();
    let record = add(&host, &request).unwrap();
    // config.sh runs three times: register, remove, register again.
    assert!(record.installed && record.registered && host.state().registered.len() == 3 && exists(&install_dir("build")));
    assert!(!record.steps.iter().any(|s| s.name.starts_with("remove: ")), "{:?}", record.steps);
}

#[test]
fn removal_states() {
    let step = |name: &str, status: &str| Step { name: name.into(), status: status.into(), detail: String::new() };
    let files = "remove: runner files";
    for (steps, installed, want) in [
        (vec![step(USER, DONE)], true, Removal::Never),
        (vec![step(USER, DONE), step(files, DONE), step("remove: workspace", SKIPPED)], false, Removal::Done),
        (vec![step("remove: stop service", DONE), step(files, FAILED)], false, Removal::Unfinished),
        (vec![step(files, DONE)], true, Removal::Unfinished),
    ] {
        assert_eq!(Record { steps: steps.clone(), installed, ..Record::default() }.removal(), want, "{steps:?}");
    }
    let request = setup_base();
    Record { request: request.clone(), steps: vec![step(files, FAILED)], ..Record::default() }.save().unwrap();
    refused(add(&Fake::default(), &request), "did not finish");
}

// Force removes a runner although steps fail, and says what stays.
#[test]
fn a_forced_removal_goes_on_after_failures() {
    let (host, request) = installed("build");
    host.state().fail_token = true;
    host.state().busy = true;
    host.state().delete_error = Some("the user has running processes");
    let mut options = unregister();
    refused(delete(&host, "build", &options), "running a job");
    host.state().busy = false;
    refused(delete(&host, "build", &options), "GitHub removal failed");
    options.force = true;
    let left = delete(&host, "build", &options).unwrap().left;
    let text = left.join("\n");
    assert!(left.len() == 2 && text.contains("unregister: GitHub removal failed") && text.contains("running processes") && !text.contains(TOKEN), "{text}");
    assert!(!exists(&install_dir("build")) && !exists(&default_workspace("build")) && !host.state().service.installed);
    // The user setup created is still there, so its record stays and the name can be set up again.
    let kept = load_record("build").unwrap();
    assert!(kept.removed() && kept.user_created && !kept.has_registration());
    host.state().fail_token = false;
    let record = add(&host, &request).unwrap();
    assert!(record.registered && record.left.is_empty() && host.state().registered.last().unwrap().ends_with(" --replace"));
}

// A runner removed without its work folder and user stays listed for them; removing it again clears it.
#[test]
fn removing_again_clears_the_entry() {
    let (host, _) = installed("build");
    let record = delete(&host, "build", &RemoveOptions::default()).unwrap();
    assert!(record.kept_by_setup().len() == 2 && record.left.is_empty());
    let rows = service::inventory_on(&host);
    assert!(rows[0].problem.starts_with("Removed; kept its work folder"), "{rows:?}");
    let record = delete(&host, "build", &RemoveOptions::default()).unwrap();
    assert!(record.left.len() == 2 && exists(&default_workspace("build")));
    assert!(is_missing(&load_record("build").unwrap_err()));
}

#[test]
fn forced_removal_of_a_damaged_record() {
    let (host, _) = installed("build");
    let journal = format!("{}/build.json", journal_dir());
    put(&journal, "{");
    refused(delete(&host, "build", &RemoveOptions::default()), "damaged");
    let force = RemoveOptions { force: true, ..RemoveOptions::default() };
    assert!(is_missing(&delete(&host, "other", &force).unwrap_err()));
    let record = delete(&host, "build", &force).unwrap();
    assert!(record.left.len() == 1 && !host.state().service.installed && !exists(&install_dir("build")) && exists(&default_workspace("build")));
    assert!(list_strict().unwrap().is_empty() && exists(&format!("{journal}.damaged")));
}

#[cfg(target_os = "macos")]
#[test]
fn members_of_a_group_are_read() {
    use crate::runners::native::macos::group_members;
    for (text, want) in [
        ("No such key: GroupMembership\n", &[][..]), // a group created a moment ago
        ("GroupMembership: ghr-a ghr-b\n", &["ghr-a", "ghr-b"]),
        ("GroupMembership:\n ghr-a\n", &["ghr-a"]),
        ("<dscl_cmd> DS Error: -14136 (eDSRecordNotFound)\n", &[]),
    ] {
        assert_eq!(group_members(text), want, "{text}");
    }
}

#[test]
fn a_work_folder_may_be_directly_on_a_drive() {
    workspace_parent_problem("/", None).unwrap();
    assert!(workspace_parent_problem("/etc", None).is_err(), "a system folder");
    assert!(grant_problem("/", None).is_err(), "a whole drive as an extra folder");
}
