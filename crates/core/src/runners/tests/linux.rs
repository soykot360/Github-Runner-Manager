//! What Linux alone does: ACLs, the service sandbox, packages, processes.
use super::*;
use crate::runners::host::{AclRecord, AclSnapshot};
use crate::runners::native::linux::*;
use crate::runners::record::AppliedGrant;
use crate::runners::request::{READ_ONLY, READ_WRITE, STANDARD};
use std::os::unix::ffi::OsStrExt;
use std::process::{Child, Command};

#[test]
fn getfacl_output_is_read() {
    let text = "# file: /d/t\n# owner: root\n# group: root\nuser::rwx\ngroup::r-x\nother::---\n\n\
        # file: /d/t/f\n# owner: root\n# group: root\nuser::rw-\nuser:ghr-a:r--\nuser:alice:rwx\t#effective:r-x\ngroup::r--\nmask::r-x\nother::r--\n\n\
        # file: /d/t/sp\\040ace\n# owner: root\n# group: root\nuser::rwx\ngroup::r-x\nother::r-x\ndefault:user::rwx\ndefault:user:ghr-a:r-x\ndefault:group::r-x\ndefault:mask::r-x\ndefault:other::r-x\n";
    let files = parse_acls(text.as_bytes(), "ghr-a");
    let [plain, masked, folder] = &files[..] else { panic!("{files:?}") };
    let record = &masked.record;
    assert_eq!((record.path.as_str(), record.access.as_str(), record.mask.as_str()), ("/d/t/f", "r--", "r-x"));
    assert!(masked.named && masked.conflict.as_deref() == Some("user:alice:rwx"));
    let record = &folder.record;
    assert_eq!((record.path.as_str(), record.default.as_str(), record.default_mask.as_str()), ("/d/t/sp ace", "r-x", "r-x"));
    assert!(record.has_default && !folder.named_default);
    assert!(plain.record.mask.is_empty() && !plain.named && !plain.record.has_default);
}

