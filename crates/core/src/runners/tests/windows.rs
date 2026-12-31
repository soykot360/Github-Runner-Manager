use super::super::audit::{AuditEntry, append_audit, verify_audit};
use super::super::ipc::{HelperRequest, Message, PROTOCOL, exchange, serve_connection};
use super::super::native::{self, acl_entries_for, dacl_parts, helper_pipe, is_inherited, pipe_name};
use super::super::native_host;
use super::super::paths::{exists, gone, join, resolve, within};
use super::super::record::{ensure_state_dir, list};
use super::super::request::{base, check_path_syntax, install_dir, service_name};
use super::super::shared::load_added_rights;
use super::super::toolchains::{Change, change_cache, tool_cache};
use super::*;
use native::checks::{hold_profile, install_service_without_start, in_job, join_job, limited_job, rights, set_right, hive_loaded, unload_hives, unseal};
use tokio::net::windows::named_pipe::ClientOptions;

/// Whether this is a disposable machine the tests may change.
fn disposable() -> bool {
    let wanted = std::env::var("GHRM_WINDOWS_HOST_TEST").is_ok_and(|v| v == "1");
    assert!(!wanted || native::privileged(), "GHRM_WINDOWS_HOST_TEST needs administrator rights");
    wanted
}

/// The app reads the records while a change writes them.
#[test]
fn a_record_that_is_being_read_is_still_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("a.json");
    std::fs::write(&path, "old").unwrap();
    let reader = std::fs::File::open(&path).unwrap();
    let done = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        drop(reader);
    });
    super::super::record::replace_file(path.to_str().unwrap(), b"new", 0o644).unwrap();
    done.join().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
}

#[test]
fn access_lists_are_split_into_their_entries() {
    let (flags, entries) = dacl_parts("O:BAG:SYD:PAI(A;OICI;FA;;;SY)(A;OICIID;0x1200a9;;;S-1-5-21-1-2-3-1001)S:AI(AU;SA;FA;;;WD)");
    assert_eq!((flags, entries.len()), ("PAI", 2));
    assert!(is_inherited(entries[1]) && !is_inherited(entries[0]));
    let (own, others) = acl_entries_for(entries, "s-1-5-21-1-2-3-1001");
    assert_eq!((own.len(), others.len()), (1, 1));
    assert_eq!(dacl_parts("D:P"), ("P", vec![]));
}

