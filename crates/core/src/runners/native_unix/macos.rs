//! macOS: launchd services, chmod ACLs and Directory Services accounts.
use super::*;
use crate::platform::look_path;
use crate::runnerpkg::Asset;
use crate::runners::host::{AclSnapshot, DockerInfo, ServiceState};
use crate::runners::paths::{dir, gone, last_lines, remove_all};
use crate::runners::record::{Isolation, RootlessState};
use crate::runners::request::{READ_ONLY, READ_WRITE, Request, service_name};
use crate::runners::setup::stage_into;
use std::collections::BTreeMap;
use std::time::Duration;

pub(in crate::runners) struct Native;

const DSCL: &str = "/usr/bin/dscl";
const DSEDITGROUP: &str = "/usr/sbin/dseditgroup";
const LAUNCHCTL: &str = "/bin/launchctl";
const NO_DOCKER: &str = "for a separate runner account is not supported on macOS";

impl Host for Native {
    fn os(&self) -> &'static str {
        "darwin"
    }

    fn lookup_user(&self, name: &str) -> Result<Option<Account>> {
        lookup_account(name, &["admin", "wheel"])
    }

    fn create_user(&self, name: &str, home: &str) -> Result<Account> {
        let uid = free_service_id("/Users", "UniqueID")?.to_string();
        let gid = free_service_id("/Groups", "PrimaryGroupID")?.to_string();
        system(DSEDITGROUP, &["-o", "create", "-i", &gid, "-r", &format!("GitHub runner {name}"), name]).with_context(|| format!("could not create group {name}"))?;
        let user = format!("/Users/{name}");
        let real_name = format!("GitHub Actions runner {name}");
        for (key, value) in [
            ("UniqueID", uid.as_str()),
            ("PrimaryGroupID", &gid),
            ("UserShell", "/usr/bin/false"),
            ("NFSHomeDirectory", home),
            ("RealName", &real_name),
            ("IsHidden", "1"),
            ("Password", "*"),
        ] {
            if let Err(e) = system(DSCL, &[".", "-create", &user, key, value]) {
                let _ = system(DSCL, &[".", "-delete", &user]);
                let _ = system(DSEDITGROUP, &["-o", "delete", name]);
                bail!("could not create user {name}: {e}");
            }
        }
        fs_err::create_dir_all(home)?;
        set_mode(home, 0o700)?;
        let account = self.lookup_user(name)?.with_context(|| format!("user {name} was created but cannot be found"))?;
        give_to(home, &account)?;
        Ok(account)
    }

    fn delete_user(&self, account: &Account) -> Result<()> {
        if !account.home.starts_with(&format!("{}/home/", base())) {
            bail!("refusing to delete {}: its home is not one the manager created", account.name);
        }
        system(DSCL, &[".", "-delete", &format!("/Users/{}", account.name)])?;
        let _ = system(DSEDITGROUP, &["-o", "delete", &account.name]);
        Ok(remove_all(&account.home)?)
    }

    fn user_problems(&self, cancel: &CancellationToken, account: &Account) -> Vec<String> {
        let entry = tool(cancel, DSCL, &[".", "-read", &format!("/Users/{}", account.name), "UserShell", "AuthenticationAuthority"]);
        let entry = entry.unwrap_or_else(|e| e.output);
        let mut problems = vec![];
        let shell = entry.lines().find_map(|l| l.strip_prefix("UserShell: ")).map(str::trim);
        if let Some(shell) = shell.filter(|s| !["/usr/bin/false", "/sbin/nologin", "/usr/sbin/nologin"].contains(s)) {
            problems.push(format!("it has the login shell {shell}"));
        }
        if entry.contains("ShadowHash") {
            problems.push("it has a password, so it can sign in".into());
        }
        if privileged() {
            problems.extend(sudo_problem(cancel, &account.name));
        }
        problems
    }

    /// Refuses a folder where the account already has an entry: macOS ACL
    /// entries are ordered, so the manager does not try to rebuild them.
    /// shortcut: only the top folder is checked; check the files below too if
    /// a runner account with entries of its own ever has to be supported.
    fn snapshot_acl(&self, path: &str, account: &Account, recursive: bool) -> Result<AclSnapshot> {
        let entries = own_entries(path, &account.name).map_err(|_| anyhow!("could not read the permissions of {path}"))?;
        if !entries.is_empty() {
            bail!("{path} already has an access entry for {}; remove it or pick another folder", account.name);
        }
        Ok(AclSnapshot { recursive, files: vec![] })
    }

    fn grant(&self, path: &str, account: &Account, access: &str, _: &AclSnapshot) -> Result<()> {
        let rights = match access {
            READ_ONLY => "list,search,readattr,readextattr,readsecurity,read,execute,file_inherit,directory_inherit",
            READ_WRITE => {
                "list,search,add_file,add_subdirectory,delete_child,readattr,writeattr,readextattr,writeextattr,readsecurity,read,write,append,execute,delete,file_inherit,directory_inherit"
            }
            "traverse" => "search",
            _ => bail!("unknown access {access:?}"),
        };
        let entry = format!("user:{} allow {rights}", account.name);
        let args = ["-R", "+a", &entry, path];
        system("/bin/chmod", if access == "traverse" { &args[1..] } else { &args })?;
        Ok(())
    }

    /// Deletes every ACL entry for the account, explicit or inherited, by
    /// index, so entries for other users stay untouched.
    fn restore_acl(&self, path: &str, account: &Account, prior: &AclSnapshot) -> Result<()> {
        if gone(path) {
            return Ok(());
        }
        let revoke = |path: &str| -> Result<()> {
            let entries = match own_entries(path, &account.name) {
                Err(_) if gone(path) => return Ok(()), // deleted meanwhile
                read => read?,
            };
            for index in entries.iter().rev() {
                system("/bin/chmod", &["-a#", index, path])?;
            }
            Ok(())
        };
        if prior.recursive {
            walk(path, &mut |path, _| revoke(path))?;
        }
        revoke(path)
    }

    fn can_access(&self, cancel: &CancellationToken, account: &Account, path: &str, mode: &str) -> bool {
        can_access(cancel, account, path, mode)
    }

    fn docker(&self) -> DockerInfo {
        DockerInfo {
            installed: look_path("docker").is_ok(),
            mode: "desktop".into(),
            reason: "Docker Desktop's socket belongs to the signed-in user and cannot be shared with a separate runner account".into(),
            ..DockerInfo::default()
        }
    }

    fn docker_group(&self, _: &Account, _: bool) -> Result<bool> {
        bail!("Docker access {NO_DOCKER}")
    }

    fn enable_rootless(&self, _: &CancellationToken, _: &Account, _: &mut RootlessState) -> Result<()> {
        bail!("rootless Docker {NO_DOCKER}")
    }

    fn disable_rootless(&self, _: &CancellationToken, _: &Account, _: &RootlessState) -> Result<()> {
        Ok(())
    }

    /// Keeps the manager's group equal to the restricted runner users and
    /// tells sshd, which launchd starts per connection, to refuse it.
    fn restrict_logins(&self, cancel: &CancellationToken, users: &[String]) -> Result<()> {
        let group = format!("/Groups/{LOGIN_GROUP}");
        let known = tool(cancel, DSCL, &[".", "-read", &group]).is_ok();
        if users.is_empty() {
            let mut results = vec![];
            if managed_file(SSH_DROP_IN) {
                results.push(fs_err::remove_file(SSH_DROP_IN).map_err(Into::into));
            }
            if known {
                results.push(tool(cancel, DSEDITGROUP, &["-o", "delete", LOGIN_GROUP]).map(drop).map_err(Into::into));
            }
            return join_errors(results);
        }
        if !known {
            let id = free_service_id("/Groups", "PrimaryGroupID")?.to_string();
            tool(cancel, DSEDITGROUP, &["-o", "create", "-i", &id, "-r", "GitHub runner users without SSH", LOGIN_GROUP])?;
        }
        let members = group_members(&tool(cancel, DSCL, &[".", "-read", &group, "GroupMembership"]).unwrap_or_default());
        let edit = |change: &str, user: &str| tool(cancel, DSEDITGROUP, &["-o", "edit", change, user, "-t", "user", LOGIN_GROUP]);
        for user in users.iter().filter(|u| !members.contains(u)) {
            edit("-a", user)?;
        }
        for user in members.iter().filter(|u| !users.contains(u)) {
            edit("-d", user)?;
        }
        let want = format!("{MANAGED_MARKER}DenyGroups {LOGIN_GROUP}\n");
        match std::fs::read_to_string(SSH_DROP_IN) {
            Ok(have) if have == want => return Ok(()),
            Ok(have) if !have.starts_with(MANAGED_MARKER) => bail!("{SSH_DROP_IN} exists and was not written by this app; nothing was changed"),
            _ => {}
        }
        fs_err::create_dir_all(dir(SSH_DROP_IN))?;
        write(SSH_DROP_IN, &want)?;
        if let Err(e) = tool(cancel, "/usr/sbin/sshd", &["-t"])
            && e.output.contains("DenyGroups")
        {
            let _ = std::fs::remove_file(SSH_DROP_IN);
            bail!("the SSH server rejected the login policy, so it was removed again: {}", e.brief(3));
        }
        Ok(())
    }

    fn restrict_outbound(&self, _: &CancellationToken, users: &BTreeMap<i64, Option<Vec<String>>>, _: &[String]) -> Result<()> {
        if !users.is_empty() {
            bail!("limiting outbound traffic per runner user is not available on macOS yet");
        }
        Ok(())
    }

    fn controls(&self, cancel: &CancellationToken, record: &Record, account: &Account) -> Vec<Isolation> {
        let control = |name: &str, enforced: bool, detail: String| Isolation { name: name.into(), available: true, enforced, detail };
        let missing = |name: &str, detail: &str| Isolation { name: name.into(), detail: detail.into(), ..Isolation::default() };
        let problems = self.user_problems(cancel, account);
        let login = if problems.is_empty() { "No login shell and no password".into() } else { problems.join("; ") };
        let mut controls = vec![control("Interactive login", problems.is_empty(), login)];
        if !record.request.is_restricted() {
            return controls;
        }
        let (mut refused, mut detail) = (true, "Remote Login is off".to_owned());
        if tool(cancel, LAUNCHCTL, &["print", "system/com.openssh.sshd"]).is_ok() {
            let settings = tool(cancel, "/usr/sbin/sshd", &["-T", "-C", &format!("user={},host=localhost,addr=127.0.0.1", account.name)]);
            refused = settings.is_ok_and(|s| denies_login_group(&s));
            detail = if refused { format!("sshd refuses members of {LOGIN_GROUP}, checked with sshd -T") } else { format!("sshd does not refuse {}", account.name) };
        }
        controls.push(control("SSH and SFTP login", refused, detail));
        controls.push(missing("Service sandbox", "macOS offers no supported sandbox for launchd daemons; the runner is limited by its user's file permissions"));
        controls.push(missing("Outbound network", "Per-user outbound limits are not available on macOS yet"));
        controls
    }

    fn missing_dependencies(&self, _: Option<&Request>) -> Result<Vec<String>> {
        Ok(vec![])
    }

    fn install_dependencies(&self, _: &CancellationToken, _: &[String]) -> Result<()> {
        Ok(())
    }

    fn stage(&self, cancel: &CancellationToken, dir: &str, asset: &Asset) -> Result<()> {
        stage_into(cancel, dir, asset)
    }

    fn run_as(&self, cancel: &CancellationToken, account: &Account, dir: &str, env: &[String], program: &str, args: &[&str]) -> Result<String, Failed> {
        run_as(cancel, account, dir, env, program, args)
    }

    fn schedule_maintenance(&self, command: Option<&[String]>) -> Result<()> {
        const NAME: &str = "io.github.soykot360.github-runner-manager.maintenance";
        let (path, target) = (boot_plist(NAME), format!("system/{NAME}"));
        let Some(command) = command else {
            if gone(&path) {
                return Ok(());
            }
            // A daemon that turns itself off would end here before its file is gone.
            fs_err::remove_file(&path)?;
            let _ = system(LAUNCHCTL, &["bootout", &target]);
            return Ok(());
        };
        let words: String = command.iter().map(|word| format!("<string>{}</string>", escape(word))).collect();
        write(&path, &format!("{PLIST_HEAD}  <key>Label</key><string>{NAME}</string>\n  <key>ProgramArguments</key><array>{words}</array>\n  <key>StartInterval</key><integer>3600</integer>\n</dict>\n</plist>\n"))?;
        boot_out(&target)?;
        system(LAUNCHCTL, &["bootstrap", "system", &path])?;
        Ok(())
    }

    /// Writes upstream's launchd definition as a system daemon that runs as
    /// the runner user, so it works without anyone signed in.
    fn install_service(&self, record: &Record, account: &Account) -> Result<()> {
        let script = copy_runsvc(record, account)?;
        let name = service_name(&record.request.name);
        let log = service_log(&name);
        fs_err::create_dir_all(SERVICE_LOGS)?;
        let file = File::options().append(true).create(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(&log).with_context(|| format!("could not open {log}"))?;
        give_file(&file, &log, account)?;
        file.set_permissions(PermissionsExt::from_mode(0o600))?;
        drop(file);
        let (mut path, mut stale) = (boot_plist(&name), parked_plist(&name));
        if !record.request.start_at_boot {
            std::mem::swap(&mut path, &mut stale);
        }
        fs_err::create_dir_all(dir(&path))?;
        write(&path, &service_plist(&name, &script, &account.name, &install_dir(&record.request.name), &log))?;
        let _ = std::fs::remove_file(stale);
        let target = format!("system/{name}");
        let _ = system(LAUNCHCTL, &["enable", &target]); // clears a disable left by an earlier build
        boot_out(&target)?;
        system(LAUNCHCTL, &["bootstrap", "system", &path])?;
        system(LAUNCHCTL, &["kickstart", &target])?;
        Ok(())
    }

    fn remove_service(&self, name: &str) -> Result<()> {
        if plist_path(name).is_none() {
            return Ok(());
        }
        let target = format!("system/{name}");
        boot_out(&target)?;
        let _ = system(LAUNCHCTL, &["enable", &target]);
        let _ = std::fs::remove_file(service_log(name));
        join_errors([boot_plist(name), parked_plist(name)].map(|p| Ok(unless_missing(fs_err::remove_file(p))?)))
    }

    /// Keeps running state and boot behavior independent: start and stop never
    /// move the plist, enable and disable never start or stop.
    fn control_service(&self, name: &str, action: &str) -> Result<()> {
        let path = plist_path(name).context("the runner service is not installed; use repair")?;
        let target = format!("system/{name}");
        match action {
            "start" | "restart" => {
                if action == "restart" {
                    boot_out(&target)?;
                }
                if system(LAUNCHCTL, &["print", &target]).is_err() {
                    system(LAUNCHCTL, &["bootstrap", "system", &path])?;
                }
                system(LAUNCHCTL, &["kickstart", &target])?;
                Ok(())
            }
            "stop" => boot_out(&target),
            "enable" => move_plist(&parked_plist(name), &boot_plist(name)),
            "disable" => move_plist(&boot_plist(name), &parked_plist(name)),
            _ => bail!("unknown service action"),
        }
    }

    fn service_state(&self, name: &str) -> Result<ServiceState> {
        Ok(ServiceState {
            installed: plist_path(name).is_some(),
            running: system(LAUNCHCTL, &["print", &format!("system/{name}")]).is_ok_and(|s| s.contains("state = running")),
            start_at_boot: !gone(&boot_plist(name)),
            busy: false,
        })
    }

    fn busy(&self, record: &Record, account: &Account) -> Result<bool> {
        busy(record, account)
    }

    fn logs(&self, record: &Record, lines: usize) -> Result<String> {
        let log = match fs_err::read(service_log(&service_name(&record.request.name))) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            read => read?,
        };
        Ok(format!("--- service.log ---\n{}{}", last_lines(&String::from_utf8_lossy(&log), lines), diagnostics(record, lines)))
    }
}

