//! New names, and copies for more jobs at the same time.
use super::*;
use crate::runners::lifecycle::{SWAPPED, clone_request, settle_version};
use crate::runners::record::{is_missing, load_record};
use crate::runners::rename::{plan_scale, rename, rename_moves, renamed_request, settle_rename};
use crate::runners::request::{default_workspace, install_dir};
use crate::runners::toolchains::{AttachedTool, ToolPin, ToolState, load_tool_state, save_state};
use std::os::unix::fs::symlink;

fn wanted(name: &str, to: &str) -> Request {
    renamed_request(&load_record(name).unwrap(), to).unwrap()
}

fn give_name(host: &Fake, name: &str, want: &Request) -> Result<Record> {
    rename(&go(), host, name, want, TOKEN, TOKEN, 0, false, &quiet)
}

#[test]
fn a_rename_moves_everything() {
    let (host, request) = installed("build");
    put(&format!("{}/cache", default_workspace("build")), "x");
    let tool = |runner: &str| AttachedTool { runner: runner.into(), ..AttachedTool::default() };
    let pins = vec![ToolPin { runner: "build".into(), ..ToolPin::default() }];
    save_state(&mut ToolState { attached: vec![tool("build"), tool("other")], pins, ..ToolState::default() }).unwrap();
    let want = wanted("build", "web");
    let give = |want: &Request, removal: &str, owner| rename(&go(), &host, "build", want, TOKEN, removal, owner, false, &quiet);
    host.state().busy = true;
    refused(give(&want, TOKEN, 0), "running a job");
    host.state().busy = false;
    refused(give(&want, "", 0), "removal token");
    refused(give(&Request { user: "someone".into(), ..want.clone() }, TOKEN, 0), "only the name");
    refused(give(&want, TOKEN, 12345), "another user");
    // GitHub refuses: the runner goes on under its old name.
    host.state().fail_token = true;
    let error = refused(give(&want, TOKEN, 0), "GitHub did not remove the old name");
    assert!(!format!("{error:#}").contains(TOKEN) && host.state().service.running);
    let record = load_record("build").unwrap();
    assert!(record.has_registration() && record.complete());

    host.state().fail_token = false;
    let next = give(&want, TOKEN, 0).unwrap();
    assert!(next.registered && next.complete() && next.user_created && next.workspace_created, "{next:?}");
    assert_eq!((&next.request.user, next.workspace), (&request.user, default_workspace("web")));
    assert!(host.state().created == 1 && !exists(&install_dir("build")) && !exists(&default_workspace("build")));
    assert!(exists(&format!("{}/cache", default_workspace("web"))) && is_missing(&load_record("build").unwrap_err()));
    let tools = load_tool_state().unwrap();
    assert_eq!([&tools.attached[0].runner, &tools.attached[1].runner, &tools.pins[0].runner], ["web", "other", "web"]);
    assert!(host.state().registered.last().unwrap().contains("--name web"));
    // A clone of the renamed runner still gets a user of its own.
    let clone = clone_request("web", "web-2").unwrap();
    assert!(clone.user == default_user("web-2") && clone.create_user, "{clone:?}");
    delete(&host, "web", &RemoveOptions { unregister: true, token: TOKEN.into(), ..everything() }).unwrap();
    assert!(host.state().users.is_empty());
}

#[test]
fn the_new_name_is_checked() {
    let (host, _) = installed("build");
    let record = load_record("build").unwrap();
    for to in ["build", "BUILD", "", "../x", "a b", &"x".repeat(80)] {
        assert!(renamed_request(&record, to).is_err(), "{to:?}");
    }
    std::fs::create_dir_all(default_workspace("web")).unwrap();
    refused(give_name(&host, "build", &wanted("build", "web")), "already exists");
    assert!(host.state().service.running);
}

// A failure after the files moved leaves a normal unfinished setup under the new name, and a
// stopped runner stays stopped.
#[test]
fn a_retry_finishes_a_rename() {
    let (host, _) = installed("build");
    host.state().service.running = false;
    let want = wanted("build", "web");
    host.state().fail_token = true;
    let next = unfinished(rename(&go(), &host, "build", &want, TOKEN, "", 0, true, &quiet), "is now named web");
    assert!(!next.registered);
    host.state().fail_token = false;
    assert!(add(&host, &want).unwrap().complete());
    host.state().service.running = false;
    give_name(&host, "web", &wanted("web", "web-1")).unwrap();
    assert!(!host.state().service.running, "a stopped runner was started");
}

