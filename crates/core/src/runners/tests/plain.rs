//! Checks without a computer: targets, settings, fleet files, memory.
use super::*;
use crate::runners::care::{env_problems, limit_problems};
use crate::runners::fleet::{FleetChange, apply_fleet, export_fleet, parse_fleet, plan_fleet};
use crate::runners::preflight::health_with;
use crate::runners::request::{FolderGrant, OUTBOUND_WEB, READ_ONLY, RESTRICTED, STANDARD, base};
use crate::runners::target::Target;
use std::sync::atomic::{AtomicBool, Ordering};

fn target(host: &str, scope: &str, name: &str) -> Target {
    Target { host: host.into(), scope: scope.into(), name: name.into() }
}

#[test]
fn targets_come_from_github_urls() {
    for (url, want) in [
        ("https://github.com/octo/app", target("github.com", "repo", "octo/app")),
        ("https://github.com/octo/app.git/", target("github.com", "repo", "octo/app")),
        ("https://www.github.com/octo", target("github.com", "org", "octo")),
    ] {
        assert_eq!(parse_target(url).unwrap(), want, "{url}");
        want.valid().unwrap();
    }
    for url in [
        "http://github.com/o/r", "https://user:pw@github.com/o/r", "https://github.com/o/r/tree/main", "https://github.com:8443/o/r", "https://github.com/",
        "https://github.com/../r", "https://github.com/o/r?x=1", "ftp://github.com/o",
    ] {
        assert!(parse_target(url).is_err(), "{url}");
    }
    // Enterprise targets are refused with a pointer to the migration notes, but records of them stay readable.
    for (url, legacy) in [
        ("https://github.com/enterprises/acme", target("github.com", "enterprise", "acme")),
        ("https://ghe.example.com/team/service-1", target("ghe.example.com", "repo", "team/service-1")),
        ("https://octo.ghe.com/team", target("octo.ghe.com", "org", "team")),
    ] {
        refused(parse_target(url), "migration");
        legacy.valid().unwrap();
    }
    assert_eq!(parse_target("https://github.com/octo").unwrap().settings_url(), "https://github.com/organizations/octo/settings/actions/runners/new");
}

#[test]
fn settings_are_checked() {
    valid().validate().unwrap();
    let own = format!("{}/state", base());
    let cases: [(&str, &dyn Fn(&mut Request)); 15] = [
        ("runner name", &|r| r.name = "-bad name".into()),
        ("standard profile", &|r| (r.docker, r.docker_rootful) = (true, true)),
        ("profile must", &|r| r.profile = "open".into()),
        ("outbound must", &|r| r.outbound = "ssh".into()),
        ("added by the", &|r| r.labels = vec!["Self-Hosted".into()]),
        ("listed twice", &|r| r.labels = vec!["a".into(), "A".into()]),
        ("runner groups", &|r| r.group = "Default".into()),
        ("not root", &|r| r.user = "root".into()),
        ("system location", &|r| r.workspace = "/etc/runner".into()),
        ("normalized", &|r| r.folders = vec![FolderGrant { path: "/home/me/../x".into(), access: READ_ONLY.into() }]),
        ("read or write", &|r| r.folders = vec![FolderGrant { path: "/home/me/x".into(), access: "all".into() }]),
        ("manager's own", &|r| r.workspace.clone_from(&own)),
        ("invalid runner", &|r| r.target.scope = "org".into()),
        ("absolute", &|r| r.workspace = "work".into()),
        ("at most 20", &|r| r.folders = vec![FolderGrant::default(); 21]),
    ];
    for (want, change) in cases {
        if cfg!(windows) && ["system location", "manager's own"].contains(&want) {
            continue; // these paths are not absolute there; the Windows tests cover its rules
        }
        let mut request = valid();
        change(&mut request);
        refused(request.validate(), want);
    }
}

#[test]
fn variables_and_limits_are_checked() {
    for (name, value) in [("PATH", "/x"), ("GITHUB_TOKEN", "x"), ("runner_temp", "x"), ("1A", "x"), ("A B", "x"), ("A", "x\nB=y"), ("", "x")] {
        assert_eq!(env_problems(&BTreeMap::from([(name.to_owned(), value.to_owned())])).len(), 1, "{name}={value}");
    }
    assert!(env_problems(&BTreeMap::from([("HTTPS_PROXY".to_owned(), "http://proxy:3128".to_owned())])).is_empty());
    for (cpu, memory) in [(5, 0), (-1, 0), (0, 100), (0, -1)] {
        assert_eq!(limit_problems(cpu, memory).len(), 1, "{cpu} {memory}");
    }
    assert!(limit_problems(150, 2048).is_empty());
}

