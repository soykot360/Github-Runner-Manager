//! Changes to a Linux or macOS computer.
mod health;
mod ipc;
#[cfg(target_os = "linux")]
pub(super) mod linux;
#[cfg(target_os = "macos")]
pub(super) mod macos;

#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;

pub(super) use health::{disk_space, load_average, memory, mount_options};
#[cfg(test)]
pub(super) use health::{parse_meminfo, parse_vm_stat};
pub use ipc::{call, serve};
#[cfg(test)]
pub(super) use ipc::{apple_script_string, shell_quote, socket_owner, trusted_executable};

use super::host::{Account, Host};
use super::ipc::helper_command;
use super::paths::{exists, file_name, files, join, set_mode, unless_missing};
use super::process::{Failed, capture, tail};
use super::rbac::AccessGrant;
use super::record::{Person, Record, state_dir};
use super::request::{base, install_dir};
use super::share::{links, walk};
use crate::errors::join as join_errors;
use anyhow::{Context, Result, anyhow, bail};
use nix::errno::Errno;
use nix::unistd::{Gid, Group, Uid, User};
use regex::Regex;
use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown, lchown};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;
use tokio_util::sync::CancellationToken;

pub(super) const CONFIG_SCRIPT: &str = "config.sh";
pub(super) const CONFIG_COMMAND: &str = "./config.sh";

/// '%', '"' and '\' have meaning in the systemd and launchd files that list
/// these paths.
pub(super) const FORBIDDEN: [char; 7] = ['\0', '\n', '\r', '\t', '%', '"', '\\'];

pub(super) const PRIVATE_HOME_FOLDERS: [&str; 9] = [".ssh", ".gnupg", ".config", ".local/share", "Library", ".docker", ".aws", ".kube", ".netrc"];

const LOGIN_GROUP: &str = "ghrm-nologin";
const SSH_DROP_IN: &str = "/etc/ssh/sshd_config.d/00-github-runner-manager.conf";
const MANAGED_MARKER: &str = "# Managed by GitHub Runner Manager. Removed with the last runner that needs it.\n";
const SAFE_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

pub fn host() -> &'static dyn Host {
    &system::Native
}

pub(super) fn default_base() -> String {
    "/opt/github-runner-manager".into()
}

pub(super) fn local_path(_: &str) -> bool {
    true
}

pub(super) fn same_path(a: &str, b: &str) -> bool {
    a == b
}