/// An unused ID in the hidden service-account range.
fn free_service_id(kind: &str, attribute: &str) -> Result<u32> {
    let list = system(DSCL, &[".", "-list", kind, attribute])?;
    let used: Vec<_> = list.lines().filter_map(|l| l.split_whitespace().nth(1)?.parse().ok()).collect();
    (450..500).find(|id| !used.contains(id)).context("no free service account id between 450 and 499")
}

/// Reads `dscl -read GROUP GroupMembership`. A group without members prints
/// "No such key: GroupMembership" instead.
pub(in crate::runners) fn group_members(text: &str) -> Vec<String> {
    text.trim().strip_prefix("GroupMembership:").unwrap_or("").split_whitespace().map(str::to_owned).collect()
}

/// The indexes of the account's ACL entries on path, in order.
fn own_entries(path: &str, account: &str) -> Result<Vec<String>> {
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d+): (?:user|group):(\S+) ").unwrap());
    let list = system("/bin/ls", &["-led", path])?;
    Ok(list.lines().filter_map(|l| ENTRY.captures(l)).filter(|c| &c[2] == account).map(|c| c[1].to_owned()).collect())
}

// A daemon starts at boot when its plist is in /Library/LaunchDaemons. With
// start at boot off, the same plist is parked in the manager's root-owned
// services folder, from where it can still be started by hand. launchctl
// disable is never used for this: it would also block manual starts.

