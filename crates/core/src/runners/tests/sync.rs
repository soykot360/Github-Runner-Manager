//! Copies that follow the settings of their runner.
use super::change_user::register;
use super::*;
use crate::runners::ipc::{HelperRequest, HelperResult, dispatch};
use crate::runners::record::load_record;
use crate::runners::rename::plan_scale;
use crate::runners::request::{OUTBOUND_WEB, STANDARD, install_dir};
use crate::runners::sync::{Synced, first_failure, plan_sync_on, sync, sync_requests, synced};

/// build with the copies build-2 and build-3.
fn scaled() -> (Fake, Request) {
    let (host, first) = installed("build");
    for copy in plan_scale("build", 3).unwrap().add {
        add(&host, &copy).unwrap();
        register(&copy, &copy.name);
    }
    register(&first, "build");
    (host, first)
}

fn names(all: &[Synced]) -> Vec<&str> {
    all.iter().map(|one| one.want.name.as_str()).collect()
}

/// Changes a runner and its copies as the helper does, and says what ran.
fn change(host: &Fake, want: &Request) -> (Vec<String>, HelperResult) {
    let all = synced(want).unwrap();
    let requests = sync_requests(&all, &vec![TOKEN.to_owned(); all.len()], false).unwrap();
    let ran = requests.iter().map(|one| format!("{} {}", one.op, one.name).trim().to_owned()).collect();
    (ran, dispatch(&go(), host, HelperRequest { batch: requests, stop: true, ..HelperRequest::new("batch", "") }, 0, &quiet))
}

fn settings(name: &str) -> Request {
    load_record(name).unwrap().request
}

#[test]
fn copies_get_the_settings_of_their_runner() {
    let (host, first) = scaled();
    let other = add(&host, &Request { name: "build-9".into(), labels: vec!["other".into()], create_user: false, ..first.clone() }).unwrap();
    // Labels say which runners are copies, so they must be found before and after they change.
    let want = Request { labels: vec!["gpu".into(), "big".into()], start_at_boot: false, cpu_percent: 200, workspace: String::new(), ..first.clone() };
    assert_eq!(names(&synced(&want).unwrap()), ["build-2", "build-3", "build"]);
    let plan = format!("{:?}", plan_sync_on(&host, &want).unwrap());
    assert!(plan.contains("Copy build-2") && plan.contains("Running job of build-3") && plan.contains("changes too: labels, start at boot"), "{plan}");
    let (ran, result) = change(&host, &want);
    assert_eq!((ran.join(", ").as_str(), result.error.as_str()), ("reconfigure build-2, reconfigure build-3, reconfigure build", ""));
    for name in ["build-2", "build-3"] {
        assert_eq!(settings(name), Request { name: name.into(), create_user: false, ..want.clone() });
    }
    assert_eq!(settings("build"), want);
    assert_eq!(settings("build-9"), other.request, "a runner with other jobs changed");
    // A copy changes alone, and the next change of the runner brings it back.
    let own = Request { cpu_percent: 50, ..settings("build-2") };
    assert_eq!(names(&synced(&own).unwrap()), ["build-2"]);
    assert_eq!(change(&host, &own).1.error, "");
    assert_eq!(names(&synced(&want).unwrap()), ["build-2", "build"]);
}

#[test]
fn a_change_that_stopped_partway_goes_on() {
    let (host, first) = scaled();
    // GitHub refuses the token: the runner itself has to stay, or its copies would no longer be found.
    let want = Request { target: parse_target("https://github.com/octo/other").unwrap(), ..first.clone() };
    host.state().fail_token = true;
    let (_, result) = change(&host, &want);
    assert!(!result.results[0].error.is_empty() && result.results[2].error.contains("not started"), "{result:?}");
    let told = refused(first_failure(&["build-2", "build-3", "build"].map(Into::into), result), "build-2 was not changed completely, so build-3, build stayed as before");
    assert!(told.is::<Incomplete>(), "{told:#}");
    assert_eq!(settings("build"), first);
    host.state().fail_token = false;
    // One of them gets there, by itself.
    let one = synced(&want).unwrap().swap_remove(0);
    let alone = sync_requests(&[one], &[TOKEN.into()], false).unwrap().remove(0);
    assert_eq!(dispatch(&go(), &host, alone, 0, &quiet).error, "");
    assert_eq!(names(&synced(&want).unwrap()), ["build-3", "build"], "the finished copy is found by its new settings");
    assert_eq!(change(&host, &want).1.error, "");
    assert!(["build", "build-2", "build-3"].iter().all(|name| settings(name).target == want.target));
}

