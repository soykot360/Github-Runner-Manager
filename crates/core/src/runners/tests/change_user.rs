//! Moving a runner to another user.
use super::*;
use crate::runners::change_user::{change_user, plan_on};
use crate::runners::record::{journal_dir, load_record};
use crate::runners::rename::plan_scale;
use crate::runners::request::{OUTBOUND_WEB, default_workspace, install_dir};
use crate::runners::setup::repair;

fn move_to(host: &Fake, name: &str, user: &str, create: bool) -> Result<Record> {
    let to = Request { name: name.into(), user: user.into(), create_user: create, ..Request::default() };
    change_user(&go(), host, name, &to, 0, false, &quiet)
}

/// What config.sh leaves behind, which the pretended one does not.
pub(super) fn register(request: &Request, name: &str) {
    let install = install_dir(&request.name);
    put(&format!("{install}/.runner"), &format!(r#"{{"agentId":7,"agentName":"{name}","gitHubUrl":"{}"}}"#, request.target.url()));
    put(&format!("{install}/.credentials"), "secret");
    put(&format!("{install}/.credentials_rsaparams"), "key");
}

fn kept(name: &str) -> String {
    format!("{}/moving/{name}.registration", journal_dir())
}

fn second(host: &Fake, first: &Request, name: &str) -> Request {
    let request = Request { name: name.into(), user: default_user(name), ..first.clone() };
    add(host, &request).unwrap();
    register(&request, name);
    request
}

#[test]
fn a_runner_moves_to_another_user_and_back() {
    let (host, first) = installed("build");
    register(&first, "build");
    let other = second(&host, &first, "web");
    put(&format!("{}/checkout", default_workspace("web")), "x");
    let plan = format!("{:?}", plan_on(&host, "web", &first.user, false).unwrap());
    assert!(plan.contains("already runs build") && plan.contains(&format!("{} and its home folder are deleted", other.user)), "{plan}");

    let tokens = host.state().registered.len();
    let moved = move_to(&host, "web", &first.user, false).unwrap();
    assert!(moved.registered && moved.complete() && moved.installed && !moved.user_created && moved.workspace_created, "{moved:?}");
    assert_eq!((&moved.request.user, moved.request.create_user), (&first.user, false));
    assert_eq!(host.state().users.keys().collect::<Vec<_>>(), [&first.user], "the old user, which nothing else used, stayed");
    assert_eq!(host.state().registered.len(), tokens, "it registered again");
    assert!(read(&format!("{}/.runner", install_dir("web"))).contains("\"agentId\": 7") && read(&format!("{}/.credentials", install_dir("web"))) == "secret");
    assert!(!exists(&kept("web")) && !exists(&format!("{}/checkout", default_workspace("web"))) && host.state().service.running);

    // Back to a user of its own; the shared one stays for the other runner.
    let back = move_to(&host, "web", "ghr-fresh", true).unwrap();
    assert!(back.user_created && host.state().users.len() == 2, "{back:?}");
    // The first runner leaves the shared user to the second.
    move_to(&host, "web", &first.user, false).unwrap();
    move_to(&host, "build", "ghr-fresh", true).unwrap();
    assert!(load_record("web").unwrap().user_created && host.state().users.contains_key(&first.user));
}

#[test]
fn a_move_that_cannot_work_changes_nothing() {
    let (host, first) = installed("build");
    register(&first, "build");
    let other = second(&host, &first, "web");
    let before = load_record("web").unwrap();
    refused(move_to(&host, "web", &other.user, false), "already runs as");
    refused(move_to(&host, "web", "nobody-here", false), "does not exist");
    refused(move_to(&host, "web", &first.user, true), "already exists");
    refused(move_to(&host, "web", "Not A User", true), "operating-system user");
    host.state().users.insert("boss".into(), Account { admin: true, ..own_account("boss") });
    refused(move_to(&host, "web", "boss", false), "administrator");
    let limited = second(&host, &Request { outbound: OUTBOUND_WEB.into(), ..first.clone() }, "limited");
    refused(move_to(&host, "web", &limited.user, false), "different profile, outbound or Docker policy");
    host.state().busy = true;
    refused(move_to(&host, "web", &first.user, false), "running a job");
    host.state().busy = false;
    // A job may have put another registration there.
    register(&other, "someone-else");
    refused(move_to(&host, "web", &first.user, false), "name another runner");
    assert_eq!(load_record("web").unwrap(), before);
    assert!(host.state().service.running && !exists(&kept("web")));
}

#[test]
fn a_move_that_stopped_partway_is_finished_by_repair() {
    let (host, first) = installed("build");
    register(&first, "build");
    let other = second(&host, &first, "web");
    // The old user cannot be deleted: nothing of the registration is lost.
    host.state().delete_error = Some("user is busy");
    let record = unfinished(move_to(&host, "web", &first.user, false), "user is busy");
    assert!(record.registered && !record.installed && record.request.user == other.user && exists(&kept("web")));
    host.state().delete_error = None;
    let again = repair(&go(), &host, "web", 0, false, &quiet).unwrap();
    assert!(again.complete() && again.registered && !exists(&kept("web")), "{again:?}");
    assert_eq!(read(&format!("{}/.credentials", install_dir("web"))), "secret");
    move_to(&host, "web", &first.user, false).unwrap();
}

#[test]
fn copies_run_as_the_user_of_their_runner() {
    let (host, first) = installed("build");
    let plan = plan_scale("build", 3).unwrap();
    assert!(plan.add.iter().all(|r| r.user == first.user && !r.create_user), "{plan:?}");
    for copy in &plan.add {
        add(&host, copy).unwrap();
    }
    assert_eq!(host.state().users.len(), 1);
    let options = crate::runners::remove_copy(&load_record("build-3").unwrap(), false);
    delete(&host, "build-3", &RemoveOptions { token: TOKEN.into(), ..options }).unwrap();
    assert!(host.state().users.contains_key(&first.user));
}