fn boot_plist(name: &str) -> String {
    format!("/Library/LaunchDaemons/{name}.plist")
}

fn parked_plist(name: &str) -> String {
    format!("{}/services/{name}.plist", base())
}

/// Where the plist is now, when it is installed.
fn plist_path(name: &str) -> Option<String> {
    [boot_plist(name), parked_plist(name)].into_iter().find(|p| !gone(p))
}

fn move_plist(from: &str, to: &str) -> Result<()> {
    if !gone(to) {
        return Ok(unless_missing(fs_err::remove_file(from))?); // already there; drop a stale copy
    }
    fs_err::create_dir_all(dir(to))?;
    Ok(fs_err::rename(from, to)?)
}

/// The logs sit in a root-owned folder outside the runner's folder, so a job
/// cannot swap the path for a link. launchd opens a log as the job's user and
/// exits 78 (EX_CONFIG) when it cannot, so the file is made the user's first.
const SERVICE_LOGS: &str = "/Library/Logs/github-runner-manager";

fn service_log(name: &str) -> String {
    format!("{SERVICE_LOGS}/{name}.log")
}

const PLIST_HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
"#;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&#34;").replace('\'', "&#39;")
}

fn service_plist(name: &str, script: &str, user: &str, dir: &str, log: &str) -> String {
    let [name, script, user, dir, log] = [name, script, user, dir, log].map(escape);
    format!(
        r#"{PLIST_HEAD}  <key>Label</key><string>{name}</string>
  <key>ProgramArguments</key><array><string>{script}</string></array>
  <key>UserName</key><string>{user}</string>
  <key>GroupName</key><string>{user}</string>
  <key>WorkingDirectory</key><string>{dir}</string>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
  <key>EnvironmentVariables</key><dict><key>ACTIONS_RUNNER_SVC</key><string>1</string></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>SessionCreate</key><true/>
</dict>
</plist>
"#
    )
}

/// Unloads a launchd job and waits until launchd has removed it: bootout
/// returns while the job still exits, and a start in that window kickstarts a
/// job that then disappears.
fn boot_out(target: &str) -> Result<()> {
    let _ = system(LAUNCHCTL, &["bootout", target]);
    for _ in 0..120 {
        if system(LAUNCHCTL, &["print", target]).is_err() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    bail!("the runner service did not stop within 30 seconds")
}