/// Never granted to a runner, including anything below them.
pub(super) fn system_roots() -> Vec<String> {
    [
        "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/run", "/sbin", "/sys", "/usr", "/var", "/private", "/System", "/Library",
        "/Applications", "/Volumes/Recovery",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The home folder a path is in, and its last part.
pub(super) fn home_folder(path: &str) -> Option<(String, String)> {
    static HOME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/(?:home|Users)/([^/]+)").unwrap());
    HOME.captures(path).map(|c| (c[0].to_owned(), c[1].to_owned()))
}

pub(super) fn shared_home(name: &str) -> bool {
    name == "Shared"
}

/// Runs a fixed system tool and returns its combined output.
fn tool(cancel: &CancellationToken, program: &str, args: &[&str]) -> Result<String, Failed> {
    let mut command = Command::new(program);
    command.args(args).env_clear().env("PATH", SAFE_PATH).env("LANG", "C");
    capture(command, cancel, None)
}

/// Runs a system tool that nothing interrupts.
fn system(program: &str, args: &[&str]) -> Result<String, Failed> {
    tool(&CancellationToken::new(), program, args)
}

// Accounts.

pub(super) fn privileged() -> bool {
    Uid::effective().is_root()
}

/// Whether sudo started this program, as the rule for roles does: its person's
/// own password was enough. The system's dialogs ask for an administrator's.
pub(super) fn by_own_password() -> bool {
    cfg!(test) || std::env::var_os("SUDO_UID").is_some()
}

pub(super) fn current_owner() -> i64 {
    Uid::effective().as_raw().into()
}

pub(super) fn current_id() -> String {
    Uid::current().to_string()
}

pub(super) fn owner_sid(_: i64) -> String {
    String::new()
}

pub(super) fn owner_id(owner: i64, _: &str) -> String {
    owner.to_string()
}

fn as_person(user: User) -> Person {
    Person { id: user.uid.to_string(), name: user.name, home: user.dir.to_string_lossy().into_owned() }
}

pub(super) fn person(id: &str) -> Option<Person> {
    User::from_uid(Uid::from_raw(id.parse().ok()?)).ok()?.map(as_person)
}

pub(super) fn person_named(name: &str) -> Option<Person> {
    User::from_name(name).ok()?.map(as_person)
}

pub(super) fn group_named(name: &str) -> Option<String> {
    Some(Group::from_name(name).ok()??.gid.to_string())
}

pub(super) fn group_ids(person: &Person) -> Vec<String> {
    let user = User::from_name(&person.name).ok().flatten();
    user.map_or_else(Vec::new, |u| group_list(&u.name, u.gid)).iter().map(u32::to_string).collect()
}

/// The groups of a user, its own included; nix has no such call for macOS.
fn group_list(name: &str, gid: Gid) -> Vec<u32> {
    let Ok(name) = CString::new(name) else { return vec![] };
    let mut size = 64;
    while size <= 1 << 16 {
        let mut groups = vec![0; size];
        let mut count = size as libc::c_int;
        // SAFETY: groups holds count entries, and the call writes no more than that.
        let found = unsafe { libc::getgrouplist(name.as_ptr(), gid.as_raw() as _, groups.as_mut_ptr(), &raw mut count) };
        if found >= 0 {
            groups.truncate(count as usize);
            #[allow(clippy::unnecessary_cast)] // macOS has signed ones
            return groups.into_iter().map(|g| g as u32).collect();
        }
        size *= 4;
    }
    vec![]
}

/// shortcut: IDs above 2^31-1 are refused; no runner account uses one.
fn usable_id(name: &str, id: u32) -> Result<i64> {
    match i32::try_from(id) {
        Ok(id) => Ok(id.into()),
        Err(_) => bail!("user {name}: unusable user or group ID {id}"),
    }
}

fn lookup_account(name: &str, admin_groups: &[&str]) -> Result<Option<Account>> {
    let user = match User::from_name(name) {
        Ok(Some(user)) => user,
        Ok(None) | Err(Errno::ENOENT | Errno::ESRCH) => return Ok(None), // some name services say so with an error
        Err(e) => return Err(e).with_context(|| format!("user {name}")),
    };
    let groups = group_list(name, user.gid);
    let admin = |gid: &u32| Group::from_gid(Gid::from_raw(*gid)).ok().flatten().is_some_and(|g| admin_groups.contains(&g.name.as_str()));
    Ok(Some(Account {
        name: name.to_owned(),
        uid: usable_id(name, user.uid.as_raw())?,
        gid: usable_id(name, user.gid.as_raw())?,
        admin: groups.iter().any(admin),
        groups,
        home: user.dir.to_string_lossy().into_owned(),
        sid: String::new(),
    }))
}

fn ids(account: &Account) -> Result<(u32, u32)> {
    // Never fall back to 0, which is root.
    let id = |id: i64| u32::try_from(id).map_err(|_| anyhow!("user {}: unusable user or group ID {id}", account.name));
    Ok((id(account.uid)?, id(account.gid)?))
}

/// Runs a program as an account, with its groups and home folder.
fn run_as(cancel: &CancellationToken, account: &Account, dir: &str, env: &[String], program: &str, args: &[&str]) -> Result<String, Failed> {
    let (uid, gid) = ids(account).map_err(Failed::new)?;
    let folder = CString::new(dir).map_err(Failed::new)?;
    let groups: Vec<libc::gid_t> = account.groups.clone();
    let mut command = Command::new(program);
    command.args(args).env_clear().env("PATH", SAFE_PATH).env("LANG", "C.UTF-8").env("HOME", &account.home);
    command.env("USER", &account.name).env("LOGNAME", &account.name).envs(env.iter().filter_map(|e| e.split_once('=')));
    let become_account = move || {
        // The folder last, as the account: root must not enter what it may not.
        // SAFETY: plain system calls on memory prepared before the fork.
        let done = unsafe {
            libc::setgroups(groups.len() as _, groups.as_ptr()) == 0 && libc::setgid(gid) == 0 && libc::setuid(uid) == 0 && libc::chdir(folder.as_ptr()) == 0
        };
        if done { Ok(()) } else { Err(io::Error::last_os_error()) }
    };
    // SAFETY: the closure allocates nothing and takes no lock.
    unsafe { command.pre_exec(become_account) };
    capture(command, cancel, None)
}

fn can_access(cancel: &CancellationToken, account: &Account, path: &str, mode: &str) -> bool {
    let flag = match mode {
        "read" => "-r",
        "write" => "-w",
        "traverse" => "-x",
        _ => return false,
    };
    // The shell's own test asks the kernel; Ubuntu 26.04's /bin/test (Rust
    // coreutils) reads mode bits only and misses ACL grants.
    run_as(cancel, account, "/", &[], "/bin/sh", &["-c", &format!("test {flag} \"$1\""), "sh", path]).is_ok()
}

/// Sudo rules that let the account act as someone else.
fn sudo_problem(cancel: &CancellationToken, name: &str) -> Option<String> {
    if !exists("/usr/bin/sudo") {
        return None;
    }
    match tool(cancel, "/usr/bin/sudo", &["-n", "-l", "-U", name]) {
        Err(_) => Some("its sudo rules could not be read".into()),
        Ok(rules) if rules.contains("is not allowed to run sudo") => None,
        Ok(_) => Some("sudo rules let it run commands as another user".into()),
    }
}

/// Whether sshd's effective settings refuse the manager's group.
fn denies_login_group(settings: &str) -> bool {
    static DENIED: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"(?mi)^denygroups .*\b{LOGIN_GROUP}\b")).unwrap());
    DENIED.is_match(settings)
}