#[test]
fn the_review_names_every_change() {
    let mut request = Request { docker: true, docker_rootful: true, profile: STANDARD.into(), ..valid() };
    request.folders = vec![FolderGrant { path: "/home/me/data".into(), access: READ_ONLY.into() }];
    let items = request.review("linux", "registration token", &["libicu74".into()]);
    let titles: Vec<_> = items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles.join("|"), "GitHub target|Runner|Service|Operating-system user|Workspace|Extra folders|Docker|Outbound network|Dependencies");
    assert!(!items[6].risk.is_empty() && items[5].detail.contains("Read only: /home/me/data"));

    (request.profile, request.docker_rootful, request.outbound) = (String::new(), false, OUTBOUND_WEB.into());
    (request.cpu_percent, request.memory_mb, request.replace) = (150, 2048, true);
    request.env.insert("CI_MIRROR".into(), "x".into());
    let text = format!("{:?}", request.review("linux", "registration token", &[]));
    for want in [
        "Service sandbox", "Rootless Docker", "SSH and SFTP login denied", "SSH and every other port are blocked", "Every job gets CI_MIRROR",
        "At most 1.5 processors and 2 GiB of memory", "replacing a runner of that name on GitHub",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert_eq!(default_user("Build.Runner_01"), "ghr-build-runner-01");
    for (os, name, want) in [
        ("linux", "x".repeat(60), format!("ghr-{}", "x".repeat(27))),
        ("windows", "sixteen-letters1".into(), "ghr-sixteen-letters1".into()),
        ("windows", "Office.PC-backend-build-12".into(), "ghr-backend-build-12".into()),
        ("windows", "a-build-machine-0001".into(), "ghr-ild-machine-0001".into()),
    ] {
        assert_eq!(default_user_on(os, &name), want);
    }
}

