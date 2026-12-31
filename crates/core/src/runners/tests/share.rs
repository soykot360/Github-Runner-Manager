//! One copy of GitHub's files for all runners of a version.
use super::*;
use crate::runners::lifecycle::{rollback_runner, update_runner};
use crate::runners::native::hand_over_tree;
use crate::runners::request::{base, install_dir};
use crate::runners::share::{links, packages_dir, prune_shared_files, share_file, share_runner_files};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

/// Writes a runner tree the way staging leaves it: owner-only modes,
/// executable except for .dll files.
fn tree(dir: &str, files: &[(&str, &str)]) {
    for (name, body) in files {
        let path = format!("{dir}/{name}");
        put(&path, body);
        std::fs::set_permissions(&path, PermissionsExt::from_mode(if name.ends_with(".dll") { 0o600 } else { 0o700 })).unwrap();
    }
}

fn same_file(a: &str, b: &str) -> bool {
    let id = |path: &str| std::fs::symlink_metadata(path).map(|i| (i.dev(), i.ino())).ok();
    id(a).is_some() && id(a) == id(b)
}

#[test]
fn runners_share_equal_files() {
    setup_base();
    let files = [("bin/Runner.Listener", "listener"), ("bin/Runner.Listener.dll", "dll"), ("externals/node24/bin/node", "node"), ("config.sh", "per runner")];
    let [a, b] = ["a", "b"].map(install_dir);
    tree(&a, &files);
    tree(&b, &files);
    tree(&b, &[("bin/Runner.Listener.dll", "DLL")]); // same size, other content
    for dir in [&a, &b] {
        share_runner_files(&go(), dir, "2.0.0").unwrap();
    }
    let store = format!("{}/2.0.0", packages_dir());
    for (name, linked, mode) in [("bin/Runner.Listener", true, 0o555), ("externals/node24/bin/node", true, 0o555), ("bin/Runner.Listener.dll", false, 0o444)] {
        let [in_a, in_b, shared] = [&a, &b, &store].map(|d| format!("{d}/{name}"));
        assert_eq!(same_file(&in_a, &in_b), linked, "{name}");
        assert!(same_file(&in_a, &shared), "{name} of the first runner is not the shared copy");
        assert_eq!(std::fs::metadata(&shared).unwrap().mode() & 0o777, mode, "{name}: nobody may write it");
    }
    assert!(!exists(&format!("{store}/config.sh")), "files outside bin and externals stay per runner");
    share_runner_files(&go(), &a, "2.0.0").unwrap(); // again changes nothing
    // Removing one runner keeps what the other still links to.
    std::fs::remove_dir_all(&a).unwrap();
    prune_shared_files(&go()).unwrap();
    assert!(same_file(&format!("{b}/bin/Runner.Listener"), &format!("{store}/bin/Runner.Listener")));
    assert!(!exists(&format!("{store}/bin/Runner.Listener.dll")));
    std::fs::remove_dir_all(&b).unwrap();
    prune_shared_files(&go()).unwrap();
    assert!(!exists(&store));
}

#[test]
fn sharing_refuses_odd_input() {
    setup_base();
    let empty = scratch("empty");
    for version in ["", ".", "..", "../x", r"a\b"] {
        assert!(share_runner_files(&go(), &empty, version).is_err(), "{version:?}");
    }
    share_runner_files(&go(), &empty, "2.0.0").unwrap();
    prune_shared_files(&go()).unwrap();
    let dir = install_dir("c");
    tree(&dir, &[("bin/run", "x")]);
    symlink("run", format!("{dir}/bin/alias")).unwrap();
    share_runner_files(&go(), &dir, "2.0.0").unwrap();
    assert!(!exists(&format!("{}/2.0.0/bin/alias", packages_dir())), "a link must not enter the shared copy");
}

/// A computer whose runners share files; each package has body in its listener.
fn sharing(body: &'static str) -> Fake {
    let host = Fake::default();
    host.state().share = true;
    package(&host, body);
    host
}

fn package(host: &Fake, body: &'static str) {
    host.state().stage_hook = Some(Arc::new(move |dir| tree(dir, &[("bin/Runner.Listener", body), ("externals/node/bin/node", "node")])));
}

#[test]
fn install_shares_and_remove_prunes() {
    let request = setup_base();
    let host = sharing("listener");
    add(&host, &request).unwrap();
    assert_eq!(links(format!("{}/bin/Runner.Listener", install_dir(&request.name))), 2, "the runner and the shared copy");
    delete(&host, &request.name, &everything()).unwrap();
    assert_eq!(std::fs::read_dir(packages_dir()).unwrap().count(), 0);
}

// Updates share the new version and prune a version once no runner keeps it: the replaced version
// stays beside the current one for rollback.
#[test]
fn updates_share_and_prune_versions() {
    let request = setup_base();
    let name = request.name.as_str();
    let host = sharing("pinned");
    add(&host, &request).unwrap();
    let listener = format!("{}/bin/Runner.Listener", install_dir(name));
    let shared = |version: &str| format!("{}/{version}/bin/Runner.Listener", packages_dir());
    for version in ["9.9.9", "9.9.10"] {
        package(&host, version);
        update_runner(&go(), &host, name, version, 0, false, &quiet).unwrap();
        assert!(same_file(&listener, &shared(version)), "{version}");
    }
    assert!(same_file(&format!("{}/bin.9.9.9/Runner.Listener", install_dir(name)), &shared("9.9.9")));
    assert!(!exists(&format!("{}/{}", packages_dir(), crate::runnerpkg::VERSION)), "the version two updates back is still shared");
    rollback_runner(&host, name, 0, false, &quiet).unwrap();
    assert!(same_file(&listener, &shared("9.9.9")));
}

// The handover gives the runner its tree but leaves shared files to their owner.
#[test]
fn the_handover_keeps_shared_files() {
    setup_base();
    let dir = format!("{}/runners/h", base());
    tree(&dir, &[("bin/shared", "s"), ("bin/private", "p")]);
    let group = |name: &str| i64::from(std::fs::metadata(format!("{dir}/bin/{name}")).unwrap().gid());
    let own = group("private");
    let groups = rustix::process::getgroups().unwrap();
    let Some(other) = groups.iter().map(|g| i64::from(g.as_raw())).find(|g| *g != own) else {
        return; // needs a second group to see the handover
    };
    share_file(&format!("{dir}/bin/shared"), &format!("{}/1/bin/shared", packages_dir())).unwrap();
    hand_over_tree(&dir, &Account { gid: other, ..own_account("x") }).unwrap();
    assert_eq!((group("private"), group("shared")), (other, own));
}