#[test]
fn the_service_unit() {
    BASE.set(Some("/opt/github-runner-manager".into()));
    let grant = |path: &str, access: &str| AppliedGrant { path: path.into(), access: access.into(), traverse: vec![] };
    let request = Request { docker: true, cpu_percent: 150, memory_mb: 2048, ..valid() };
    let grants = vec![grant("/home/me/src", READ_ONLY), grant("/srv/cache", READ_WRITE), grant("/data/ws", "workspace")];
    let mut record = Record { request, workspace: "/data/ws".into(), grants, ..Record::default() };
    let home = "/opt/github-runner-manager/home/ghr-build-01";
    let account = Account { name: "ghr-build-01".into(), uid: 990, home: home.into(), ..Account::default() };
    let unit = service_unit(&record, &account, "/run.sh").unwrap();
    for want in [
        "NoNewPrivileges=yes\n",
        "ProtectSystem=strict\n",
        "ProtectHome=tmpfs\n",
        "PrivateTmp=yes\n",
        &format!(r#"ReadWritePaths="/opt/github-runner-manager/runners/build-01" "/data/ws" "{home}" "/srv/cache""#),
        r#"BindPaths=-"/run/user/990""#,
        r#"BindReadOnlyPaths="/home/me/src""#,
        r#"InaccessiblePaths=-"/opt/github-runner-manager/state""#,
        "Wants=user@990.service\nAfter=user@990.service\n\n[Service]\nExecStart=/run.sh\nUser=ghr-build-01\n",
        "Environment=DOCKER_HOST=unix:///run/user/990/docker.sock XDG_RUNTIME_DIR=/run/user/990\nCPUQuota=150%\nMemoryMax=2048M\nOOMPolicy=continue\nSlice=user-990.slice\n",
        "\n\n[Install]\nWantedBy=multi-user.target\n",
    ] {
        assert!(unit.contains(want), "{want}:\n{unit}");
    }
    assert!(!unit.contains("RestrictSUIDSGID"), "it breaks tar on Ubuntu 26.04 (openat2 gets ENOSYS)");
    for home in ["/home/x\" ReadWritePaths=\"/etc", "/home/x%h", r"/home/x\y", "/home/x\ny"] {
        assert!(sandbox(&record, &Account { home: home.into(), ..account.clone() }).is_err(), "{home:?}");
    }
    record.request.profile = STANDARD.into();
    assert!(sandbox(&record, &account).unwrap().is_empty());
}

#[test]
fn outbound_rules_name_the_user() {
    for (rule, covered) in [("999", true), ("{ 998, 999 }", true), ("9990", false), ("{ 998, 1999 }", false)] {
        assert_eq!(outbound_covers(&format!("meta skuid != {rule} accept"), 999), covered, "{rule}");
    }
}

#[test]
fn users_with_websites_stay_on_this_computer() {
    let rules = outbound_rules(&["998".into(), "999".into(), "100000-165535".into()], &["999".into()]);
    let order = ["skuid != { 998, 999, 100000-165535 } accept", "skuid { 999 } meta l4proto { tcp, udp } th dport 53 reject", "\"lo\" accept", "skuid { 999 } reject", "udp dport 53 accept"];
    let places: Vec<_> = order.iter().map(|rule| rules.find(rule).unwrap_or_else(|| panic!("{rule}:\n{rules}"))).collect();
    assert!(places.is_sorted(), "{rules}");
    assert!(!outbound_rules(&["998".into()], &[]).contains("skuid { "));
}

#[test]
fn missing_packages_are_explained() {
    let (missing, libraries) = (["acl", "libicu", "libssl3t64", "uidmap"], ["libssl.so.3", "libicuuc.so"]);
    assert_eq!(
        dependency_advice(&missing, &libraries, true),
        "the runner needs libicuuc.so, libssl.so.3, acl, uidmap; install them with: sudo dnf install libicu openssl3-libs acl shadow-utils"
    );
    let other = dependency_advice(&missing, &libraries, false);
    assert!(!other.contains("libssl3t64") && other.contains("libssl.so.3"), "{other}");
}

#[test]
fn another_rootlesskit_profile_is_found() {
    setup_base();
    let folder = scratch("apparmor.d");
    let ours = format!("{folder}/github-runner-manager-rootlesskit");
    put(&ours, "\"/usr/bin/rootlesskit\" flags=(unconfined) {\n  userns,\n}\n");
    put(&format!("{folder}/firefox"), "profile firefox /usr/lib/firefox/firefox flags=(unconfined) {\n  userns,\n}\n");
    std::fs::create_dir(format!("{folder}/abstractions")).unwrap();
    assert!(!other_rootlesskit_profile(&folder, &ours));
    // What Ubuntu 24.04+ ships in /etc/apparmor.d/rootlesskit.
    put(&format!("{folder}/rootlesskit"), "profile rootlesskit /usr/bin/rootlesskit flags=(unconfined) {\n  userns,\n}\n");
    assert!(other_rootlesskit_profile(&folder, &ours));
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Deleting a runner user once killed database containers whose user had the same ID.
#[test]
fn containers_with_the_same_user_id_are_left_alone() {
    let start = |program: &str, args: &[&str]| Command::new(program).args(args).spawn().map(Running);
    let (Ok(_inside), Ok(_outside)) =
        (start("unshare", &["--user", "--pid", "--fork", "--kill-child", "sleep", "61.7"]), start("sleep", &["61.8"]))
    else {
        return;
    };
    let find = |args: &[String]| {
        let found = Command::new("pgrep").args(args).args(["-f", "^sleep 61[.][78]$", "-a"]).output().unwrap();
        String::from_utf8(found.stdout).unwrap()
    };
    let by_user = ["-u".to_owned(), me().to_string()];
    for _ in 0..50 {
        if find(&by_user).contains("61.7") {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if !find(&by_user).contains("61.7") {
        return; // this system doesn't let the test make a process namespace
    }
    let found = find(&processes_of(&own_account("x")));
    assert!(!found.contains("61.7") && found.contains("61.8"), "matched {found:?}, want only the process outside the namespace");
}

#[test]
fn a_new_user_gets_an_unused_id() {
    let uid = unused_uid().unwrap();
    assert!((500..900).contains(&uid));
    assert!(!Command::new("getent").args(["passwd", &uid.to_string()]).output().unwrap().status.success(), "{uid} is taken");
}

#[test]
fn permissions_are_only_added() {
    for (a, b, want) in [("rX", "rw-", "rwX"), ("--x", "r--", "rx"), ("rwX", "", "rwX"), ("r-x", "rX", "rx")] {
        assert_eq!(crate::runners::native::union_permissions(a, b), want, "{a} {b}");
    }
}

#[test]
fn folder_access_never_goes_through_a_link() {
    if !Path::new("/usr/bin/setfacl").exists() {
        return;
    }
    setup_base();
    let account = Account { name: "nobody".into(), ..Account::default() };
    let acl = |path: &str| {
        let read = Command::new("/usr/bin/getfacl").args(["-p", path]).output().unwrap();
        parse_acls(&read.stdout, "nobody").remove(0).record
    };
    let (tree, other) = (scratch("tree"), scratch("other"));
    put(&format!("{tree}/sub/run.sh"), "x");
    put(&format!("{other}/secret"), "x");
    std::os::unix::fs::symlink(&other, format!("{tree}/link")).unwrap();
    let odd = Path::new(&tree).join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    std::fs::create_dir(&odd).unwrap();
    assert!(Command::new("/usr/bin/setfacl").args(["-m", "u:nobody:r-x"]).arg(&odd).status().unwrap().success());
    let before = Native.snapshot_acl(&tree, &account, true).unwrap();
    let before: AclSnapshot = serde_json::from_str(&serde_json::to_string(&before).unwrap()).unwrap(); // as it is saved
    Native.grant(&tree, &account, READ_WRITE, &before).unwrap();
    let (folder, file) = (acl(&format!("{tree}/sub")), acl(&format!("{tree}/sub/run.sh")));
    assert_eq!([&folder.access, &folder.default, &file.access].map(String::as_str), ["rwx", "rwx", "rw-"]);
    let seen = || Command::new("/usr/bin/getfacl").arg("-p").arg(&odd).output().unwrap().stdout;
    let holds = |text: Vec<u8>, want: &str| String::from_utf8_lossy(&text).contains(want);
    assert!(holds(seen(), "default:user:nobody:rwx"), "names of any bytes are handled");
    assert_eq!(acl(&other), AclRecord { path: other.clone(), ..AclRecord::default() }, "a link inside is not followed");
    // The folder's owner swaps a folder of the path for a link.
    refused(Native.grant(&format!("{tree}/link"), &account, READ_ONLY, &before), "could not open");
    refused(Native.grant(&format!("{tree}/link/secret"), &account, "traverse", &before), "could not open");
    assert!(acl(&format!("{other}/secret")).access.is_empty());
    Native.restore_acl(&tree, &account, &before).unwrap();
    assert!(holds(seen(), "\nuser:nobody:r-x\n") && !holds(seen(), "default:"), "its own access is back");
    // The folder moved and a link took its place.
    Native.grant(&tree, &account, READ_WRITE, &before).unwrap();
    std::fs::rename(&tree, format!("{tree}-moved")).unwrap();
    std::os::unix::fs::symlink(format!("{tree}-moved"), &tree).unwrap();
    Native.restore_acl(&tree, &account, &before).unwrap();
    std::fs::remove_file(&tree).unwrap();
    std::fs::rename(format!("{tree}-moved"), &tree).unwrap();
    // A file with access of its own was replaced by a link.
    let mut had = before.clone();
    had.files.push(AclRecord { path: format!("{tree}/link"), access: "r--".into(), ..AclRecord::default() });
    Native.grant(&tree, &account, READ_WRITE, &had).unwrap();
    Native.restore_acl(&tree, &account, &had).unwrap();
    assert!(acl(&format!("{tree}/sub/run.sh")).access.is_empty() && !acl(&tree).has_default);
}