// Files and folders.

fn owner_of(path: &str) -> Option<u32> {
    std::fs::symlink_metadata(path).ok().map(|i| i.uid())
}

pub(super) fn owned_by_admin(path: &str) -> bool {
    owner_of(path).is_some_and(|uid| uid == shared_owner())
}

/// Whether a folder or file belongs to root or to owner.
pub(super) fn owned_by_admin_or(path: &str, owner: Option<&Person>) -> bool {
    owner_of(path).is_some_and(|uid| uid == 0 || owner.is_none_or(|o| uid.to_string() == o.id))
}

/// Owns the files runners share; tests can't make files of root.
fn shared_owner() -> u32 {
    if cfg!(test) { Uid::effective().as_raw() } else { 0 }
}

pub(super) fn give_to(path: &str, account: &Account) -> Result<()> {
    let (uid, gid) = ids(account)?;
    lchown(path, Some(uid), Some(gid)).with_context(|| format!("could not change the owner of {path}"))
}

pub(super) fn give_file(file: &File, _: &str, account: &Account) -> Result<()> {
    let (uid, gid) = ids(account)?;
    Ok(fchown(file, Some(uid), Some(gid))?)
}

/// Opens a file somebody else controls: never through a link, and without
/// waiting for the other end if it became a pipe.
pub(super) fn open_plain(path: &str) -> io::Result<File> {
    let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path);
    file.map_err(|e| io::Error::new(e.kind(), format!("could not open {path}: {e}")))
}

/// Opens a folder, but never through a link in its last part.
pub(super) fn open_folder(path: &str) -> io::Result<File> {
    File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(path)
}

/// Whether the file has another name.
pub(super) fn linked(file: &File) -> bool {
    file.metadata().is_ok_and(|i| i.nlink() > 1)
}

/// Whether an open folder belongs to the runner user.
pub(super) fn own_folder(folder: &File, account: &Account) -> bool {
    folder.metadata().is_ok_and(|i| i64::from(i.uid()) == account.uid)
}

/// Whether the folder at path belongs to the runner user.
pub(super) fn owns(path: &str, account: &Account) -> Result<bool> {
    Ok(i64::from(fs_err::symlink_metadata(path)?.uid()) == account.uid)
}

/// Whether an open folder's owner no longer exists, as after the runner user
/// was deleted.
fn abandoned(folder: &File) -> bool {
    folder.metadata().is_ok_and(|i| person(&i.uid().to_string()).is_none())
}

/// Deletes a runner user's work folder through one handle: whoever owns a
/// folder above it can put a link in the path at any time.
pub(super) fn remove_folder_of(path: &str, account: Option<&Account>) -> Result<()> {
    let folder = open_folder(path).with_context(|| format!("{path} must be a folder, not a link"))?;
    if !abandoned(&folder) && !account.is_some_and(|a| own_folder(&folder, a)) {
        bail!("{path} is not the work folder that setup created; it was not deleted");
    }
    cap_std::fs::Dir::from_std_file(folder).remove_open_dir_all().with_context(|| format!("could not delete {path}"))
}

/// Whether a staged tree already belongs to the runner user.
pub(super) fn handed_over(path: &str) -> bool {
    owner_of(path).is_some_and(|uid| uid != 0)
}

/// Hands a freshly staged, root-only tree to the runner user. The top folder
/// goes last: until then the runner cannot reach inside to swap paths. Shared
/// runner files stay root's. Never run this, or any recursive chown, on a live
/// runner folder: it would give one runner the files every runner shares.
pub(super) fn hand_over_tree(root: &str, account: &Account) -> Result<()> {
    walk(root, &mut |path, info| {
        if info.is_file() && info.uid() == shared_owner() && links(path) > 1 {
            return Ok(()); // so no runner can change it
        }
        give_to(path, account)
    })?;
    give_to(root, account)
}

