//! Adoption, the audit trail, roles, shared state and its backup.
use super::setup::root_folder;
use super::*;
use crate::runners::adopt::adopt_request;
use crate::runners::audit::{audit_file, export_audit, read_audit, record_audit, verify_audit};
use crate::runners::backup::{MAX_BACKUP, V1, V2, MAX_STATE_FILE, StateBackup, backup_state, is_legacy_state_backup, open_state_backup, restore_state, seal_state_backup};
use crate::runners::host::AclRecord;
use crate::runners::ipc::{HelperRequest, HelperResult, Message, PROTOCOL, dispatch, exchange, read_request};
use crate::runners::native::{self, sudoers_rules};
use crate::runners::plan_removal;
use crate::runners::rbac::{AccessGrant, AccessPolicy, save_policy};
use crate::runners::record::*;
use crate::runners::request::{FolderGrant, READ_ONLY, READ_WRITE, install_dir};
use crate::runners::setup::repair;
use crate::runners::shared::{load_added_rights, load_priors, note_added_right, priors_path};
use serde_json::Value;
use tokio::io::AsyncWriteExt;

#[test]
fn adopts_a_runner_made_by_hand() {
    setup_base();
    let old = scratch("legacy");
    let file = |name: &str| format!("{old}/{name}");
    put(&file(".runner"), "\u{feff}{\"agentId\":7,\"agentName\":\"legacy-01\",\"poolName\":\"Default\",\"gitHubUrl\":\"https://github.com/octo/repo\",\"workFolder\":\"_work\"}");
    put(&file(".credentials"), r#"{"scheme":"OAuth"}"#);
    put(&file(".credentials_rsaparams"), r#"{"d":"secret"}"#);
    let mut service = "actions.runner.octo-repo.legacy-01.service\n".to_owned();
    if cfg!(target_os = "macos") {
        // svc.sh records the LaunchAgent of the folder's owner.
        service = format!("{}/Library/LaunchAgents/actions.runner.octo-repo.legacy-01.plist", std::env::var("HOME").unwrap());
    }
    put(&file(".service"), &service);
    let request = adopt_request(&old, vec!["gpu".into()]).unwrap();
    assert_eq!((request.name.as_str(), request.target.url().as_str(), request.group.as_str()), ("legacy-01", "https://github.com/octo/repo", ""));
    let host = Fake::default();
    let mut record = install(&go(), &host, &request, "", me(), &quiet).unwrap();
    assert!(record.registered && host.state().registered.is_empty(), "adoption must not register again");
    let moved: Value = serde_json::from_str(&read(&format!("{}/.runner", install_dir("legacy-01")))).unwrap();
    assert_eq!((moved["workFolder"].as_str().unwrap(), moved["agentId"].as_i64()), (request.workspace_for().as_str(), Some(7)));
    for name in [".runner", ".credentials", ".credentials_rsaparams", ".service"] {
        assert!(!exists(&file(name)), "the old folder could still run with its {name}");
    }
    assert!(record.step(REGISTER).detail.contains("actions.runner.octo-repo.legacy-01"));
}

#[test]
fn adoption_refuses_links() {
    setup_base();
    let old = scratch("legacy");
    put(&format!("{old}/.runner"), r#"{"agentName":"legacy-02","gitHubUrl":"https://github.com/octo/repo"}"#);
    put(&format!("{old}/.credentials_rsaparams"), "{}");
    std::os::unix::fs::symlink("/etc/passwd", format!("{old}/.credentials")).unwrap();
    let request = adopt_request(&old, vec![]).unwrap();
    let record = unfinished(install(&go(), &Fake::default(), &request, "", me(), &quiet), "not a regular file");
    assert!(!record.registered);
}

#[test]
fn the_audit_trail_shows_tampering() {
    setup_base();
    for op in ["install", "control", "logs", "remove"] {
        let request = HelperRequest { action: "stop".into(), request: Some(Request { name: "r1".into(), user: "u".into(), ..Request::default() }), ..HelperRequest::new(op, "r1") };
        let error = if op == "remove" { "boom".into() } else { String::new() };
        record_audit(&request, me(), &HelperResult { error, ..HelperResult::default() }).unwrap();
    }
    let entries = read_audit(0).unwrap();
    assert_eq!(entries.len(), 3, "reads are not audited, changes are");
    assert!(entries[2].result == "failed" && entries[1].detail == "stop" && entries[0].seq == 1 && entries[1].prev == entries[0].hash);
    let report = verify_audit();
    assert!(report.ok && report.entries == 3 && report.head == entries[2].hash, "{report:?}");
    assert_eq!(export_audit().unwrap().lines().count(), 3);

    let data = read(&audit_file());
    let lines: Vec<_> = data.lines().collect();
    let edited = lines[1].replacen("stop", "start", 1);
    put(&audit_file(), &format!("{}\n{edited}\n{}\n", lines[0], lines[2]));
    assert!(!verify_audit().ok && verify_audit().problem.contains("entry 2 was changed"));
    put(&audit_file(), &format!("{}\n{}\n", lines[0], lines[2]));
    assert!(!verify_audit().ok && verify_audit().problem.contains("missing"));
}

#[test]
fn roles_scope_helper_operations() {
    let request = setup_base();
    let host = Fake::default();
    install(&go(), &host, &request, TOKEN, me() + 1000, &quiet).unwrap(); // someone else's
    let ask = |request: HelperRequest| dispatch(&go(), &host, request, me(), &quiet).error;
    let stop = || HelperRequest { action: "stop".into(), ..HelperRequest::new("control", &request.name) };
    let audit = |action: &str| HelperRequest { action: action.into(), ..HelperRequest::new("audit", "") };
    let check = |error: String, want: &str| assert!(if want.is_empty() { error.is_empty() } else { error.contains(want) }, "{error:?}; want {want:?}");
    check(ask(stop()), "belongs to another user");
    check(ask(audit("list")), "role does not allow audit");
    let user = nix::unistd::User::from_uid(nix::unistd::Uid::current()).unwrap().unwrap();
    let grant = |role: &str, kind: &str, id: String| {
        let grants = vec![AccessGrant { role: role.into(), kind: kind.into(), name: "x".into(), id }];
        save_policy(&AccessPolicy { grants }).unwrap();
    };
    grant("auditor", "group", user.gid.to_string());
    check(ask(audit("verify")), "");
    check(ask(stop()), "belongs to another user");
    grant("operator", "user", me().to_string());
    check(ask(stop()), "");
    check(ask(HelperRequest { remove: Some(RemoveOptions::default()), ..HelperRequest::new("remove", &request.name) }), "belongs to another user");
    // What reaches further than any runner stays with administrators.
    let settings = |op: &str, request: Request| HelperRequest { request: Some(request), ..HelperRequest::new(op, "") };
    let own = Request { name: "own-01".into(), user: "ghr-own-01".into(), ..request.clone() };
    check(ask(settings("install", own.clone())), "ask an administrator of this computer to add the runner");
    check(ask(settings("change-user", request.clone())), "ask an administrator of this computer to move it to another user");
    let docker = Request { docker: true, docker_rootful: true, ..request.clone() };
    check(ask(settings("reconfigure", docker)), "to give it the computer's Docker");
    let folders = vec![FolderGrant { path: scratch("more"), access: READ_ONLY.into() }];
    check(ask(settings("reconfigure", Request { folders, ..request.clone() })), "to share more folders");
    check(ask(settings("reconfigure", Request { labels: vec!["gpu".into()], ..request.clone() })), "");
    grant("auditor", "user", me().to_string());
    check(ask(settings("install", own)), "ask an administrator");
    grant("operator", "user", me().to_string());
    let promote = HelperRequest { action: "grant".into(), role: "admin".into(), kind: "user".into(), ..HelperRequest::new("access", &user.name) };
    check(ask(promote), "role does not allow access");
    let last = read_audit(0).unwrap().pop().unwrap();
    assert_eq!((last.op.as_str(), last.result.as_str(), last.actor_id), ("access", "failed", me().to_string()), "refusals are audited with the requester");
}

#[test]
fn sudo_rules_start_only_the_helper() {
    let grants = [("operator", "group", "1500"), ("viewer", "user", "1600"), ("auditor", "user", "1700")]
        .map(|(role, kind, id)| AccessGrant { role: role.into(), kind: kind.into(), name: String::new(), id: id.into() });
    let rules = sudoers_rules(&grants, "/Applications/GitHub Runner Manager.app/Contents/MacOS/ghrunner");
    for want in [r"%#1500 ALL=(root) /Applications/GitHub\ Runner\ Manager.app/Contents/MacOS/ghrunner helper --socket *", "#1700 ALL=(root)"] {
        assert!(rules.contains(want), "{want}: {rules}");
    }
    assert!(!rules.contains("#1600"), "viewers never need the helper");
    assert_eq!(sudoers_rules(&grants[1..2], "/usr/bin/ghrunner"), "");
}

#[test]
fn a_batch_authorizes_each_operation() {
    let other = setup_base();
    let host = Fake::default();
    install(&go(), &host, &other, TOKEN, me() + 1000, &quiet).unwrap();
    let mine = Request { name: "mine-01".into(), user: "ghr-mine-01".into(), ..other.clone() };
    install(&go(), &host, &mine, TOKEN, me(), &quiet).unwrap();
    let stop = |name: &str| HelperRequest { action: "stop".into(), ..HelperRequest::new("control", name) };
    let ask = |batch: Vec<HelperRequest>| dispatch(&go(), &host, HelperRequest { batch, ..HelperRequest::new("batch", "") }, me(), &quiet);
    let nested = ask(vec![stop("mine-01"), HelperRequest::new("batch", "")]);
    assert!(nested.error.contains("nothing was changed") && nested.results.is_empty(), "{nested:?}");
    let results = ask(vec![stop("mine-01"), stop(&other.name)]).results;
    assert!(results.len() == 2 && results[0].error.is_empty() && results[1].error.contains("another user"), "{results:?}");
    let entries = read_audit(0).unwrap();
    assert!(matches!(&entries[..], [.., a, b] if a.result == "ok" && b.result == "failed"), "{entries:?}");
}

// When a peer's journal cannot be read, removing the other runner must change nothing shared: the
// user, the grant, its saved permissions and the peer's service all survive.
fn damaged_peer(damage: fn(&str)) {
    let Some(shared) = root_folder() else { return };
    let first = Request { folders: vec![FolderGrant { path: shared.into(), access: READ_WRITE.into() }], ..setup_base() };
    let host = Fake::default();
    add(&host, &first).unwrap();
    let second = Request { name: "build-02".into(), create_user: false, ..first.clone() };
    add(&host, &second).unwrap();
    let [own, peer] = [&first, &second].map(|r| format!("{}/{}.json", journal_dir(), r.name));
    let (good, before) = (read(&peer), read(&own));
    damage(&peer);
    fn unknown<T>(result: Result<T>) -> String {
        let error = result.err().expect("it went on without the peer");
        assert!(error.is::<DependenciesUnknown>(), "{error:#}");
        format!("{error:#}")
    }
    unknown(plan_removal(&first.name, &everything()));
    let error = unknown(delete(&host, &first.name, &everything()));
    assert!(error.contains("build-02") && error.contains("restore-runners"), "{error}");
    {
        let state = host.state();
        assert!(state.users.contains_key(&first.user) && state.grants[shared] == READ_WRITE && state.rootless.contains(&first.user) && state.service.installed);
    }
    assert!(!load_priors(&first.user).unwrap().is_empty() && read(&own) == before);
    unknown(repair(&go(), &host, &first.name, 0, true, &quiet));
    unknown(add(&host, &Request { name: "build-03".into(), ..second }));
    let (records, damaged) = list_all();
    assert!(records.len() == 1 && damaged.len() == 1 && damaged[0].name == "build-02", "{damaged:?}");
    // Once the journal is back, the usual cleanup proceeds.
    let _ = std::fs::remove_dir_all(&peer);
    put(&peer, &good);
    for name in [&first.name, "build-02"] {
        delete(&host, name, &everything()).unwrap();
    }
    let state = host.state();
    assert!(state.users.is_empty() && state.grants.is_empty() && state.rootless.is_empty());
}

#[test]
fn a_corrupt_peer_journal_stops_shared_changes() {
    damaged_peer(|path| put(path, r#"{"request": {"name": "build-02""#));
}

#[test]
fn an_unreadable_peer_journal_stops_shared_changes() {
    damaged_peer(|path| {
        std::fs::remove_file(path).unwrap();
        std::fs::create_dir(path).unwrap(); // reading it fails even as root
    });
}

// Rights the manager added (Windows: service sign-in) are taken back only when the last runner of a
// kept user goes; a deleted user's record goes too.
#[test]
fn rights_are_released_by_the_last_runner() {
    const RIGHT: &str = "SeServiceLogonRight";
    let first = setup_base();
    let host = Fake::default();
    add(&host, &first).unwrap();
    add(&host, &Request { name: "build-02".into(), create_user: false, ..first.clone() }).unwrap();
    note_added_right(&first.user, RIGHT).unwrap();
    delete(&host, &first.name, &RemoveOptions::default()).unwrap();
    assert!(host.state().released.is_empty(), "rights released while build-02 still runs as the user");
    load_record(&first.name).unwrap(); // stays for its kept workspace, but is no longer a peer
    delete(&host, "build-02", &RemoveOptions::default()).unwrap();
    assert_eq!(host.state().released, std::slice::from_ref(&first.user));
    // A user the manager deletes loses every right with the account.
    let third = Request { name: "build-03".into(), user: "ghr-build-03".into(), ..first };
    add(&host, &third).unwrap();
    note_added_right(&third.user, RIGHT).unwrap();
    delete(&host, "build-03", &everything()).unwrap();
    assert!(host.state().released.len() == 1 && load_added_rights(&third.user).unwrap().is_empty());
}

const PASSPHRASE: &[u8] = b"correct horse battery staple";

fn lose_state() {
    std::fs::remove_dir_all(state_dir()).unwrap();
}

fn with_runner(request: &Request) -> Fake {
    let host = Fake::default();
    install(&go(), &host, request, TOKEN, me(), &quiet).unwrap();
    host
}

#[test]
fn a_state_backup_is_restored() {
    let request = setup_base();
    let name = request.name.as_str();
    with_runner(&request);
    let record = load_record(name).unwrap();
    let grants = vec![AccessGrant { role: "auditor".into(), kind: "user".into(), name: "x".into(), id: "4242".into() }];
    save_policy(&AccessPolicy { grants }).unwrap();
    let backup = backup_state().unwrap();
    assert_eq!((backup.records.len(), backup.policy.grants.len(), backup.format.as_str()), (1, 1, V2));
    let file = seal_state_backup(&backup, PASSPHRASE).unwrap();
    assert!(!file.windows(name.len()).any(|w| w == name.as_bytes()), "the backup file is not encrypted");
    let backup = open_state_backup(&file, PASSPHRASE).unwrap();
    let report = restore_state(&backup).unwrap();
    assert!(report.restored.is_empty() && report.skipped[name].contains("already managed") && report.policy == "kept", "{report:?}");
    // The state folder is lost but the runner is still installed.
    lose_state();
    let report = restore_state(&backup).unwrap();
    assert!(report.restored == [name] && report.policy.starts_with("restored"), "{report:?}");
    assert_eq!(load_record(name).unwrap().steps, record.steps);
    lose_state();
    std::fs::remove_dir_all(install_dir(name)).unwrap();
    let report = restore_state(&backup).unwrap();
    assert!(report.restored.is_empty() && report.skipped[name].contains("not installed"), "{report:?}");
}

#[test]
fn a_state_backup_is_authenticated() {
    with_runner(&setup_base());
    let file = seal_state_backup(&backup_state().unwrap(), PASSPHRASE).unwrap();
    refused(open_state_backup(&file, b"a different passphrase"), "passphrase is wrong");
    assert!(open_state_backup(&file, b"short").is_err());
    for i in [0, 11, file.len() / 2, file.len() - 1] {
        let mut bad = file.clone();
        bad[i] ^= 1;
        assert!(open_state_backup(&bad, PASSPHRASE).is_err(), "changed at byte {i}");
    }
    assert!(open_state_backup(&file[..file.len() - 5], PASSPHRASE).is_err());
    assert!(open_state_backup(&[vec![0; MAX_STATE_FILE], file].concat(), PASSPHRASE).is_err());
}

#[test]
fn a_state_backup_with_invalid_entries_is_refused() {
    let request = setup_base();
    let user = request.user.clone();
    with_runner(&request);
    let good = backup_state().unwrap();
    let grant = |path: &str, access: &str| vec![AppliedGrant { path: path.into(), access: access.into(), traverse: vec![] }];
    let rights = |user: &str, right: &str| BTreeMap::from([(user.to_owned(), vec![right.to_owned()])]);
    let cases: [(&str, &dyn Fn(&mut StateBackup)); 11] = [
        ("duplicate runner", &|b| b.records.push(b.records[0].clone())),
        ("invalid request", &|b| b.records[0].request.user = "root".into()),
        ("negative owner", &|b| b.records[0].owner = -1),
        ("relative grant", &|b| b.records[0].grants = grant("etc", READ_ONLY)),
        ("unknown access", &|b| b.records[0].grants = grant("/srv", "all")),
        ("unknown role", &|b| b.policy.grants = vec![AccessGrant { role: "root".into(), kind: "user".into(), name: "x".into(), id: "1".into() }]),
        ("foreign priors", &|b| b.priors = BTreeMap::from([("someone".into(), BTreeMap::from([("/srv".into(), AclSnapshot::default())]))])),
        ("foreign rights", &|b| b.rights = rights("someone", "SeServiceLogonRight")),
        ("unknown right", &|b| b.rights = rights(&user, "SeDebugPrivilege")),
        ("v2 with checksum", &|b| b.checksum = "x".into()),
        ("unknown format", &|b| b.format = "ghrunner-state/9".into()),
    ];
    for (name, change) in cases {
        let mut bad = good.clone();
        change(&mut bad);
        let _ = std::fs::remove_dir_all(state_dir());
        refused(restore_state(&bad), "nothing was restored");
        assert!(list().is_empty(), "{name}: a journal was written");
    }
    for text in [r#"{"format":"ghrunner-state/2","records":[]} {}"#, r#"{"format":"ghrunner-state/1","records":[],"extra":1}"#, r#"{"format":"ghrunner-state/1","records":[null]}"#] {
        assert!(open_state_backup(text.as_bytes(), b"").is_err(), "{text}");
    }
}

// Version 1 files are plain checksummed JSON without saved permissions. They are still read; a
// runner whose permissions are no longer on record is not restored, because its removal could not
// undo its grants.
#[test]
fn a_version_1_state_backup_is_read() {
    let Some(folder) = root_folder() else { return };
    let request = Request { folders: vec![FolderGrant { path: folder.into(), access: READ_ONLY.into() }], ..setup_base() };
    let name = request.name.as_str();
    with_runner(&request);
    let mut old = StateBackup { format: V1.into(), records: list_strict().unwrap(), ..StateBackup::default() };
    old.checksum = old.sum().unwrap();
    let data = serde_json::to_string_pretty(&old).unwrap();
    assert!(is_legacy_state_backup(data.as_bytes()));
    let backup = open_state_backup(data.as_bytes(), b"").unwrap();
    // Journals lost, saved permissions still here: the runner comes back.
    std::fs::remove_file(format!("{}/{name}.json", journal_dir())).unwrap();
    let report = restore_state(&backup).unwrap();
    assert!(report.restored == [name] && report.format == V1, "{report:?}");
    lose_state();
    let report = restore_state(&backup).unwrap();
    assert!(report.restored.is_empty() && report.skipped[name].contains("version 1"), "{report:?}");
    let edited = data.replacen(r#""user_created": true"#, r#""user_created": false"#, 1);
    refused(open_state_backup(edited.as_bytes(), b""), "changed or damaged");
}

// A restore stopped between runners is completed by running it again.
#[test]
fn an_interrupted_restore_is_completed() {
    let Some(folder) = root_folder() else { return };
    let first = setup_base();
    let folders = vec![FolderGrant { path: folder.into(), access: READ_ONLY.into() }];
    let second = Request { name: "build-02".into(), user: "ghr-build-02".into(), folders, ..first.clone() };
    let host = with_runner(&first);
    install(&go(), &host, &second, TOKEN, me(), &quiet).unwrap();
    let backup = backup_state().unwrap();
    assert!(!backup.priors[&second.user].is_empty());
    lose_state();
    let blocked = priors_path(&second.user);
    std::fs::create_dir_all(&blocked).unwrap(); // reading it fails: the restore stops at build-02
    assert!(restore_state(&backup).is_err());
    assert_eq!(list().len(), 1);
    std::fs::remove_dir_all(blocked).unwrap();
    let report = restore_state(&backup).unwrap();
    assert!(report.restored == ["build-02"] && report.skipped[&first.name].contains("already managed"), "{report:?}");
    assert_eq!(list_strict().unwrap().len(), 2);
}

// After a restore, removal puts back exactly the permissions recorded at the first grant.
#[test]
fn cleanup_after_a_restore_is_exact() {
    let Some(folder) = root_folder() else { return };
    let request = Request { folders: vec![FolderGrant { path: folder.into(), access: READ_WRITE.into() }], ..setup_base() };
    let host = Fake::default();
    host.state().snapshot = Some(Arc::new(move |path| AclSnapshot {
        recursive: path == folder,
        files: vec![AclRecord { path: path.into(), access: "r-x".into(), mask: "rwx".into(), ..AclRecord::default() }],
    }));
    install(&go(), &host, &request, TOKEN, me(), &quiet).unwrap();
    let want = load_priors(&request.user).unwrap();
    note_added_right(&request.user, "SeServiceLogonRight").unwrap();
    let file = seal_state_backup(&backup_state().unwrap(), PASSPHRASE).unwrap();
    lose_state();
    assert_eq!(restore_state(&open_state_backup(&file, PASSPHRASE).unwrap()).unwrap().restored.len(), 1);
    assert_eq!(load_added_rights(&request.user).unwrap().len(), 1);
    delete(&host, &request.name, &RemoveOptions { delete_workspace: true, ..RemoveOptions::default() }).unwrap();
    let state = host.state();
    assert!(state.grants.is_empty() && state.restored == want && state.released.len() == 1);
    assert!(!exists(&priors_path(&request.user)));
}

// The largest backup a computer can make travels to the helper and back.
#[tokio::test]
async fn the_largest_backup_fits_the_helper() {
    let record = AclRecord { path: format!("/srv/{}", "a".repeat(200)), access: "r\"x".into(), ..AclRecord::default() };
    let files = vec![record; (MAX_BACKUP - 4096) / 240];
    let priors = BTreeMap::from([("u".to_owned(), BTreeMap::from([("/srv".to_owned(), AclSnapshot { files, recursive: false })]))]);
    let big = StateBackup { format: V2.into(), priors, ..StateBackup::default() };
    let plain = serde_json::to_string(&big).unwrap();
    assert!(plain.len() < MAX_BACKUP && plain.len() > MAX_BACKUP / 10 * 9, "{} of {MAX_BACKUP}", plain.len());
    let request = HelperRequest { version: PROTOCOL, backup: Some(big), ..HelperRequest::new("restore", "") };
    let line = serde_json::to_string(&request).unwrap() + "\n";
    read_request(&mut line.as_bytes()).await.unwrap();

    let (client, mut server) = tokio::io::duplex(1 << 16);
    let reply = Message { step: None, result: Some(HelperResult { text: plain.clone(), ..HelperResult::default() }) };
    let reply = serde_json::to_string(&reply).unwrap() + "\n";
    let send = async { server.write_all(reply.as_bytes()).await.unwrap() };
    let (cancel, ask) = (go(), HelperRequest::default());
    let ((), result) = tokio::join!(send, exchange(&cancel, client, ask, &quiet));
    assert_eq!(result.unwrap().text.len(), plain.len());
}

#[test]
fn a_work_folder_that_was_swapped_is_left_alone() {
    let request = setup_base();
    let host = Fake::default();
    let record = install(&go(), &host, &request, TOKEN, me(), &quiet).unwrap();
    assert!(record.workspace_created);
    let account = Account { uid: me() + 1000, ..host.lookup_user(&request.user).unwrap().unwrap() };
    // Somebody else's folder now stands where setup made one.
    refused(native::secure_dir(&record.workspace, &account, true, false), "belongs to someone else");
    refused(native::remove_folder_of(&record.workspace, Some(&account)), "not deleted");
    put(&format!("{}/kept", record.workspace), "x");
    refused(native::secure_dir(&record.workspace, &account, true, true), "belongs to someone else");
    let link = format!("{}/link", scratch("links"));
    std::os::unix::fs::symlink(&record.workspace, &link).unwrap();
    let own = Account { uid: me(), ..account };
    refused(native::remove_folder_of(&link, Some(&own)), "not a link");
    native::remove_folder_of(&record.workspace, Some(&own)).unwrap();
    assert!(!Path::new(&record.workspace).exists());
}