#[test]
fn what_runners_of_one_user_share_changes_for_all() {
    let (host, first) = scaled();
    let want = Request { profile: STANDARD.into(), docker_rootful: true, outbound: OUTBOUND_WEB.into(), ..first.clone() };
    let plan = format!("{:?}", plan_sync_on(&host, &want).unwrap());
    assert!(plan.contains("Restricted becomes Standard") && plan.contains("equals administrator rights") && plan.contains("Copy build-3"), "{plan}");
    let (ran, result) = change(&host, &want);
    assert_eq!((ran.join(", ").as_str(), result.error.as_str()), ("edit-user", ""));
    assert_eq!((settings("build"), settings("build-3").profile.as_str()), (want.clone(), STANDARD));
    // With something else that changes, each runner follows.
    let more = Request { outbound: String::new(), memory_mb: 4096, ..want.clone() };
    plan_sync_on(&host, &more).unwrap();
    let (ran, result) = change(&host, &more);
    assert_eq!((ran.join(", ").as_str(), result.error.as_str()), ("edit-user, reconfigure build-2, reconfigure build-3, reconfigure build", ""));
    assert!(["build-2", "build-3"].iter().all(|name| settings(name).memory_mb == 4096 && settings(name).outbound.is_empty()));
    // A runner that is no copy uses the user too: it must not change without being asked.
    add(&host, &Request { name: "web".into(), create_user: false, labels: vec!["web".into()], ..more.clone() }).unwrap();
    refused(plan_sync_on(&host, &first), "different profile, outbound or Docker policy");
}

#[test]
fn copies_move_to_the_new_user_together() {
    let (host, first) = scaled();
    let own = change_user_alone(&host, "build-3", "ghr-own");
    let want = Request { user: "ghr-fresh".into(), create_user: true, ..first.clone() };
    let plan = format!("{:?}", plan_sync_on(&host, &want).unwrap());
    assert!(plan.contains("build moves from ghr-build to ghr-fresh") && plan.contains("Copy build-2"), "{plan}");
    let (_, result) = change(&host, &want);
    assert_eq!(result.error, "");
    assert!(["build", "build-2"].iter().all(|name| settings(name).user == "ghr-fresh"));
    assert_eq!(settings("build-3").user, own, "a copy with a user of its own keeps it");
    assert_eq!(host.state().users.keys().collect::<Vec<_>>(), ["ghr-fresh", "ghr-own"], "the user nothing runs as stayed");
    assert!(exists(&format!("{}/.runner", install_dir("build-2"))));
    // The last one takes the user with it, whichever made it.
    delete(&host, "build-2", &RemoveOptions { token: TOKEN.into(), ..crate::runners::remove_copy(&load_record("build-2").unwrap(), false) }).unwrap();
    assert!(load_record("build").unwrap().user_created);
}

fn change_user_alone(host: &Fake, name: &str, user: &str) -> String {
    let to = Request { name: name.into(), user: user.into(), create_user: true, ..Request::default() };
    crate::runners::change_user::change_user(&go(), host, name, &to, 0, false, &quiet).unwrap().request.user
}

/// The copies that moved before a failure are not in the next try, so what they left on GitHub is told now.
#[tokio::test]
async fn a_move_that_stops_names_the_registrations_it_may_leave() {
    let (_host, first) = scaled();
    let mut want = first.clone();
    want.target.name = "other/place".into();
    let all = synced(&want).unwrap();
    let error = sync(&go(), None, TOKEN, all, async |_| Err(anyhow::anyhow!("build-3 was not changed"))).await.unwrap_err();
    let text = format!("{error:#}");
    assert!(text.contains("if they stay offline there: build-2, build-3, build") && text.contains("build-3 was not changed"), "{text}");
    want = Request { start_at_boot: !first.start_at_boot, ..first };
    let error = sync(&go(), None, "", synced(&want).unwrap(), async |_| Err(anyhow::anyhow!("no"))).await.unwrap_err();
    assert_eq!(format!("{error:#}"), "no");
}
