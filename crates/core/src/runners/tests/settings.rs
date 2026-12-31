//! Changing the settings of a runner that is set up.
use super::change_user::register;
use super::*;
use crate::runners::adopt::REGISTRATION_FILES;
use crate::runners::record::load_record;
use crate::runners::request::{OUTBOUND_WEB, STANDARD, default_workspace, install_dir};
use crate::runners::Target;
use crate::runners::settings::{edit_user, plan_edit_user_on, plan_reconfigure_on, reconfigure, registers_again};

fn change(host: &Fake, want: &Request) -> Result<Record> {
    reconfigure(&go(), host, want, TOKEN, 0, false, &quiet)
}

thread_local! {
    /// A folder outside the manager's own.
    static OUTSIDE: tempfile::TempDir = tempfile::tempdir().unwrap();
}

fn elsewhere() -> String {
    OUTSIDE.with(|folder| format!("{}/elsewhere", crate::runners::paths::resolve(folder.path().to_str().unwrap()).unwrap()))
}

fn put_files(request: &Request) {
    register(request, &request.name);
}

/// The profile and Docker access of a runner.
const POLICIES: [(&str, bool, bool); 5] = [("", false, false), ("", true, false), (STANDARD, false, false), (STANDARD, true, false), (STANDARD, true, true)];

// Every combination changes into every other, in one test for each policy it starts from: they run side by side.
#[test]
fn restricted_without_docker_changes_into_everything() {
    changes_into_everything(0);
}

#[test]
fn restricted_with_rootless_docker_changes_into_everything() {
    changes_into_everything(1);
}

#[test]
fn standard_without_docker_changes_into_everything() {
    changes_into_everything(2);
}

#[test]
fn standard_with_rootless_docker_changes_into_everything() {
    changes_into_everything(3);
}

#[test]
fn standard_with_rootful_docker_changes_into_everything() {
    changes_into_everything(4);
}

fn changes_into_everything(group: usize) {
    let (host, first) = installed("build");
    put_files(&first);
    let target = |name: &str| Target { host: "github.com".into(), scope: "repo".into(), name: name.into() };
    // The temporary folder of macOS is a system location, which no runner may use.
    let folders = if cfg!(target_os = "macos") { vec![String::new()] } else { vec![String::new(), elsewhere()] };
    let mut all = vec![];
    for (profile, docker, docker_rootful) in POLICIES {
        for (ephemeral, jit) in [(false, false), (true, false), (false, true)] {
            for workspace in folders.clone() {
                all.push(Request { profile: profile.into(), docker, docker_rootful, ephemeral, jit, start_at_boot: !jit, workspace, ..first.clone() });
            }
        }
    }
    let each = all.len() / POLICIES.len();
    assert_eq!(each, 3 * folders.len());
    let mut now = first;
    let mut step = 0;
    for from in &all[group * each..][..each] {
        for to in &all {
            for want in [from, to] {
                step += 1;
                // The user, repository, updates and boot change along the way.
                let user = ["ghr-one", "ghr-two"][step / 3 % 2];
                let mut want = Request {
                    user: user.into(),
                    create_user: true,
                    target: target(["o/a", "o/b"][step / 5 % 2]),
                    disable_update: step % 7 < 3,
                    ..want.clone()
                };
                want.start_at_boot &= step % 4 != 0;
                let what = format!("{now:?} -> {want:?}");
                let before = load_record("build").unwrap();
                plan_reconfigure_on(&host, &want).unwrap_or_else(|e| panic!("{what}: {e:#}"));
                assert_eq!(load_record("build").unwrap(), before, "a plan changed something: {what}");
                let tokens = host.state().registered.len();
                let again = registers_again(&before, &want);
                let record = change(&host, &want).unwrap_or_else(|e| panic!("{what}: {e:#}"));
                assert_eq!(record.request, want, "{what}");
                assert!(record.complete() && record.installed && record.registered != want.jit, "{what}: {record:?}");
                assert_eq!(host.state().registered.len() - tokens, usize::from(again), "{what}");
                let folder = want.workspace_for();
                assert!(record.workspace.ends_with("/elsewhere") == !want.workspace.is_empty() && exists(&folder), "{what}");
                assert!(!exists(&if want.workspace.is_empty() { elsewhere() } else { default_workspace("build") }), "the old work folder stayed: {what}");
                {
                    let state = host.state();
                    assert_eq!(state.users.keys().collect::<Vec<_>>(), [&want.user], "{what}");
                    assert_eq!(state.logins.contains(&want.user), want.profile.is_empty(), "{what}");
                    assert_eq!((state.rootless.contains(&want.user), record.docker_added), (want.docker && !want.docker_rootful, want.docker_rootful), "{what}");
                    assert_eq!((state.service.running, state.service.start_at_boot), (!want.jit, want.start_at_boot), "{what}");
                }
                if want.jit {
                    assert!(REGISTRATION_FILES.iter().all(|f| !exists(&format!("{}/{f}", install_dir("build")))), "{what}");
                } else {
                    put_files(&want); // what config.sh writes
                }
                now = want;
            }
        }
    }
}