pub(super) fn secure_base() -> Result<()> {
    fs_err::create_dir_all(base())?;
    Ok(set_mode(&base(), 0o755)?) // also repairs a base made 0711 by an earlier build
}

/// Keeps state/journal root's and state/<uid> the owner's.
pub(super) fn secure_journal_dir(dir: &str, owner: i64) -> Result<()> {
    if !privileged() {
        return Ok(());
    }
    let owner = u32::try_from(owner.max(0))?;
    join_errors([Ok(set_mode(&state_dir(), 0o711)?), Ok(lchown(dir, Some(owner), None)?), Ok(set_mode(dir, 0o700)?)])
}

/// Sets the owner and mode of an existing folder through a handle opened
/// without following links, so the path cannot be swapped for a link between
/// the check and the change.
/// created: setup made this folder, now or earlier; fresh: a moment ago.
/// Whoever owns a folder above it may have put another one in its place since.
pub(super) fn secure_dir(path: &str, account: &Account, created: bool, fresh: bool) -> Result<()> {
    let folder = open_folder(path).with_context(|| format!("{path} must be a folder, not a link"))?;
    let new = || -> io::Result<bool> {
        let own = folder.metadata()?.uid() == Uid::effective().as_raw();
        Ok(own && cap_std::fs::Dir::from_std_file(folder.try_clone()?).entries()?.next().is_none())
    };
    if !own_folder(&folder, account) && !(created && abandoned(&folder)) && !(fresh && new()?) {
        bail!("workspace {path} already exists and belongs to someone else; choose a new folder name");
    }
    give_file(&folder, path, account)?;
    Ok(folder.set_permissions(PermissionsExt::from_mode(0o700))?)
}

fn managed_file(path: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.starts_with(MANAGED_MARKER))
}

fn write(path: &str, text: &str) -> Result<()> {
    fs_err::write(path, text)?;
    Ok(set_mode(path, 0o644)?)
}

/// Combines ACL permissions such as "rX" and "rw-" into "rwX".
#[cfg(target_os = "linux")]
pub(super) fn union_permissions(a: &str, b: &str) -> String {
    let has = |c: char| a.contains(c) || b.contains(c);
    let mut all: String = "rw".chars().filter(|c| has(*c)).collect();
    if let Some(run) = ['x', 'X'].into_iter().find(|c| has(*c)) {
        all.push(run);
    }
    if all.is_empty() { "---".into() } else { all }
}

// Services.

/// Whether this runner's job worker runs. The worker's command line starts
/// with the runner's own install folder, so runners sharing a user are told
/// apart.
fn busy(record: &Record, account: &Account) -> Result<bool> {
    let worker = join(&install_dir(&record.request.name), "bin/Runner.Worker");
    let pattern: String = worker.chars().flat_map(|c| ['\\', c].into_iter().skip(usize::from(!r"\.+*?()|[]{}^$".contains(c)))).collect();
    match system("/usr/bin/pgrep", &["-u", &account.uid.to_string(), "-f", &format!("^{pattern}")]) {
        Ok(_) => Ok(true),
        Err(e) if e.code == Some(1) => Ok(false),
        Err(e) => bail!("pgrep: {e}"),
    }
}

/// Places the upstream service wrapper where svc.sh would put it. The install
/// folder belongs to the runner user, so the copy runs as that user: root must
/// never follow links a job could plant there.
fn copy_runsvc(record: &Record, account: &Account) -> Result<String> {
    let dir = install_dir(&record.request.name);
    let (source, script) = (join(&dir, "bin/runsvc.sh"), join(&dir, "runsvc.sh"));
    let cancel = CancellationToken::new();
    run_as(&cancel, account, &dir, &[], "/bin/cp", &["-f", "--", &source, &script])
        .map_err(|e| anyhow!("the runner package has no usable bin/runsvc.sh; repair the runner files: {}", e.brief(2)))?;
    run_as(&cancel, account, &dir, &[], "/bin/chmod", &["755", &script]).map_err(|e| anyhow!(e.brief(2)))?;
    Ok(script)
}