#[test]
fn copies_for_more_jobs() {
    let (host, request) = installed("build");
    let copy = |name: &str, label: &str| {
        let labels = if label.is_empty() { request.labels.clone() } else { vec![label.into()] };
        add(&host, &Request { name: name.into(), user: default_user(name), labels, ..request.clone() }).unwrap();
    };
    let check = |name: &str, jobs: usize, want: &str| {
        let plan = plan_scale(name, jobs).unwrap();
        let added: Vec<_> = plan.add.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(format!("{}|{}|{}", added.join(","), plan.remove.join(","), plan.rename), want, "{name} for {jobs}");
        plan.review(name).unwrap();
    };
    check("build", 1, "||");
    check("build", 3, "build-2,build-3||build-1");
    refused(plan_scale("build", 0), "from 1 to 16");
    refused(plan_scale("build", 17), "from 1 to 16");
    copy("build-2", "other"); // takes other jobs: not a copy, but its name is taken
    check("build", 2, "build-3||build-1");
    copy("build-3", "");
    copy("build-4", "");
    check("build", 1, "|build-4,build-3|");
    check("build", 2, "|build-4|build-1");
    refused(plan_scale("build-3", 2), "is a copy of build;");
    give_name(&host, "build", &wanted("build", "build-1")).unwrap();
    check("build-1", 3, "||");
    check("build-1", 4, "build-5||");
    check("build-1", 1, "|build-4,build-3|");
    refused(plan_scale("build-3", 2), "is a copy of build-1;");
}

// GitHub's own update leaves bin and externals as absolute links into the folder that a rename moves.
#[test]
fn a_self_updated_runner_is_renamed() {
    let (host, _) = installed("build");
    for folder in SWAPPED.map(|f| format!("{}/{f}", install_dir("build"))) {
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(format!("{folder}.2.999.0")).unwrap();
        symlink(format!("{folder}.2.999.0"), folder).unwrap();
    }
    let next = give_name(&host, "build", &Request { replace: true, ..wanted("build", "web") }).unwrap();
    assert!(next.version == "2.999.0" && !next.request.replace, "{next:?}");
    let install = install_dir("web");
    for folder in SWAPPED {
        assert!(std::fs::symlink_metadata(format!("{install}/{folder}")).unwrap().is_dir());
    }
    std::fs::remove_dir_all(format!("{install}/bin")).unwrap();
    symlink("/etc/bin.1", format!("{install}/bin")).unwrap();
    refused(settle_version(&install), "outside what a runner update creates");
}

// Power fails after the folders moved: the next operation puts them back, with the work in them.
#[test]
fn a_rename_cut_off_is_put_back() {
    installed("build");
    let work = format!("{}/cache", default_workspace("build"));
    put(&work, "x");
    let mut record = load_record("build").unwrap();
    record.renaming_to = "web".into();
    for (from, to) in rename_moves(&record, "web").0 {
        std::fs::rename(from, to).unwrap();
    }
    record.save().unwrap();
    settle_rename("build").unwrap();
    assert!(exists(&work) && exists(&install_dir("build")) && !exists(&install_dir("web")));
    // Cut off later, once the new record was saved: only the old record goes.
    let mut record = load_record("build").unwrap();
    let mut next = record.clone();
    next.request.name = "web".into();
    record.renaming_to = "web".into();
    next.save().unwrap();
    record.save().unwrap();
    refused(settle_rename("build"), "is now named web, but");
    assert!(is_missing(&load_record("build").unwrap_err()));
}

#[test]
fn the_name_label_follows_the_name() {
    let (_host, _) = installed("build");
    let mut record = load_record("build").unwrap();
    let labels = |record: &Record, to: &str| renamed_request(record, to).unwrap().labels;
    record.request.labels = vec!["gpu".into(), "Build".into()];
    assert_eq!(labels(&record, "web"), ["gpu", "web"]);
    assert_eq!(labels(&record, "build-1"), ["gpu", "Build"], "its copies carry the label too");
    assert_eq!(labels(&record, "linux"), ["gpu", "Build"], "a built-in label");
    record.request.labels.push("web".into());
    assert_eq!(labels(&record, "web"), ["gpu", "Build", "web"]);
}