#[test]
#[cfg(not(target_os = "macos"))]
fn a_new_work_folder_keeps_the_registration() {
    let (host, first) = installed("build");
    put_files(&first);
    put(&format!("{}/checkout", default_workspace("build")), "x");
    let want = Request { workspace: elsewhere(), ..first.clone() };
    let plan = format!("{:?}", plan_reconfigure_on(&host, &want).unwrap());
    assert!(plan.contains("is deleted") && !plan.contains("Registers"), "{plan}");
    let tokens = host.state().registered.len();
    let record = reconfigure(&go(), &host, &want, "", 0, false, &quiet).unwrap();
    assert!(record.registered && record.workspace_created && host.state().registered.len() == tokens && host.state().service.running);
    let file = |name: &str| read(&format!("{}/{name}", install_dir("build")));
    assert!(file(".runner").contains(&elsewhere()) && file(".runner").contains("\"agentId\": 7") && file(".credentials") == "secret");
    // One of root, and the runner goes on working where it is.
    let taken = super::setup::root_folder().and_then(|parent| std::fs::read_dir(parent).ok()?.flatten().find(|entry| entry.metadata().is_ok_and(|i| i.is_dir() && std::os::unix::fs::MetadataExt::uid(&i) == 0)));
    let taken = taken.map(|entry| (entry.path().to_str().unwrap().to_owned(), "belongs to someone else"));
    let bad = [(format!("{}/inside", elsewhere()), "inside it"), ("/no/such/place/work".into(), "workspace parent folder")];
    for (folder, why) in bad.into_iter().chain(taken) {
        refused(change(&host, &Request { workspace: folder, ..want.clone() }), why);
    }
    assert_eq!(load_record("build").unwrap(), record);
    // One that existed before setup may hold other files.
    let mut found = record;
    found.workspace_created = false;
    found.save().unwrap();
    let record = change(&host, &first).unwrap();
    assert!(exists(&elsewhere()) && record.workspace_created);
}