/// The end of the newest runner diagnostic log, read as the runner user
/// because the folder is theirs.
fn diagnostics(record: &Record, lines: usize) -> String {
    let logs = files(&join(&install_dir(&record.request.name), "_diag"), "Runner_", ".log");
    let (Some(newest), Ok(Some(account))) = (logs.last(), lookup_account(&record.request.user, &[])) else {
        return String::new();
    };
    match run_as(&CancellationToken::new(), &account, "/", &[], "/usr/bin/tail", &["-n", &lines.to_string(), "--", newest]) {
        Ok(text) => format!("\n--- {} ---\n{text}", file_name(newest)),
        Err(_) => String::new(),
    }
}

/// Removes the service svc.sh installed for a runner folder: a systemd unit on
/// Linux, a LaunchAgent of the folder's owner on macOS.
pub(super) fn remove_foreign_service(host: &dyn Host, dir: &str, recorded: &str) -> Result<String> {
    use super::adopt::foreign_service;
    if cfg!(target_os = "linux") {
        let unit = recorded.trim_end_matches(".service");
        if !foreign_service(unit) {
            bail!("unexpected service name {recorded:?} in {dir}/.service");
        }
        host.remove_service(unit)?;
        return Ok(format!("Removed its service {unit}"));
    }
    // .service holds the LaunchAgent's path in the owner's home.
    let owner = owner_of(dir).and_then(|uid| person(&uid.to_string())).with_context(|| format!("the owner of {dir} is unknown"))?;
    let label = file_name(recorded).trim_end_matches(".plist");
    let plist = format!("{}/Library/LaunchAgents/{label}.plist", owner.home);
    if recorded != plist || !foreign_service(label) {
        bail!("unexpected service {recorded:?} in {dir}/.service");
    }
    let _ = system("/bin/launchctl", &["bootout", &format!("gui/{}/{label}", owner.id)]);
    unless_missing(fs_err::remove_file(&plist))?;
    Ok(format!("Removed its LaunchAgent {label}"))
}

/// The runner reads its key file as it is here.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn protect_runner_key(key: Vec<u8>) -> Result<Vec<u8>> {
    Ok(key)
}

pub fn hostname() -> String {
    rustix::system::uname().nodename().to_string_lossy().into_owned()
}

// The right to start the helper.

pub(super) const SUDOERS: &str = "/etc/sudoers.d/github-runner-manager";

/// This program's real path.
fn executable() -> Result<PathBuf> {
    Ok(crate::platform::program()?.canonicalize()?)
}

/// Quotes the characters sudoers gives meaning to in a command.
fn sudoers_escape(text: &str) -> String {
    text.chars().flat_map(|c| ['\\', c].into_iter().skip(usize::from(!"\\ ,:=".contains(c)))).collect()
}

/// Lets people granted a role run this program's helper, and nothing else, as
/// root. They authenticate with their own password; the helper then enforces
/// their role.
pub(super) fn sudoers_rules(grants: &[AccessGrant], program: &str) -> String {
    let command: Vec<_> = helper_command(program, "*").iter().map(|a| if a == "*" { a.clone() } else { sudoers_escape(a) }).collect();
    let mut seen = BTreeSet::new();
    let mut rules = String::new();
    for grant in grants.iter().filter(|g| g.role != "viewer") {
        let who = format!("{}{}", if grant.kind == "group" { "%#" } else { "#" }, grant.id);
        if seen.insert(who.clone()) {
            rules += &format!("{who} ALL=(root) {}\n", command.join(" "));
        }
    }
    if rules.is_empty() {
        return rules;
    }
    format!("# Managed by GitHub Runner Manager (ghrunner access). Lets people granted a role\n# authorize only its runner helper; the helper enforces the role.\n{rules}")
}

pub(super) fn apply_sudoers(cancel: &CancellationToken, grants: &[AccessGrant]) -> Result<()> {
    let folder = super::paths::dir(SUDOERS);
    if !exists(&folder) {
        return Ok(()); // no sudoers.d: only administrators can authorize the helper
    }
    let program = executable()?;
    let rules = sudoers_rules(grants, program.to_str().context("this program's path is not valid text")?);
    if rules.is_empty() {
        return Ok(unless_missing(fs_err::remove_file(SUDOERS))?);
    }
    let mut file = tempfile::Builder::new().prefix(".github-runner-manager-").tempfile_in(&folder)?;
    file.write_all(rules.as_bytes())?;
    file.as_file().set_permissions(PermissionsExt::from_mode(0o440))?;
    let path = file.path().to_string_lossy().into_owned();
    tool(cancel, "/usr/sbin/visudo", &["-c", "-f", &path])
        .map_err(|e| anyhow!("the sudo rule for granted roles was rejected by visudo, nothing changed: {}", tail(&e.output, 2)))?;
    file.persist(SUDOERS).map_err(|e| e.error)?;
    Ok(())
}