#[test]
fn only_plain_drive_paths_are_accepted() {
    setup_base();
    let temp = format!(r"{}\Temp", std::env::var("SystemRoot").unwrap());
    let bad = [r"relative\dir", r"\\server\share\x", r"\\?\C:\x", r"C:\data:stream", r"C:\a\..\b", r"C:\100%", r"C:\", &temp, &base(), &join(&base(), "work")];
    for path in bad {
        assert!(check_path_syntax(path).is_err(), "{path} accepted");
    }
    for path in [r"C:\work\builds", r"D:\cache"] {
        check_path_syntax(path).unwrap();
    }
    assert!(within(r"c:\WORK\builds\x", r"C:\work\builds"));
    assert!(!within(r"C:\work\builds2", r"C:\work\builds"));
}

/// The program waits for a line, so it is in the job before it asks for memory.
#[test]
fn a_job_over_its_memory_limit_gets_an_error() {
    let run = |memory: i64| {
        let script = "$ErrorActionPreference = 'Stop'; [Console]::ReadLine() | Out-Null; $a = New-Object byte[] 700MB; exit 0";
        let mut child = std::process::Command::new("powershell").args(["-NoProfile", "-Command", script]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let job = limited_job(150, memory).unwrap();
        join_job(&job, child.id()).unwrap();
        assert!(in_job(child.id()).unwrap());
        drop(job); // the limit outlives the handle
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"\r\n").unwrap();
        child.wait().unwrap().success()
    };
    assert!(run(4096), "a job within its limit failed");
    assert!(!run(512), "a job got more memory than its limit");
}

/// The runner reads its key with ProtectedData.Unprotect, machine scope, no
/// entropy.
#[test]
fn a_protected_runner_key_opens_as_the_runner_opens_it() {
    let key = br#"{"d":"secret"}"#;
    let sealed = native::protect_runner_key(key.to_vec()).unwrap();
    assert!(!sealed.windows(key.len()).any(|w| w == key), "the key is stored in plain text");
    assert_eq!(unseal(&sealed).unwrap(), key);
    assert!(native::protect_runner_key(vec![]).is_err());
}

/// The access policy looks up the requester by its qualified name
/// (COMPUTER\name): an administrator must still be found as one.
#[test]
fn people_are_found_by_their_qualified_name() {
    let me = native::person(&native::current_id()).unwrap();
    assert!(me.name.contains('\\') && !me.home.is_empty(), "{me:?}");
    assert_eq!(native::person_named(&me.name).as_ref(), Some(&me));
    assert_eq!(native_host().lookup_user(&me.name).unwrap().unwrap().sid, me.id);
    assert!(native_host().lookup_user("nobody-has-this-name").unwrap().is_none());
    assert_eq!(native::group_named("Administrators").as_deref(), Some("S-1-5-32-544"));
    assert!(native::group_ids(&me).len() > 1);
}

#[test]
fn the_computer_reports_its_health() {
    let (free, total) = native::disk_space(r"C:\").unwrap();
    assert!(0 < free && free <= total);
    let (total, available) = native::memory().unwrap();
    assert!(0 < available && available <= total);
    assert!(!native::hostname().is_empty() && native::default_base().ends_with(r"\github-runner-manager"));
    assert!(native::system_roots().len() >= 9);
}

#[tokio::test]
async fn the_helper_answers_over_its_pipe() {
    let (name, server) = helper_pipe().unwrap();
    assert!(pipe_name(&name) && !pipe_name(&format!("{name}0")) && !pipe_name(r"\\.\pipe\other"));
    let client = ClientOptions::new().open(&name).unwrap();
    assert!(ClientOptions::new().open(&name).is_err(), "a second client was let in");
    server.connect().await.unwrap();
    let cancel = go();
    let helper = serve_connection(&cancel, client, -1);
    let (result, served) = tokio::join!(exchange(&cancel, server, HelperRequest::new("nonsense", ""), &quiet), helper);
    served.unwrap();
    assert!(!result.unwrap().error.is_empty());
}

/// The requester quitting or cancelling closes the pipe, which must stop the
/// operation; its reply then has nobody to go to.
#[tokio::test]
async fn a_closed_pipe_stops_the_helper() {
    use tokio::io::AsyncWriteExt;
    let (name, mut server) = helper_pipe().unwrap();
    let client = ClientOptions::new().open(&name).unwrap();
    server.connect().await.unwrap();
    let request = HelperRequest { version: PROTOCOL, wait: true, action: "start".into(), ..HelperRequest::new("control", "none") };
    server.write_all(format!("{}\n", serde_json::to_string(&request).unwrap()).as_bytes()).await.unwrap();
    let closing = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        drop(server);
    };
    let cancel = go();
    let served = async { tokio::time::timeout(Duration::from_secs(20), serve_connection(&cancel, client, -1)).await };
    assert!(tokio::join!(served, closing).0.is_ok(), "the helper went on without its requester");
    assert_eq!(serde_json::to_string(&Message::default()).unwrap(), "{}");
}

#[test]
fn the_audit_trail_is_written() {
    if !disposable() {
        return;
    }
    setup_base();
    for op in ["install", "remove"] {
        append_audit(AuditEntry { op: op.into(), ..AuditEntry::default() }).unwrap();
    }
    let report = verify_audit();
    assert!(report.ok && report.entries == 2, "{report:?}");
}

/// Changes the machine: it creates and deletes a local account.
#[test]
fn a_runner_account_is_limited_works_and_leaves_nothing() {
    if !disposable() {
        eprintln!("skipped: set GHRM_WINDOWS_HOST_TEST=1 and run elevated on a disposable machine");
        return;
    }
    setup_base();
    let (host, cancel) = (native_host(), go());
    let name = format!("ghrmt{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let account = host.create_user(&name, "").unwrap();
    struct Remove(Account);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = native_host().delete_user(&self.0);
        }
    }
    let remove = Remove(account.clone());
    assert!(!account.admin && !account.sid.is_empty() && account.uid > 0, "{account:?}");
    assert_eq!(host.user_problems(&cancel, &account), Vec::<String>::new());

    ensure_state_dir().unwrap();
    assert!(!host.can_access(&cancel, &account, &base(), "write"));
    assert!(list().is_empty());

    // The service right is recorded before it is added, and taken back only
    // when the manager added it.
    let service_right = || rights(&account).contains(&"SeServiceLogonRight".to_owned());
    assert!(!service_right());
    for _ in 0..2 {
        native::ensure_right(&account, "SeServiceLogonRight").unwrap();
    }
    assert_eq!(load_added_rights(&name).unwrap(), ["SeServiceLogonRight"]);
    assert!(service_right());
    host.release_rights(&account).unwrap();
    assert!(!service_right() && load_added_rights(&name).unwrap().is_empty());
    set_right(&account, "SeServiceLogonRight", true); // the user had it before setup
    native::ensure_right(&account, "SeServiceLogonRight").unwrap();
    host.release_rights(&account).unwrap();
    assert!(service_right(), "a right that predates setup was revoked");
    set_right(&account, "SeServiceLogonRight", false);

    // Docker, where the machine has it set up for the group.
    if std::env::var("GHRM_WINDOWS_DOCKER_TEST").is_ok_and(|v| v == "1") {
        let docker = crate::platform::look_path("docker").unwrap().display().to_string();
        let reach = || host.run_as(&cancel, &account, &base(), &[], &docker, &["version", "--format", "{{.Server.Version}}"]);
        assert!(host.docker().supported, "{:?}", host.docker());
        assert!(reach().is_err(), "an account outside the group reached Docker");
        assert_eq!([true, true].map(|add| host.docker_group(&account, add).unwrap()), [true, false]);
        reach().unwrap();
        assert_eq!([false, false].map(|add| host.docker_group(&account, add).unwrap()), [true, false]);
        assert!(reach().is_err());
    }

    // Granted folders.
    let shared = join(&base(), "shared");
    std::fs::create_dir(&shared).unwrap();
    let before = host.snapshot_acl(&shared, &account, true).unwrap();
    assert!(!host.can_access(&cancel, &account, &shared, "write"));
    host.grant(&shared, &account, "write", &before).unwrap();
    assert!(host.can_access(&cancel, &account, &shared, "write"));
    host.restore_acl(&shared, &account, &before).unwrap();
    assert!(!host.can_access(&cancel, &account, &shared, "write"));

    // Programs run as the account.
    let work = join(&base(), "work");
    std::fs::create_dir(&work).unwrap();
    native::give_to(&work, &account).unwrap();
    std::fs::write(join(&work, "who.cmd"), "@echo user=%USERNAME% token=%GHRM_T%\r\n@whoami\r\n").unwrap();
    let output = host.run_as(&cancel, &account, &work, &["GHRM_T=passed".into()], "who.cmd", &["arg one"]).unwrap();
    assert!(output.to_lowercase().contains(&format!(r"\{name}")) && output.contains("token=passed"), "{output}");
    assert!(host.run_as(&cancel, &account, &work, &[], "who.cmd", &["a&b%PATH%"]).is_err());
    std::fs::write(join(&work, "fail.cmd"), "@echo broken\r\n@exit /b 3\r\n").unwrap();
    let failed = host.run_as(&cancel, &account, &work, &[], "fail.cmd", &[]).unwrap_err();
    assert_eq!((failed.code, failed.brief(1).as_str()), (Some(3), "broken"));

    // Toolchains: the script makes the cache folder it links into, and is
    // longer than a Windows command line may be.
    let store = join(&base(), "store"); // readable by runner accounts, like the real store
    std::fs::create_dir(&store).unwrap();
    std::fs::write(join(&store, "node.txt"), "node").unwrap();
    let target = join(&work, r"_tool\node\24.0.0\x64");
    let done = format!("{target}.complete");
    let change = |how, from: &str| change_cache(&cancel, host, &account, how, &target, from).unwrap();
    change(Change::Link, &store);
    assert!(std::fs::symlink_metadata(&target).unwrap().is_symlink() && exists(&done));
    change(Change::Remove, "");
    assert!(gone(&target) && gone(&done) && exists(&join(&store, "node.txt")));
    change(Change::Copy, &store);
    assert!(std::fs::symlink_metadata(join(&target, "node.txt")).unwrap().is_file());
    change(Change::Remove, "");
    assert!(gone(&target) && gone(&done) && exists(&join(&store, "node.txt")));

    // The runner's .env names its own tool cache, keeping the other settings.
    let record = Record { request: Request { name: "envtest".into(), ..Request::default() }, ..Record::default() };
    let env = join(&install_dir("envtest"), ".env");
    std::fs::create_dir_all(install_dir("envtest")).unwrap();
    std::fs::write(&env, "LANG=C\r\nrunner_tool_cache=C:\\hostedtoolcache\r\n").unwrap();
    for _ in 0..2 {
        native::pin_tool_cache(&record, &account).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&env).unwrap(), format!("LANG=C\r\nRUNNER_TOOL_CACHE={}\r\n", tool_cache(&record)));

    // An existing service takes the same setup again, as an update gives it.
    let service = service_name(&name);
    let mut record = Record { request: Request { name: name.clone(), ..Request::default() }, ..Record::default() };
    for at_boot in [false, true] {
        record.request.start_at_boot = at_boot;
        install_service_without_start(&record, &account).unwrap();
        let state = host.service_state(&service).unwrap();
        assert_eq!((state.installed, state.running, state.start_at_boot), (true, false, at_boot));
    }
    host.control_service(&service, "disable").unwrap();
    assert!(!host.service_state(&service).unwrap().start_at_boot);
    host.remove_service(&service).unwrap();
    assert!(!host.service_state(&service).unwrap().installed);
    assert!(!host.busy(&record, &account).unwrap());

    // Removal unloads the account's registry hives: not loaded, and loaded
    // with a key held open, as the service manager leaves a stopped runner's.
    unload_hives(&account.sid).unwrap();
    hold_profile(&account);
    assert!(hive_loaded(&account.sid));
    unload_hives(&account.sid).unwrap();
    assert!(!hive_loaded(&account.sid) && !hive_loaded(&format!("{}_Classes", account.sid)));
    host.delete_user(&account).unwrap();
    std::mem::forget(remove);
    assert!(host.lookup_user(&name).unwrap().is_none());
    assert!(resolve(&base()).is_ok());
}