#[test]
fn fleet_files_are_planned() {
    let workspace = if cfg!(windows) { r"C:\\srv\\w" } else { "/srv/w" };
    let file = format!(
        r#"{{"defaults": {{"url": "https://github.com/acme", "labels": ["build"], "docker": true}},
        "runners": [{{"name": "b-01"}}, {{"name": "b-02", "labels": ["build", "gpu"]}}, {{"name": "b-03", "workspace": "{workspace}"}}, {{"name": "b-04"}}], "prune": true}}"#
    );
    let (want, prune) = parse_fleet(file.as_bytes()).unwrap();
    assert!(prune && want.len() == 4);
    let first = &want[0];
    assert_eq!((first.target.scope.as_str(), first.user.as_str(), first.create_user, first.start_at_boot, first.docker), ("org", "ghr-b-01", true, true, true));
    assert_eq!((&first.labels[..], &want[1].labels[..]), (&["build".to_owned()][..], &["build".to_owned(), "gpu".into()][..]), "an override must not leak into other entries");

    let record = |request: Request| Record { request, installed: true, ..Record::default() };
    let have = [
        record(Request { profile: RESTRICTED.into(), ..want[0].clone() }), // same as ""
        record(Request { labels: vec!["build".into()], ..want[1].clone() }),
        record(Request { workspace: String::new(), profile: RESTRICTED.into(), ..want[2].clone() }),
        record(Request { name: "old-01".into(), ..want[3].clone() }),
    ];
    let mut plan: Vec<_> = plan_fleet(&want, prune, &have).into_iter().map(|c| format!("{} {}", c.runner, c.action)).collect();
    plan.sort();
    assert_eq!(plan, ["b-01 unchanged", "b-02 reconfigure", "b-03 reconfigure", "b-04 add", "old-01 remove"]);

    // Carrying a plan out compares every setting, so what means the same is taken from the record.
    let old = Request { profile: RESTRICTED.into(), adopt: "/old/runner".into(), labels: vec![], ..want[0].clone() };
    let again = Request { replace: true, ..want[0].clone() };
    let change = plan_fleet(&[again], false, &[record(old.clone())]).remove(0);
    let sent = change.request.unwrap();
    assert_eq!((change.action.as_str(), &sent.profile, &sent.adopt, sent.replace), ("reconfigure", &old.profile, &old.adopt, false));
    // Its setup may have stopped because GitHub has the name already.
    let again = Request { replace: true, ..want[0].clone() };
    let change = plan_fleet(&[again], false, &[Record { installed: false, ..record(Request { labels: want[0].labels.clone(), ..old }) }]).remove(0);
    assert!(change.action == "add" && change.request.unwrap().replace);
    // What stopped partway is taken up again, not taken for done.
    let one = |record: Record| plan_fleet(&want[..1], false, &[record])[0].action.clone();
    let stopped = |name: &str| vec![Step { name: name.into(), status: "failed".into(), ..Step::default() }];
    assert_eq!(one(Record { installed: false, ..record(want[0].clone()) }), "add");
    assert_eq!(one(Record { steps: stopped("service"), ..record(want[0].clone()) }), "reconfigure");
    assert_eq!(one(Record { steps: stopped("remove: user"), ..record(want[0].clone()) }), "add");

    let entry = r#"{"name": "a", "url": "https://github.com/acme"}"#;
    for (bad, want) in [
        (r#"{"runners": [{"name": "a", "url": "https://github.com/acme", "lables": ["x"]}]}"#.to_owned(), "lables"),
        (format!(r#"{{"runners": [{entry}, {entry}]}}"#), "twice"),
        (r#"{"runners": []}"#.into(), ""),
        (r#"{"runners": [{"name": "a", "url": "https://github.com/acme", "user": "root"}]}"#.into(), "root"),
    ] {
        refused(parse_fleet(bad.as_bytes()), want);
    }
}

#[tokio::test]
async fn a_conflict_stops_the_whole_fleet_first() {
    let called = AtomicBool::new(false);
    let account = async |_: &str| {
        called.store(true, Ordering::Relaxed);
        bail!("no account")
    };
    let change = |runner: &str, action: &str| FleetChange {
        runner: runner.into(),
        action: action.into(),
        detail: String::new(),
        request: Some(Request { name: runner.into(), ..Request::default() }),
    };
    let (_, result) = apply_fleet(&go(), vec![change("a", "add"), change("b", "conflict")], &account, false, &quiet).await;
    refused(result, "nothing was changed");
    assert!(!called.load(Ordering::Relaxed));
    let (done, result) = apply_fleet(&go(), vec![change("a", "add")], &account, false, &quiet).await;
    assert!(result.is_err() && done.len() == 1 && done[0].detail.starts_with("failed:"), "{done:?}");
}

#[test]
fn fleet_yaml_and_export() {
    let (want, _) =
        parse_fleet(b"defaults:\n  url: https://github.com/acme\n  labels: [build]\nrunners:\n  - name: y-01\n  - name: y-02\n    docker: true\n").unwrap();
    assert!(want.len() == 2 && want[1].docker && want[0].labels == ["build"]);
    refused(parse_fleet(b"runners:\n  - name: y-01\n    url: https://github.com/acme\n    lables: [x]\n"), "lables");
    let mut have = want.into_iter().map(|request| Record { request, installed: true, ..Record::default() }).collect::<Vec<_>>();
    have[0].request.adopt = "/old/runner".into();
    let (again, _) = parse_fleet(export_fleet(&have).unwrap().as_bytes()).unwrap();
    for change in plan_fleet(&again, false, &have) {
        assert_eq!(change.action, "unchanged", "{change:?}");
    }
}

#[test]
fn fleet_files_refuse_enterprise_targets() {
    for url in ["https://ghe.example.com/acme/app", "https://octo.ghe.com/acme", "https://github.com/enterprises/acme"] {
        refused(parse_fleet(format!("runners:\n  - name: y-01\n    url: {url}\n").as_bytes()), "migration");
    }
    refused(parse_fleet(br#"{"runners":[{"name":"y-01","target":{"host":"ghe.example.com","scope":"repo","name":"acme/app"}}]}"#), "migration");
}

// A denied or nonsensical memory query is unavailable, never a percentage or a low-memory alert.
#[test]
fn unavailable_memory_raises_no_alert() {
    let low = |health: &crate::runners::Health| health.alerts.iter().any(|a| a.name == "Low memory");
    for (memory, want) in [(Err(anyhow!("access denied")), "access denied"), (Ok((0, 1 << 30)), "available of 0"), (Ok((1 << 30, 2 << 30)), "available of")] {
        let health = health_with(vec![], memory);
        assert!(health.memory.unavailable.contains(want) && health.memory.total_bytes == 0 && health.memory.available_bytes == 0 && !low(&health), "{:?}", health.memory);
    }
    for (available, is_low) in [(4 << 30, false), (1 << 20, true)] {
        let health = health_with(vec![], Ok((8 << 30, available)));
        assert!(health.memory.unavailable.is_empty() && health.memory.total_bytes == 8 << 30 && low(&health) == is_low);
    }
}

// Another computer may have taken over the name with --replace.
#[test]
fn a_left_over_of_another_computer_is_kept() {
    let found = crate::githubapi::Runner { id: 9, ..Default::default() };
    for (id, own) in [(0, false), (7, false), (9, true)] {
        assert_eq!(Record { remote_id: id, ..Record::default() }.confirm_remote(&found).is_ok(), own, "{id}");
    }
}