#[test]
fn a_refused_registration_keeps_the_runner() {
    let (host, first) = installed("build");
    put_files(&first);
    let want = Request { ephemeral: true, labels: vec!["gpu".into()], profile: STANDARD.into(), ..first.clone() };
    refused(reconfigure(&go(), &host, &want, "", 0, false, &quiet), "registration token");
    assert_eq!(load_record("build").unwrap().request, first);
    host.state().fail_token = true;
    let error = refused(change(&host, &want), "as it was before");
    assert!(!format!("{error:#}").contains(TOKEN));
    // What needs no registration is done; the rest is as it was, and the runner works.
    let record = load_record("build").unwrap();
    assert_eq!(record.request, Request { profile: STANDARD.into(), ..first });
    assert!(record.registered && record.complete() && record.installed && host.state().service.running);
    host.state().fail_token = false;
    assert_eq!(change(&host, &want).unwrap().request, want);
    let sent = host.state().registered.last().unwrap().clone();
    assert!(["--ephemeral", "--labels gpu", "--replace"].iter().all(|flag| sent.contains(flag)), "{sent}");
    // Another place may have somebody else's runner of this name.
    let there = Request { target: Target { name: "o/other".into(), scope: "repo".into(), ..want.target.clone() }, ..want.clone() };
    change(&host, &there).unwrap();
    assert!(!host.state().registered.last().unwrap().contains("--replace"));
    let want = there;
    host.state().busy = true;
    refused(change(&host, &Request { ephemeral: false, ..want.clone() }), "running a job");
    refused(change(&host, &Request { name: "other".into(), ..want.clone() }), "other");
    assert_eq!(load_record("build").unwrap().request, want);
}

#[test]
fn runners_of_one_user_change_together() {
    let (host, first) = installed("build");
    let second = Request { name: "build-2".into(), create_user: false, ..first.clone() };
    add(&host, &second).unwrap();
    let alone = Request { name: "alone".into(), user: "ghr-alone".into(), ..first.clone() };
    add(&host, &alone).unwrap();
    // Alone it would leave the other one with another policy.
    refused(change(&host, &Request { profile: STANDARD.into(), ..first.clone() }), "different profile, outbound or Docker policy");
    for (profile, docker, docker_rootful, outbound) in [(STANDARD, true, true, ""), (STANDARD, true, false, OUTBOUND_WEB), (STANDARD, false, false, ""), ("", true, false, "")] {
        let to = Request { user: first.user.clone(), profile: profile.into(), docker, docker_rootful, outbound: outbound.into(), ..Request::default() };
        let plan = format!("{:?}", plan_edit_user_on(&host, &to).unwrap());
        assert!(plan.contains("build, build-2 get these settings") && plan.contains("Running job of build-2"), "{plan}");
        edit_user(&go(), &host, &to, 0, false, &quiet).unwrap();
        for name in ["build", "build-2"] {
            let record = load_record(name).unwrap();
            let now = &record.request;
            assert_eq!((now.profile.as_str(), now.docker, now.docker_rootful, now.outbound.as_str()), (profile, docker, docker_rootful, outbound));
            assert!(record.complete() && record.installed, "{record:?}");
        }
        let state = host.state();
        assert_eq!((state.logins.contains(&first.user), state.rootless.contains(&first.user)), (profile.is_empty(), docker && !docker_rootful));
        assert_eq!(state.docker_users.contains(&first.user), docker_rootful, "the docker group equals administrator rights");
    }
    assert_eq!(load_record("alone").unwrap().request, alone, "another user's runner changed");
    let to = |user: &str| Request { user: user.into(), docker: true, docker_rootful: true, ..Request::default() };
    refused(edit_user(&go(), &host, &to(&first.user), 0, false, &quiet), "standard profile");
    refused(edit_user(&go(), &host, &to("nobody-here"), 0, false, &quiet), "no runner here");
    host.state().busy = true;
    refused(edit_user(&go(), &host, &Request { docker_rootful: false, ..to(&first.user) }, 0, false, &quiet), "running a job");
}

#[test]
fn turning_off_rootless_docker_spares_the_others() {
    let (host, docker) = installed("build");
    let first = Request { docker: false, ..docker.clone() };
    add(&host, &Request { name: "plain".into(), create_user: false, ..first.clone() }).unwrap();
    host.state().runs = "plain";
    host.state().busy = true;
    refused(reconfigure(&go(), &host, &first, "", 0, true, &quiet), "plain also runs as");
    refused(plan_reconfigure_on(&host, &first), "plain also runs as");
    assert!(host.state().service.running, "refused before anything stops");
    host.state().busy = false;
    change(&host, &first).unwrap();
    let state = host.state();
    assert!(state.rootless.is_empty() && state.service.running);
}
