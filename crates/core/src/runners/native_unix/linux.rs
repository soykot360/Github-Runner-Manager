//! Linux: systemd services, ACLs, Docker, sshd and nftables.
use super::*;
use crate::platform::look_path;
use crate::runnerpkg::Asset;
use crate::runners::filter::{RULES, Rules};
use crate::runners::host::{AclRecord, AclSnapshot, DockerInfo, ServiceState};
use crate::runners::paths::{dir, remove_all};
use crate::runners::record::{Isolation, RootlessState, journal_dir, replace_file};
use crate::runners::request::{OUTBOUND_WEB, READ_ONLY, READ_WRITE, Request, first_set, service_name};
use crate::runners::setup::stage_into;
use crate::runners::share::walk_any;
use crate::task;
use std::os::unix::fs::DirBuilderExt;
use std::collections::BTreeMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

pub(in crate::runners) struct Native;

const ROOTLESS_TOOL: &str = "/usr/bin/dockerd-rootless-setuptool.sh";
const ROOTLESS_REASON: &str =
    "rootless Docker needs Docker Engine from Docker's packages, including docker-ce-rootless-extras; Ubuntu's docker.io package does not include the rootless tools";
const APPARMOR_FILE: &str = "/etc/apparmor.d/github-runner-manager-rootlesskit";
const NFT_TABLE: &str = "github_runner_manager";
const OUTBOUND_RULES: &str = "/etc/github-runner-manager/outbound.nft";
const OUTBOUND_UNIT: &str = "io.github.soykot360.runner-outbound";
const FILTER_UNIT: &str = "io.github.soykot360.runner-websites";
const SUBID_BLOCK: u64 = 65536;
const SYSTEMCTL: &str = "/usr/bin/systemctl";

const MAINTENANCE_UNIT: &str = "github-runner-manager-maintenance";

fn unit_path(name: &str) -> String {
    format!("/etc/systemd/system/{name}.service")
}

impl Host for Native {
    fn os(&self) -> &'static str {
        "linux"
    }

    fn lookup_user(&self, name: &str) -> Result<Option<Account>> {
        lookup_account(name, &["sudo", "wheel", "admin", "root"])
    }

    fn create_user(&self, name: &str, home: &str) -> Result<Account> {
        fs_err::create_dir_all(dir(home))?;
        let uid = unused_uid()?.to_string();
        system(
            "/usr/sbin/useradd",
            &[
                "--system", "--uid", &uid, "--user-group", "--create-home", "--home-dir", home, "--shell", "/usr/sbin/nologin", "--comment", "GitHub Actions runner",
                name,
            ],
        )
        .with_context(|| format!("could not create user {name}"))?;
        set_mode(home, 0o700)?;
        self.lookup_user(name)?.with_context(|| format!("user {name} was created but cannot be found"))
    }

    fn delete_user(&self, account: &Account) -> Result<()> {
        if !account.home.starts_with(&format!("{}/home/", base())) {
            bail!("refusing to delete {}: its home is not one the manager created", account.name);
        }
        let _ = system("/usr/bin/loginctl", &["terminate-user", &account.name]); // leftover user services would block userdel
        kill_processes(account);
        system("/usr/sbin/userdel", &["--remove", &account.name])?;
        Ok(remove_all(&account.home)?)
    }

    fn user_problems(&self, cancel: &CancellationToken, account: &Account) -> Vec<String> {
        let mut problems = vec![];
        if let Ok(entry) = tool(cancel, "/usr/bin/getent", &["passwd", &account.name])
            && let Some(shell) = entry.trim().split(':').nth(6)
            && !["/usr/sbin/nologin", "/sbin/nologin", "/bin/false", "/usr/bin/false"].contains(&shell)
        {
            problems.push(format!("it has the login shell {shell}"));
        }
        if !privileged() {
            return problems; // the password state and sudo rules are checked again with administrator rights
        }
        match tool(cancel, "/usr/bin/passwd", &["-S", &account.name]) {
            Ok(state) => match state.split_whitespace().nth(1) {
                Some("P") => problems.push("it has a password, so it can sign in".into()),
                Some("NP") => problems.push("it has an empty password".into()),
                _ => {}
            },
            Err(_) => problems.push("its password state could not be read".into()),
        }
        problems.extend(sudo_problem(cancel, &account.name));
        problems
    }

    /// Records the account's entries and every mask under path. It refuses
    /// when an existing entry is limited by its mask: adding an entry
    /// recalculates the mask and would widen that entry's effective access.
    fn snapshot_acl(&self, path: &str, account: &Account, recursive: bool) -> Result<AclSnapshot> {
        let text = getfacl(path, recursive).with_context(|| format!("could not read the permissions of {path}"))?;
        let mut files = vec![];
        for file in parse_acls(&text, &account.name) {
            let record = file.record;
            if let Some(conflict) = file.conflict {
                bail!(
                    "{} has the entry {conflict}, which its ACL mask limits; granting access would recalculate the mask and widen it. Adjust that entry or pick another folder",
                    record.path
                );
            }
            if !record.access.is_empty() || !record.default.is_empty() || !record.mask.is_empty() || record.has_default {
                files.push(record);
            }
        }
        Ok(AclSnapshot { recursive, files })
    }

    fn grant(&self, path: &str, account: &Account, access: &str, prior: &AclSnapshot) -> Result<()> {
        let permissions = match access {
            READ_ONLY => "rX",
            READ_WRITE => "rwX",
            "traverse" => "--x",
            _ => bail!("unknown access {access:?}"),
        };
        let entry = |had: &str| format!("u:{}:{}", account.name, if had.is_empty() { permissions.into() } else { union_permissions(had, permissions) });
        if access == "traverse" {
            let had = prior.files.iter().find(|f| f.path == path).map_or("", |f| &f.access);
            return change_acl(&["-m", &entry(had)], &[path.into()]);
        }
        let (mut all, mut folders) = (vec![PathBuf::from(path)], vec![PathBuf::from(path)]);
        walk_any(path.as_ref(), &mut |path, info| {
            if !info.is_symlink() {
                all.push(path.to_owned());
            }
            if info.is_dir() {
                folders.push(path.to_owned());
            }
            Ok(())
        })?;
        change_acl(&["-m", &entry("")], &all)?;
        // Default ACLs make new files and folders inherit the grant; they only exist on folders.
        change_acl(&["-d", "-m", &entry("")], &folders)?;
        for file in &prior.files {
            if !in_place(&real(file))? {
                continue; // deleted or replaced since
            }
            // Never take away access the account already had.
            if !file.access.is_empty() {
                change_acl(&["-m", &entry(&file.access)], &[real(file)])?;
            }
            if !file.default.is_empty() {
                change_acl(&["-d", "-m", &entry(&file.default)], &[real(file)])?;
            }
        }
        Ok(())
    }

    /// Removes the account's entries, puts back its original entries and
    /// masks, and drops masks or default ACLs that only the grant had created.
    fn restore_acl(&self, path: &str, account: &Account, prior: &AclSnapshot) -> Result<()> {
        if !in_place(path.as_ref())? {
            return Ok(()); // deleted, or moved with a link left behind
        }
        let who = format!("u:{}", account.name);
        if prior.recursive {
            setfacl(&["-R", "-P", "-x", &who, "--", path])?;
            let mut folders = vec![PathBuf::from(path)];
            walk_any(path.as_ref(), &mut |path, info| {
                if info.is_dir() {
                    folders.push(path.to_owned());
                }
                Ok(())
            })?;
            change_acl(&["-d", "-x", &who], &folders)?;
        } else {
            setfacl(&["-x", &who, "--", path])?;
        }
        let mut before = BTreeMap::new();
        for file in &prior.files {
            before.insert(real(file), file);
            if !in_place(&real(file))? {
                continue; // deleted or replaced since
            }
            let put = |default: bool, who: &str, access: &str| match access {
                "" => Ok(()),
                _ if default => change_acl(&["-d", "-m", &format!("{who}:{access}")], &[real(file)]),
                _ => change_acl(&["-m", &format!("{who}:{access}")], &[real(file)]),
            };
            join_errors([put(false, &who, &file.access), put(true, &who, &file.default), put(false, "m:", &file.mask), put(true, "m:", &file.default_mask)])?;
        }
        // Drop a mask or default ACL the grant created and nothing uses any more.
        let nothing = AclRecord::default();
        let (mut masks, mut defaults) = (vec![], vec![]);
        for file in parse_acls(&getfacl(path, prior.recursive)?, &account.name) {
            let (now, was) = (&file.record, *before.get(&real(&file.record)).unwrap_or(&&nothing));
            if !now.mask.is_empty() && was.mask.is_empty() && !file.named {
                masks.push(real(now));
            }
            if now.has_default && !was.has_default && !file.named_default {
                defaults.push(real(now));
            }
        }
        change_acl(&["-x", "m::"], &masks)?;
        change_acl(&["-k"], &defaults)
    }

    fn can_access(&self, cancel: &CancellationToken, account: &Account, path: &str, mode: &str) -> bool {
        can_access(cancel, account, path, mode)
    }

    fn docker(&self) -> DockerInfo {
        let rootful = exists("/var/run/docker.sock") && group_named("docker").is_some();
        let rootless = exists(ROOTLESS_TOOL);
        let mut info = DockerInfo { installed: look_path("docker").is_ok(), mode: "none".into(), rootless, supported: rootful, ..DockerInfo::default() };
        if rootful {
            info.mode = "rootful".into();
            info.grant =
                "Adds the runner user to the docker group. Docker's socket runs as root, so jobs gain administrator-equivalent control of this machine".into();
        } else if rootless {
            info.mode = "rootless".into();
            info.reason = "Only rootless Docker is installed".into();
        } else {
            info.reason = "Docker Engine is not installed or its socket and docker group are missing".into();
        }
        if !rootless {
            info.rootless_reason = ROOTLESS_REASON.replacen('r', "R", 1);
        }
        info
    }

    fn docker_group(&self, account: &Account, add: bool) -> Result<bool> {
        let gid = group_named("docker").context("the docker group does not exist")?;
        let member = self.lookup_user(&account.name)?.is_some_and(|a| a.groups.iter().any(|g| g.to_string() == gid));
        if member == add {
            return Ok(false);
        }
        if add {
            system("/usr/sbin/usermod", &["-aG", "docker", &account.name])?;
        } else {
            system("/usr/bin/gpasswd", &["-d", &account.name, "docker"])?;
        }
        Ok(true)
    }

    /// Runs Docker's own setup tool as the runner user, after giving the user
    /// a subordinate ID range and lingering user services.
    fn enable_rootless(&self, cancel: &CancellationToken, account: &Account, done: &mut RootlessState) -> Result<()> {
        let name = &account.name;
        if !exists(ROOTLESS_TOOL) {
            bail!(ROOTLESS_REASON);
        }
        if !has_subids(account) {
            let start = free_subids()?;
            let range = format!("{start}-{}", start + SUBID_BLOCK - 1);
            tool(cancel, "/usr/sbin/usermod", &["--add-subuids", &range, "--add-subgids", &range, name])?;
            done.subids = range;
        }
        // Before linger starts the user's systemd, so its bus and Docker start with these folders.
        pin_user_dirs(cancel, account).with_context(|| format!("could not configure rootless Docker for {name}"))?;
        if !tool(cancel, "/usr/bin/loginctl", &["show-user", name, "-p", "Linger"]).is_ok_and(|o| o.contains("Linger=yes")) {
            tool(cancel, "/usr/bin/loginctl", &["enable-linger", name])?;
            done.linger = true;
        }
        let bus = format!("/run/user/{}/bus", account.uid);
        for _ in 0..60 {
            if exists(&bus) {
                break;
            }
            task::pause(cancel, Duration::from_millis(500))?;
        }
        if std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns").is_ok_and(|v| v.trim() == "1") {
            rootlesskit_profile(cancel)?;
        }
        let run = |program: &str, args: &[&str]| run_as(cancel, account, &account.home, &user_bus(account), program, args);
        // Already set up for another runner of this user: leave its daemon, and the jobs using it, alone.
        if exists(&docker_unit(account)) {
            run("/bin/sh", &["-c", "systemctl --user daemon-reload && systemctl --user start docker.service"])
                .map_err(|e| anyhow!("could not start rootless Docker for {name}: {}", e.brief(4)))?;
        } else {
            // A user manager that was already running reads the pinned folders only after a reload.
            run(SYSTEMCTL, &["--user", "daemon-reload"]).map_err(|e| anyhow!("could not reload the user services of {name}: {}", e.brief(4)))?;
            run(ROOTLESS_TOOL, &["install"]).map_err(|e| anyhow!("Docker's rootless setup failed: {}", e.brief(6)))?;
        }
        let mut last = None;
        for _ in 0..30 {
            match run_as(cancel, account, "/", &[rootless_host(account)], "/usr/bin/docker", &["info", "--format", "{{.SecurityOptions}}"]) {
                Ok(_) => return Ok(()),
                Err(e) => last = Some(e),
            }
            task::pause(cancel, Duration::from_secs(1))?;
        }
        bail!("rootless Docker did not start for {name}: {}", last.map_or_else(String::new, |e| e.brief(4)))
    }

    /// Stops the user's Docker daemon and deletes its data as that user, then
    /// undoes what enable_rootless changed. Each part is skipped once done, so
    /// a removal retried after a failure finishes.
    fn disable_rootless(&self, cancel: &CancellationToken, account: &Account, undo: &RootlessState) -> Result<()> {
        let name = &account.name;
        let run = |env: &[String], program: &str, args: &[&str]| run_as(cancel, account, &account.home, env, program, args);
        let bus = user_bus(account);
        let mut results: Vec<Result<()>> = vec![];
        if exists(ROOTLESS_TOOL) && exists(&docker_unit(account)) {
            results.push(run(&bus, ROOTLESS_TOOL, &["uninstall"]).map(drop).map_err(|e| anyhow!("Docker's rootless uninstall failed: {}", e.brief(4))));
        }
        for drop_in in PINNED_UNITS.map(|u| user_drop_in(account, u)).iter().filter(|d| exists(d)) {
            results.push(run(&[], "/bin/rm", &["-f", "--", drop_in]).map(drop).map_err(|e| anyhow!("could not delete {drop_in}: {}", e.brief(4))));
        }
        let data = join(&account.home, ".local/share/docker");
        if exists(&data) && exists("/usr/bin/rootlesskit") {
            // Image layers belong to subordinate IDs; rootlesskit maps them back so the user can delete them.
            let deleted = run(&bus, "/usr/bin/rootlesskit", &["rm", "-rf", &data]);
            results.push(deleted.map(drop).map_err(|e| anyhow!("could not delete the rootless Docker data: {}", e.brief(2))));
        }
        if undo.linger {
            results.push(tool(cancel, "/usr/bin/loginctl", &["disable-linger", name]).map(drop).map_err(Into::into));
        }
        // No runner of this user is left, so its remaining user services can go;
        // usermod refuses to change the ID ranges of a user who still has processes.
        let _ = tool(cancel, "/usr/bin/loginctl", &["terminate-user", name]);
        for _ in 0..20 {
            // SIGKILL is not instant: wait until the user has no process left.
            kill_processes(account);
            if system("/usr/bin/pgrep", &refs(&processes_of(account))).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        if !undo.subids.is_empty() {
            let deleted = tool(cancel, "/usr/sbin/usermod", &["--del-subuids", &undo.subids, "--del-subgids", &undo.subids, name]);
            results.push(deleted.map(drop).map_err(Into::into));
        }
        if managed_file(APPARMOR_FILE) && !rootless_in_use(account) {
            results.push(remove_profile(cancel));
        }
        join_errors(results)
    }

    /// Keeps the manager's group equal to the restricted runner users and
    /// tells sshd to refuse that group, which also blocks SFTP.
    fn restrict_logins(&self, cancel: &CancellationToken, users: &[String]) -> Result<()> {
        let group = group_named(LOGIN_GROUP).is_some();
        if users.is_empty() {
            let mut results = vec![];
            if managed_file(SSH_DROP_IN) {
                results.push(fs_err::remove_file(SSH_DROP_IN).map_err(Into::into));
                results.push(reload_ssh(cancel));
            }
            if group {
                results.push(tool(cancel, "/usr/sbin/groupdel", &[LOGIN_GROUP]).map(drop).map_err(Into::into));
            }
            return join_errors(results);
        }
        if !group {
            tool(cancel, "/usr/sbin/groupadd", &["--system", LOGIN_GROUP])?;
        }
        tool(cancel, "/usr/bin/gpasswd", &["-M", &users.join(","), LOGIN_GROUP])?;
        if !exists("/usr/sbin/sshd") {
            return Ok(()); // no SSH server: nothing accepts SSH or SFTP logins
        }
        if !exists(&dir(SSH_DROP_IN)) {
            bail!(
                "this SSH server has no sshd_config.d folder, so the manager cannot add its policy; deny the runner users in sshd_config yourself or choose the standard profile"
            );
        }
        let want = format!("{MANAGED_MARKER}DenyGroups {LOGIN_GROUP}\n");
        match std::fs::read_to_string(SSH_DROP_IN) {
            Ok(have) if have == want => return Ok(()),
            Ok(have) if !have.starts_with(MANAGED_MARKER) => bail!("{SSH_DROP_IN} exists and was not written by this app; nothing was changed"),
            _ => write(SSH_DROP_IN, &want)?,
        }
        if let Err(e) = sshd(cancel, &["-t"]) {
            let _ = std::fs::remove_file(SSH_DROP_IN);
            bail!("the SSH server rejected the login policy, so it was removed again: {}", e.brief(3));
        }
        reload_ssh(cancel)
    }

    /// Loads an nftables table that lets these users reach only DNS, HTTP and
    /// HTTPS, or only the proxy on this computer, and a boot service that loads it again before runners start.
    fn restrict_outbound(&self, cancel: &CancellationToken, users: &BTreeMap<i64, Option<Vec<String>>>, program: &[String]) -> Result<()> {
        let unit = unit_path(OUTBOUND_UNIT);
        let systemctl = |args: &[&str]| tool(cancel, SYSTEMCTL, args).map(drop).map_err(anyhow::Error::from);
        if users.is_empty() {
            stop_filter(cancel)?;
            if !exists(&unit) {
                return Ok(());
            }
            let _ = systemctl(&["disable", "--now", OUTBOUND_UNIT]);
            let _ = tool(cancel, "/usr/sbin/nft", &["delete", "table", "inet", NFT_TABLE]);
            let results = [&unit, OUTBOUND_RULES].map(|f| Ok(unless_missing(fs_err::remove_file(f))?));
            let _ = std::fs::remove_dir(dir(OUTBOUND_RULES));
            return join_errors(results.into_iter().chain([systemctl(&["daemon-reload"])]));
        }
        if !exists("/usr/sbin/nft") {
            bail!("limiting outbound traffic needs nftables; install the nftables package");
        }
        fs_err::create_dir_all(dir(OUTBOUND_RULES))?;
        let sites: Rules = users.iter().filter_map(|(uid, sites)| Some((*uid, sites.clone()?))).collect();
        if !sites.is_empty() {
            start_filter(cancel, &sites, program)?;
        }
        // The first two lines replace the table atomically when the file is loaded.
        let ids = |users: Vec<&i64>| users.into_iter().flat_map(|uid| ids_of(*uid)).collect::<Vec<_>>();
        write(OUTBOUND_RULES, &outbound_rules(&ids(users.keys().collect()), &ids(sites.keys().collect())))?;
        write(
            &unit,
            &format!(
                "{MANAGED_MARKER}[Unit]\nDescription=Outbound limits for GitHub runner users\nBefore=network-pre.target\nWants=network-pre.target\n\n\
                 [Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/usr/sbin/nft -f {OUTBOUND_RULES}\nExecStop=/usr/sbin/nft delete table inet {NFT_TABLE}\n\n\
                 [Install]\nWantedBy=multi-user.target\n"
            ),
        )?;
        // Runner units require this one, so restarting it would restart every
        // runner and cancel their jobs: start it if needed, then swap the table.
        for args in [&["daemon-reload"][..], &["enable", OUTBOUND_UNIT], &["start", OUTBOUND_UNIT]] {
            systemctl(args)?;
        }
        tool(cancel, "/usr/sbin/nft", &["-f", OUTBOUND_RULES])?;
        if sites.is_empty() { stop_filter(cancel) } else { Ok(()) }
    }

    /// Limits each user's slice, which holds its containers and, by its unit, the runner service.
    fn limit_users(&self, cancel: &CancellationToken, limits: &BTreeMap<i64, (i64, i64)>) -> Result<()> {
        let systemctl = |args: &[&str]| tool(cancel, SYSTEMCTL, args).map(drop).map_err(anyhow::Error::from);
        let folder = |uid: &i64| format!("/etc/systemd/system/user-{uid}.slice.d");
        let mut changed = vec![];
        for uid in slices_with_limits()?.iter().filter(|uid| !limits.contains_key(uid)) {
            unless_missing(fs_err::remove_file(join(&folder(uid), SLICE_LIMITS)))?;
            let _ = std::fs::remove_dir(folder(uid)); // stays if someone else has a file there
            changed.push((*uid, (0, 0)));
        }
        for (uid, limit) in limits {
            let (file, text) = (join(&folder(uid), SLICE_LIMITS), format!("{MANAGED_MARKER}[Slice]\n{}", limit_settings(*limit)));
            if std::fs::read_to_string(&file).is_ok_and(|now| now == text) {
                continue;
            }
            fs_err::create_dir_all(folder(uid))?;
            write(&file, &text)?;
            changed.push((*uid, *limit));
        }
        if changed.is_empty() {
            return Ok(());
        }
        systemctl(&["daemon-reload"])?;
        // A slice in use takes a new limit only this way.
        join_errors(changed.iter().map(|(uid, (cpu, memory))| {
            let slice = format!("user-{uid}.slice");
            let cpu = if *cpu == 0 { "CPUQuota=".into() } else { format!("CPUQuota={cpu}%") };
            let memory = if *memory == 0 { "MemoryMax=infinity".into() } else { format!("MemoryMax={memory}M") };
            systemctl(&["set-property", "--runtime", &slice, &cpu, &memory])
        }))
    }

    /// Checks each isolation control against the live system, as the service
    /// would see it.
    fn controls(&self, cancel: &CancellationToken, record: &Record, account: &Account) -> Vec<Isolation> {
        let (request, user) = (&record.request, &account.name);
        let control = |name: &str, enforced: bool, detail: String| Isolation { name: name.into(), available: true, enforced, detail };
        let problems = self.user_problems(cancel, account);
        let login = if problems.is_empty() { "No login shell and no usable password".into() } else { problems.join("; ") };
        let mut controls = vec![control("Interactive login", problems.is_empty(), login)];
        if !request.is_restricted() {
            return controls;
        }
        let (mut refused, mut detail) = (true, "No SSH server is installed".to_owned());
        if exists("/usr/sbin/sshd") {
            let settings = sshd(cancel, &["-T", "-C", &format!("user={user},host=localhost,addr=127.0.0.1")]);
            let member = group_named(LOGIN_GROUP).is_some_and(|gid| {
                lookup_account(user, &[]).ok().flatten().is_some_and(|a| a.groups.iter().any(|g| g.to_string() == gid))
            });
            refused = member && settings.is_ok_and(|s| denies_login_group(&s));
            detail = if refused {
                format!("sshd refuses members of {LOGIN_GROUP}, checked with sshd -T")
            } else {
                format!("sshd does not refuse {user} (sshd -T shows no matching DenyGroups)")
            };
        }
        controls.push(control("SSH and SFTP login", refused, detail));
        let shown = tool(cancel, SYSTEMCTL, &["show", &service_name(&request.name), "-p", "NoNewPrivileges,ProtectSystem,ProtectHome,PrivateTmp"]);
        let sandboxed = shown.is_ok_and(|s| ["NoNewPrivileges=yes", "ProtectSystem=strict", "ProtectHome=tmpfs"].iter().all(|p| s.contains(p)));
        let detail = if sandboxed {
            "Read-only system, private /tmp, other homes hidden, no privilege gain"
        } else {
            "the service unit is missing its sandbox settings; repair the runner"
        };
        controls.push(control("Service sandbox", sandboxed, detail.into()));
        let problems = sandbox_problems(cancel, record, account);
        controls.push(control(
            "Effective access as the service",
            problems.is_none(),
            problems.unwrap_or_else(|| {
                "Checked inside the service sandbox: workspace and granted folders work, your home and the manager's state are hidden, sudo is refused".into()
            }),
        ));
        if request.outbound == OUTBOUND_WEB {
            let table = tool(cancel, "/usr/sbin/nft", &["-n", "list", "table", "inet", NFT_TABLE]);
            let loaded = table.is_ok_and(|t| outbound_covers(&t, account.uid));
            let detail =
                if loaded { format!("Only DNS, HTTP and HTTPS leave this computer as {user}") } else { format!("the nftables rule for {user} is not loaded") };
            controls.push(control("Outbound network", loaded, detail));
        }
        if request.sites().is_some() {
            let table = tool(cancel, "/usr/sbin/nft", &["-n", "list", "table", "inet", NFT_TABLE]);
            let loaded = table.is_ok_and(|t| outbound_covers(&t, account.uid));
            let running = tool(cancel, SYSTEMCTL, &["is-active", FILTER_UNIT]).is_ok();
            let detail = match (loaded, running) {
                (true, true) => format!("{user} reaches only GitHub and the websites listed"),
                (true, false) => format!("{FILTER_UNIT} is not running, so {user} reaches no website at all"),
                _ => format!("the nftables rule for {user} is not loaded"),
            };
            controls.push(control("Outbound network", loaded && running, detail));
        }
        controls
    }

    /// Names the missing runtime libraries by their package family;
    /// install_dependencies resolves them to this release's apt packages.
    fn missing_dependencies(&self, request: Option<&Request>) -> Result<Vec<String>> {
        let cache = system("/sbin/ldconfig", &["-p"]).map_err(|_| anyhow!("could not read the shared library cache"))?;
        let libraries: Vec<_> = LIBRARIES.iter().filter(|l| !cache.contains(l.file)).collect();
        let mut missing: Vec<&str> = libraries.iter().map(|l| l.packages[0]).collect();
        let mut need = |have: bool, package: &'static str| {
            if !have {
                missing.push(package);
            }
        };
        need(exists("/usr/bin/setfacl"), "acl");
        if let Some(request) = request {
            need(request.outbound.is_empty() || exists("/usr/sbin/nft"), "nftables");
            if request.rootless() {
                need(exists("/usr/bin/newuidmap"), "uidmap");
                need(exists("/usr/bin/slirp4netns") || exists("/usr/bin/pasta"), "slirp4netns");
                need(exists("/usr/lib/systemd/user/dbus.socket"), "dbus-user-session");
                need(!exists("/usr/bin/dockerd") || exists(ROOTLESS_TOOL), "docker-ce-rootless-extras");
            }
        }
        missing.sort_unstable();
        if !missing.is_empty() && !exists("/usr/bin/apt-get") {
            let libraries: Vec<_> = libraries.iter().map(|l| l.file).collect();
            bail!(dependency_advice(&missing, &libraries, exists("/etc/fedora-release")));
        }
        Ok(missing.into_iter().map(str::to_owned).collect())
    }

    fn install_dependencies(&self, cancel: &CancellationToken, packages: &[String]) -> Result<()> {
        const APT: &str = "/usr/bin/apt-get";
        tool(cancel, APT, &["-o", "DPkg::Lock::Timeout=120", "update"])?;
        let packages = packages.iter().map(|p| apt_package(cancel, p)).collect::<Result<Vec<_>>>()?;
        let mut install = Command::new(APT);
        install.args(["-o", "DPkg::Lock::Timeout=120", "install", "-y", "--no-install-recommends", "--"]).args(packages);
        install.env_clear().env("PATH", SAFE_PATH).env("LANG", "C").env("DEBIAN_FRONTEND", "noninteractive");
        capture(install, cancel, None).map(drop).map_err(|e| anyhow!("apt-get install failed: {}", e.brief(4)))
    }

    fn stage(&self, cancel: &CancellationToken, dir: &str, asset: &Asset) -> Result<()> {
        stage_into(cancel, dir, asset)
    }

    fn run_as(&self, cancel: &CancellationToken, account: &Account, dir: &str, env: &[String], program: &str, args: &[&str]) -> Result<String, Failed> {
        run_as(cancel, account, dir, env, program, args)
    }

    fn schedule_maintenance(&self, command: Option<&[String]>) -> Result<()> {
        let [service, timer] = ["service", "timer"].map(|kind| format!("/etc/systemd/system/{MAINTENANCE_UNIT}.{kind}"));
        let timer_name = format!("{MAINTENANCE_UNIT}.timer");
        let Some(command) = command else {
            if !exists(&timer) {
                return Ok(());
            }
            let stopped = system(SYSTEMCTL, &["disable", "--now", &timer_name]).map(drop).map_err(anyhow::Error::from);
            let gone = [&service, &timer].map(|f| Ok(unless_missing(fs_err::remove_file(f))?));
            return join_errors([stopped].into_iter().chain(gone).chain([system(SYSTEMCTL, &["daemon-reload"]).map(drop).map_err(Into::into)]));
        };
        write(&service, &format!("{MANAGED_MARKER}[Unit]\nDescription=Scheduled cleaning and backups of GitHub runners\n\n[Service]\nType=oneshot\nExecStart={}\n", command.join(" ")))?;
        write(
            &timer,
            &format!("{MANAGED_MARKER}[Unit]\nDescription=Hourly care of GitHub runners\n\n[Timer]\nOnCalendar=hourly\nRandomizedDelaySec=10min\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n"),
        )?;
        system(SYSTEMCTL, &["daemon-reload"])?;
        system(SYSTEMCTL, &["enable", "--now", &timer_name])?;
        Ok(())
    }

    /// Writes the same unit upstream svc.sh writes, under this manager's own
    /// name, then enables and starts it.
    fn install_service(&self, record: &Record, account: &Account) -> Result<()> {
        let script = copy_runsvc(record, account)?;
        let name = service_name(&record.request.name);
        write(&unit_path(&name), &service_unit(record, account, &script)?)?;
        system(SYSTEMCTL, &["daemon-reload"])?;
        system(SYSTEMCTL, &[if record.request.start_at_boot { "enable" } else { "disable" }, &name])?;
        system(SYSTEMCTL, &["restart", &name])?; // one that runs keeps its old settings until then
        Ok(())
    }

    fn remove_service(&self, name: &str) -> Result<()> {
        if !exists(&unit_path(name)) {
            return Ok(());
        }
        let _ = system(SYSTEMCTL, &["disable", "--now", name]);
        fs_err::remove_file(unit_path(name))?;
        system(SYSTEMCTL, &["daemon-reload"])?;
        Ok(())
    }

    fn control_service(&self, name: &str, action: &str) -> Result<()> {
        if !exists(&unit_path(name)) {
            bail!("the runner service is not installed; use repair");
        }
        system(SYSTEMCTL, &[action, name])?;
        Ok(())
    }

    fn service_state(&self, name: &str) -> Result<ServiceState> {
        let state = system(SYSTEMCTL, &["show", name, "-p", "LoadState,ActiveState,UnitFileState"]).map_err(|_| anyhow!("systemd is not available"))?;
        Ok(ServiceState {
            installed: !state.contains("LoadState=not-found"),
            running: state.contains("ActiveState=active"),
            start_at_boot: state.contains("UnitFileState=enabled"),
            busy: false,
        })
    }

    fn busy(&self, record: &Record, account: &Account) -> Result<bool> {
        busy(record, account)
    }

    fn logs(&self, record: &Record, lines: usize) -> Result<String> {
        let mut journal = Command::new("/usr/bin/journalctl");
        journal.args(["--no-pager", "-o", "short-iso", "-n", &lines.to_string(), "-u", &service_name(&record.request.name)]);
        journal.env_clear().env("PATH", SAFE_PATH).env("LANG", "C");
        let text = capture(journal, &CancellationToken::new(), Some(Duration::from_secs(20)))?;
        Ok(text + &diagnostics(record, lines))
    }
}

/// Picks a system user ID. useradd starts at 999, which database images also
/// use for their own user: jobs would then share an ID with those containers
/// and could signal their processes and read their files.
pub(in crate::runners) fn unused_uid() -> Result<u32> {
    // Each of these fails when it finds nothing.
    let free = |id: &str| {
        system("/usr/bin/getent", &["passwd", id]).is_err() && system("/usr/bin/getent", &["group", id]).is_err() && system("/usr/bin/pgrep", &["-u", id]).is_err()
    };
    (500..=899).rev().find(|uid| free(&uid.to_string())).context("no user ID from 500 to 899 is free for the runner user")
}

/// Makes pgrep and pkill match a user's processes, but not those of containers
/// whose user has the same ID.
pub(in crate::runners) fn processes_of(account: &Account) -> [String; 6] {
    ["-u".into(), account.uid.to_string(), "--ns".into(), std::process::id().to_string(), "--nslist".into(), "pid".into()]
}

fn refs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

fn kill_processes(account: &Account) {
    let of = processes_of(account);
    let _ = system("/usr/bin/pkill", &[&["-KILL"], refs(&of).as_slice()].concat());
}

// Folder access.

fn setfacl(args: &[&str]) -> Result<()> {
    system("/usr/bin/setfacl", args)?;
    Ok(())
}

/// The path of a record, whatever its bytes.
fn real(file: &AclRecord) -> PathBuf {
    if file.raw.is_empty() { (&file.path).into() } else { std::ffi::OsString::from_vec(file.raw.clone()).into() }
}

/// Whether the path, recorded without links, still leads to a file by itself.
fn in_place(path: &Path) -> io::Result<bool> {
    match fs_err::canonicalize(path) {
        Ok(now) => Ok(now == path),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) || e.raw_os_error() == Some(libc::ELOOP) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Changes ACL entries through open handles: whoever owns one of the folders can
/// put a link in a path at any time, and root would follow it elsewhere.
fn change_acl(change: &[&str], paths: &[PathBuf]) -> Result<()> {
    for paths in paths.chunks(256) {
        let mut open = vec![];
        for path in paths {
            match open_exactly(path) {
                Ok(file) => open.push(file),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {} // deleted meanwhile
                Err(e) => return Err(e).with_context(|| format!("could not open {}", path.display())),
            }
        }
        let names: Vec<_> = open.iter().map(|file| format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd())).collect();
        if !names.is_empty() {
            let args: Vec<_> = change.iter().copied().chain(["--"]).chain(names.iter().map(String::as_str)).collect();
            setfacl(&args).with_context(|| format!("could not change the permissions of {} and what follows it", paths[0].display()))?;
        }
    }
    Ok(())
}

/// Opens a file or folder for its permissions only, refusing a link anywhere
/// in the path.
fn open_exactly(path: &Path) -> io::Result<OwnedFd> {
    use rustix::fs::{FileType, Mode, OFlags, fstat, open, openat};
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut file = open("/", flags | OFlags::DIRECTORY, Mode::empty())?;
    let mut parts = path.components().filter(|part| matches!(part, Component::Normal(_))).peekable();
    while let Some(part) = parts.next() {
        let kind = if parts.peek().is_some() { OFlags::DIRECTORY } else { OFlags::empty() };
        file = openat(&file, part.as_os_str(), flags | kind, Mode::empty())?;
    }
    if FileType::from_raw_mode(fstat(&file)?.st_mode) == FileType::Symlink {
        return Err(io::Error::other("it is a link"));
    }
    Ok(file)
}

/// Reads ACLs without following links (-P) and with absolute paths.
fn getfacl(path: &str, recursive: bool) -> Result<Vec<u8>> {
    let args = ["-p", "-P", "-R", "--", path];
    let args = if recursive { args.to_vec() } else { args.into_iter().filter(|a| *a != "-R").collect() };
    let read = Command::new("/usr/bin/getfacl").args(args).env_clear().env("PATH", SAFE_PATH).env("LANG", "C").stdin(Stdio::null()).output()?;
    if !read.status.success() {
        bail!("getfacl: {}: {}", read.status, String::from_utf8_lossy(&read.stderr).trim());
    }
    Ok(read.stdout)
}

/// One file's state for one account.
#[derive(Debug, Default)]
pub(in crate::runners) struct AclFile {
    pub record: AclRecord,
    /// Entries for other users or groups exist.
    pub named: bool,
    pub named_default: bool,
    /// An entry its mask limits.
    pub conflict: Option<String>,
}

/// Reads getfacl output.
pub(in crate::runners) fn parse_acls(text: &[u8], account: &str) -> Vec<AclFile> {
    let own = format!("user:{account}:");
    // Names may hold any bytes; line ends in them are escaped.
    let mut files: Vec<AclFile> = vec![];
    for line in text.split(|byte| *byte == b'\n') {
        if let Some(path) = line.strip_prefix(b"# file: ") {
            let raw = unescape(path);
            let path = String::from_utf8_lossy(&raw).into_owned();
            let raw = if path.as_bytes() == raw { vec![] } else { raw };
            files.push(AclFile { record: AclRecord { path, raw, ..AclRecord::default() }, ..AclFile::default() });
            continue;
        }
        let (Some(file), Ok(line)) = (files.last_mut(), str::from_utf8(line)) else { continue };
        let (entry, comment) = line.split_once('\t').unwrap_or((line, ""));
        if line.starts_with('#') || entry.is_empty() {
            continue;
        }
        let (default, access) = entry.strip_prefix("default:").map_or((false, entry), |e| (true, e));
        file.record.has_default |= default;
        if let Some(mask) = access.strip_prefix("mask::") {
            *(if default { &mut file.record.default_mask } else { &mut file.record.mask }) = mask.into();
        } else if let Some(permissions) = access.strip_prefix(&own) {
            *(if default { &mut file.record.default } else { &mut file.record.access }) = permissions.into();
        } else {
            let parts: Vec<_> = access.split(':').collect();
            if matches!(parts[..], ["user" | "group", name, _] if !name.is_empty()) {
                *(if default { &mut file.named_default } else { &mut file.named }) = true;
            }
            if comment.contains("#effective:") {
                file.conflict = Some(entry.into());
            }
        }
    }
    files
}

/// Undoes getfacl's octal escapes such as \040.
fn unescape(path: &[u8]) -> Vec<u8> {
    let (mut plain, mut i) = (vec![], 0);
    while i < path.len() {
        let digits = (path[i] == b'\\').then(|| path.get(i + 1..i + 4)).flatten().and_then(|digits| str::from_utf8(digits).ok());
        let code = digits.and_then(|digits| u8::from_str_radix(digits, 8).ok());
        plain.push(code.unwrap_or(path[i]));
        i += if code.is_some() { 4 } else { 1 };
    }
    plain
}

// Rootless Docker.

fn user_bus(account: &Account) -> [String; 2] {
    let run = format!("/run/user/{}", account.uid);
    [format!("XDG_RUNTIME_DIR={run}"), format!("DBUS_SESSION_BUS_ADDRESS=unix:path={run}/bus")]
}

fn rootless_host(account: &Account) -> String {
    format!("DOCKER_HOST=unix:///run/user/{}/docker.sock", account.uid)
}

fn docker_unit(account: &Account) -> String {
    join(&account.home, ".config/systemd/user/docker.service")
}

/// The user services that must use the user's own folders: Docker, and the
/// session bus runc reaches it through (dbus-daemon, or dbus-broker, which
/// Ubuntu's dbus updates install and which exits when its runtime folder
/// belongs to someone else).
const PINNED_UNITS: [&str; 3] = ["docker.service", "dbus.service", "dbus-broker.service"];

fn user_drop_in(account: &Account, unit: &str) -> String {
    join(&account.home, &format!(".config/systemd/user/{unit}.d/github-runner-manager.conf"))
}

/// Makes the user's Docker daemon and session bus use only this user's
/// folders. systemd gives user services the XDG variables a host sets for
/// everyone in /etc/environment; GitHub's images point them at their own user,
/// whose daemon.json and runtime folder the runner's services would then use.
/// Written as the user, in the user's home.
fn pin_user_dirs(cancel: &CancellationToken, account: &Account) -> Result<()> {
    if account.home.contains(['"', '\\', '\n']) {
        bail!("the home folder {:?} cannot be written into a systemd unit", account.home);
    }
    let home = account.home.replace('%', "%%");
    let unit = format!(
        "[Service]\nEnvironment=\"XDG_RUNTIME_DIR=/run/user/{}\" \"XDG_CONFIG_HOME={home}/.config\" \"XDG_DATA_HOME={home}/.local/share\" \"XDG_CACHE_HOME={home}/.cache\" \"XDG_STATE_HOME={home}/.local/state\"\n",
        account.uid
    );
    for name in PINNED_UNITS {
        let script = r#"umask 077 && mkdir -p "$(dirname "$1")" && printf '%s' "$2" > "$1""#;
        run_as(cancel, account, &account.home, &[], "/bin/sh", &["-c", script, "sh", &user_drop_in(account, name), &unit]).map_err(|e| anyhow!(e.brief(4)))?;
    }
    Ok(())
}

/// Whether another managed account still runs rootless Docker.
fn rootless_in_use(except: &Account) -> bool {
    files(&join(&base(), "home"), "", "").iter().any(|home| *home != except.home && exists(&join(home, ".config/systemd/user/docker.service")))
}

fn remove_profile(cancel: &CancellationToken) -> Result<()> {
    let _ = tool(cancel, "/usr/sbin/apparmor_parser", &["-R", APPARMOR_FILE]);
    Ok(fs_err::remove_file(APPARMOR_FILE)?)
}

/// Lets rootlesskit create user namespaces where Ubuntu 23.10+ allows that
/// only to profiled programs. Ubuntu 24.04+ ships its own profile; a second
/// one for the same path conflicts, and the kernel then denies the namespace,
/// so ours is added only when no other exists.
fn rootlesskit_profile(cancel: &CancellationToken) -> Result<()> {
    if other_rootlesskit_profile(&dir(APPARMOR_FILE), APPARMOR_FILE) {
        return if managed_file(APPARMOR_FILE) { remove_profile(cancel) } else { Ok(()) }; // left by an earlier build
    }
    if exists(APPARMOR_FILE) {
        return Ok(());
    }
    write(
        APPARMOR_FILE,
        &format!(
            "{MANAGED_MARKER}abi <abi/4.0>,\ninclude <tunables/global>\n\"/usr/bin/rootlesskit\" flags=(unconfined) {{\n  userns,\n  include if exists <local/usr.bin.rootlesskit>\n}}\n"
        ),
    )?;
    tool(cancel, "/usr/sbin/apparmor_parser", &["-r", APPARMOR_FILE])?;
    Ok(())
}

/// Whether a profile in folder, other than ours, lets rootlesskit create user
/// namespaces.
pub(in crate::runners) fn other_rootlesskit_profile(folder: &str, ours: &str) -> bool {
    let others = files(folder, "", "").into_iter().filter(|f| f != ours && std::fs::symlink_metadata(f).is_ok_and(|i| i.is_file()));
    others.filter_map(|f| std::fs::read(f).ok()).any(|data| {
        let text = String::from_utf8_lossy(&data);
        text.contains("rootlesskit") && text.contains("userns")
    })
}

fn has_subids(account: &Account) -> bool {
    ["/etc/subuid", "/etc/subgid"].iter().all(|file| {
        let ranges = std::fs::read_to_string(file).unwrap_or_default();
        ranges.lines().filter_map(|l| l.split(':').next()).any(|who| who == account.name || who == account.uid.to_string())
    })
}

/// The user and the IDs it may give its processes, which would otherwise get around its limits.
fn ids_of(uid: i64) -> Vec<String> {
    let name = super::person(&uid.to_string()).map(|person| person.name);
    let ranges = std::fs::read_to_string("/etc/subuid").unwrap_or_default();
    let own = ranges.lines().filter_map(|line| {
        let [who, start, count] = line.split(':').collect::<Vec<_>>()[..] else { return None };
        let (start, count) = (start.parse::<u64>().ok()?, count.parse::<u64>().ok()?);
        (count > 0 && (Some(who) == name.as_deref() || who == uid.to_string())).then(|| format!("{start}-{}", start.saturating_add(count - 1)))
    });
    [uid.to_string()].into_iter().chain(own).collect()
}

/// The start of an unused block above every existing range.
fn free_subids() -> Result<u64> {
    let mut end = 100_000;
    for file in ["/etc/subuid", "/etc/subgid"] {
        let ranges = match fs_err::read_to_string(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            read => read?,
        };
        for line in ranges.lines() {
            if let [_, start, count] = line.split(':').collect::<Vec<_>>()[..]
                && let (Ok(start), Ok(count)) = (start.parse::<u64>(), count.parse::<u64>())
            {
                end = end.max(start.saturating_add(count));
            }
        }
    }
    let start = end.div_ceil(SUBID_BLOCK).saturating_mul(SUBID_BLOCK);
    if start > (1 << 31) - SUBID_BLOCK {
        bail!("no free subordinate ID range");
    }
    Ok(start)
}

/// Asks the SSH server about its settings. It refuses to answer without this folder, which Ubuntu makes only when the
/// first connection since the start arrives.
fn sshd(cancel: &CancellationToken, args: &[&str]) -> Result<String, Failed> {
    let _ = std::fs::DirBuilder::new().mode(0o755).create("/run/sshd");
    tool(cancel, "/usr/sbin/sshd", args)
}

/// Reloads the SSH server: ssh.service on Debian and Ubuntu, sshd.service on
/// Fedora. systemctl fails outright when one named unit is missing, so each is
/// tried alone.
fn reload_ssh(cancel: &CancellationToken) -> Result<()> {
    let mut results = vec![];
    for unit in ["ssh.service", "sshd.service"] {
        match tool(cancel, SYSTEMCTL, &["try-reload-or-restart", unit]) {
            Ok(_) => return Ok(()),
            Err(e) if e.output.contains("not found") => {}
            Err(e) => results.push(Err(e.into())),
        }
    }
    join_errors(results)
}

/// The table; its first two lines replace the one before atomically when it is loaded. A name lookup could carry data
/// out, so users with a list of websites, whose names the proxy looks up, can't make one.
pub(in crate::runners) fn outbound_rules(users: &[String], sites: &[String]) -> String {
    let set = |ids: &[String]| format!("{{ {} }}", ids.join(", "));
    let reject = "reject with icmpx admin-prohibited";
    let (lookups, others) = if sites.is_empty() {
        Default::default()
    } else {
        let who = format!("\t\tmeta skuid {}", set(sites));
        (format!("{who} meta l4proto {{ tcp, udp }} th dport 53 {reject}\n"), format!("{who} {reject}\n"))
    };
    format!(
        "{MANAGED_MARKER}table inet {NFT_TABLE}\ndelete table inet {NFT_TABLE}\ntable inet {NFT_TABLE} {{\n\tchain output {{\n\
         \t\ttype filter hook output priority filter; policy accept;\n\t\tmeta skuid != {} accept\n{lookups}\t\toifname \"lo\" accept\n{others}\
         \t\tudp dport 53 accept\n\t\ttcp dport {{ 53, 80, 443 }} accept\n\t\t{reject}\n\t}}\n}}\n",
        set(users)
    )
}

/// Keeps the proxy running as a user that exists only for it. It reads its rules for each connection.
fn start_filter(cancel: &CancellationToken, sites: &Rules, program: &[String]) -> Result<()> {
    let systemctl = |args: &[&str]| tool(cancel, SYSTEMCTL, args).map(drop).map_err(anyhow::Error::from);
    replace_file(RULES, &serde_json::to_vec_pretty(sites)?, 0o644)?;
    let unit = format!(
        "{MANAGED_MARKER}[Unit]\nDescription=Website limits for GitHub runner users\nAfter=network-online.target\nWants=network-online.target\n\n\
         [Service]\nExecStart={}\nDynamicUser=yes\nRestart=always\nRestartSec=2\nLimitNOFILE=8192\nNoNewPrivileges=yes\nCapabilityBoundingSet=\nProtectSystem=strict\n\
         ProtectHome=yes\nPrivateTmp=yes\nPrivateDevices=yes\nProtectKernelTunables=yes\nProtectKernelModules=yes\nProtectControlGroups=yes\n\
         RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX\nSystemCallFilter=@system-service\n\n[Install]\nWantedBy=multi-user.target\n",
        program.join(" ")
    );
    write(&unit_path(FILTER_UNIT), &unit)?;
    for args in [&["daemon-reload"][..], &["enable", FILTER_UNIT], &["start", FILTER_UNIT]] {
        systemctl(args)?;
    }
    Ok(())
}

fn stop_filter(cancel: &CancellationToken) -> Result<()> {
    let unit = unit_path(FILTER_UNIT);
    if !exists(&unit) {
        return Ok(());
    }
    let _ = tool(cancel, SYSTEMCTL, &["disable", "--now", FILTER_UNIT]);
    let results = [&unit, RULES].map(|f| Ok(unless_missing(fs_err::remove_file(f))?));
    join_errors(results.into_iter().chain([tool(cancel, SYSTEMCTL, &["daemon-reload"]).map(drop).map_err(Into::into)]))
}

/// Whether the listed table filters uid; nft prints a one-element set as a
/// bare value.
pub(in crate::runners) fn outbound_covers(table: &str, uid: i64) -> bool {
    Regex::new(&format!(r"skuid != (\{{[^}}]*\b{uid}\b[^}}]*\}}|{uid}\b)")).is_ok_and(|r| r.is_match(table))
}

// The service and its sandbox.

/// Runs fixed checks with the service's own user and sandbox, passing paths as
/// arguments, never inside the script text.
fn sandbox_problems(cancel: &CancellationToken, record: &Record, account: &Account) -> Option<String> {
    const SCRIPT: &str = concat!(
        r#"fail=""; while [ $# -gt 1 ]; do m=$1; p=$2; shift 2; case $m in "#,
        r#"w) test -w "$p" || fail="$fail cannot write $p;";; r) test -r "$p" || fail="$fail cannot read $p;";; "#,
        r#"n) test -r "$p" && fail="$fail can read $p;";; esac; done; "#,
        r#"/usr/bin/sudo -n true 2>/dev/null && fail="$fail sudo works;"; printf %s "$fail""#
    );
    let settings = match sandbox(record, account) {
        Ok(settings) => settings,
        Err(e) => return Some(e.to_string()),
    };
    let mut args: Vec<String> = ["--quiet", "--wait", "--pipe", "--collect"].map(str::to_owned).to_vec();
    args.extend([format!("--uid={}", account.name), format!("--gid={}", account.gid)]);
    args.extend(settings.into_iter().flat_map(|s| ["-p".into(), s]));
    args.extend(["/bin/sh", "-c", SCRIPT, "sh"].map(str::to_owned));
    let mut check = |mode: &str, path: &str| args.extend([mode.to_owned(), path.to_owned()]);
    check("w", first_set(&record.workspace, &record.request.workspace_for()));
    check("n", &journal_dir());
    if record.request.sites().is_some() {
        LOOKUP_SERVICES.iter().for_each(|path| check("n", path));
    }
    if let Some(home) = record.owner_person().map(|o| o.home).filter(|h| !h.is_empty()) {
        check("n", &home);
    }
    for grant in &record.grants {
        match grant.access.as_str() {
            READ_WRITE => check("w", &grant.path),
            READ_ONLY => check("r", &grant.path),
            _ => {}
        }
    }
    match tool(cancel, "/usr/bin/systemd-run", &refs(&args)) {
        Ok(problems) => Some(problems.trim().to_owned()).filter(|p| !p.is_empty()),
        Err(e) => Some(format!("could not run the check inside the sandbox: {}", e.brief(2))),
    }
}

/// Where jobs could ask other users' services to look up a name for them, which can carry data out.
const LOOKUP_SERVICES: [&str; 4] = ["/run/systemd/resolve", "/run/dbus", "/run/nscd", "/run/avahi-daemon"];

/// The systemd hardening for a restricted runner. Writable: its own files,
/// workspace, home and read-and-write folders. A path systemd would read
/// differently (quotes, backslashes, % specifiers, control characters) is
/// refused: the home folder comes from the user database, not from checked
/// input.
pub(in crate::runners) fn sandbox(record: &Record, account: &Account) -> Result<Vec<String>> {
    let request = &record.request;
    if !request.is_restricted() {
        return Ok(vec![]);
    }
    let (mut writable, mut bound, mut bound_read_only, mut bad) = (vec![], vec![], vec![], vec![]);
    let install = install_dir(&request.name);
    let workspace = first_set(&record.workspace, &request.workspace_for()).to_owned();
    let own = [&install, &workspace, &account.home].map(|p| (p, true));
    let granted = record.grants.iter().filter(|g| g.access == READ_WRITE || g.access == READ_ONLY).map(|g| (&g.path, g.access == READ_WRITE));
    for (path, write) in own.into_iter().chain(granted) {
        let hidden = ["/home", "/root"].iter().any(|r| path == r || path.starts_with(&format!("{r}/")));
        if path.contains(FORBIDDEN) {
            bad.push(format!("{path:?}"));
        } else if hidden {
            (if write { &mut bound } else { &mut bound_read_only }).push(path.clone());
        } else if write {
            writable.push(path.clone());
        }
    }
    if !bad.is_empty() {
        bail!("the runner sandbox cannot name {}: rename it without quotes, backslashes, % or control characters", bad.join(", "));
    }
    // No RestrictSUIDSGID: it answers openat2 with ENOSYS, and GNU tar on Ubuntu
    // 26.04 then cannot unpack actions. NoNewPrivileges still keeps setuid files
    // from gaining anything here.
    let mut settings: Vec<String> = [
        "NoNewPrivileges=yes", "ProtectSystem=strict", "ProtectHome=tmpfs", "PrivateTmp=yes", "ProtectKernelTunables=yes", "ProtectKernelModules=yes",
        "ProtectKernelLogs=yes", "ProtectControlGroups=yes", "LockPersonality=yes",
    ]
    .map(str::to_owned)
    .to_vec();
    settings.push(format!("InaccessiblePaths={}", quote(&format!("-{}", state_dir()))));
    if request.sites().is_some() {
        settings.push(format!("InaccessiblePaths={}", LOOKUP_SERVICES.map(|p| quote(&format!("-{p}"))).join(" ")));
    }
    if request.rootless() {
        bound.push(format!("-/run/user/{}", account.uid));
    }
    for (key, paths) in [("ReadWritePaths", writable), ("BindPaths", bound), ("BindReadOnlyPaths", bound_read_only)] {
        if !paths.is_empty() {
            settings.push(format!("{key}={}", paths.iter().map(|p| quote(p)).collect::<Vec<_>>().join(" ")));
        }
    }
    Ok(settings)
}

const SLICE_LIMITS: &str = "50-github-runner-manager.conf";

fn limit_settings((cpu, memory): (i64, i64)) -> String {
    let cpu = if cpu == 0 { String::new() } else { format!("CPUQuota={cpu}%\n") };
    if memory == 0 { cpu } else { cpu + &format!("MemoryMax={memory}M\n") }
}

/// The users whose slice the manager limits.
fn slices_with_limits() -> Result<Vec<i64>> {
    let names = fs_err::read_dir("/etc/systemd/system")?.flatten().filter_map(|e| e.file_name().into_string().ok());
    let uids = names.filter_map(|name| name.strip_prefix("user-")?.strip_suffix(".slice.d")?.parse().ok());
    Ok(uids.filter(|uid: &i64| exists(&format!("/etc/systemd/system/user-{uid}.slice.d/{SLICE_LIMITS}"))).collect())
}

/// Wraps a path for a systemd list. A leading "-" stays outside. sandbox
/// already refused quotes and backslashes; escaping them is a second guard.
fn quote(path: &str) -> String {
    match path.strip_prefix('-') {
        Some(path) => format!("-{}", quote(path)),
        None => format!("\"{}\"", path.replace('\\', r"\\").replace('"', "\\\"")),
    }
}

pub(in crate::runners) fn service_unit(record: &Record, account: &Account, script: &str) -> Result<String> {
    let request = &record.request;
    let uid = account.uid;
    let (mut needs, mut env) = (String::new(), String::new());
    if !request.outbound.is_empty() {
        needs += &format!("Requires={OUTBOUND_UNIT}.service\nAfter={OUTBOUND_UNIT}.service\n"); // never run unfiltered
    }
    if request.sites().is_some() {
        needs += &format!("Wants={FILTER_UNIT}.service\nAfter={FILTER_UNIT}.service\n");
    }
    if request.rootless() {
        needs += &format!("Wants=user@{uid}.service\nAfter=user@{uid}.service\n");
        env = format!("Environment={} XDG_RUNTIME_DIR=/run/user/{uid}\n", rootless_host(account));
    }
    // A job over the memory limit is ended without taking the runner down with it.
    env += &limit_settings((request.cpu_percent, request.memory_mb));
    if request.memory_mb != 0 {
        env += "OOMPolicy=continue\n";
    }
    if request.is_limited() && request.rootless() {
        env += &format!("Slice=user-{uid}.slice\n"); // limited together with its containers
    }
    let sandbox: String = sandbox(record, account)?.iter().map(|s| format!("{s}\n")).collect();
    Ok(format!(
        "[Unit]\nDescription=GitHub Actions Runner ({name}) managed by GitHub Runner Manager\nAfter=network-online.target\nWants=network-online.target\n{needs}\n\
         [Service]\nExecStart={script}\nUser={user}\nWorkingDirectory={dir}\nKillMode=process\nKillSignal=SIGTERM\nTimeoutStopSec=5min\n{env}{sandbox}\n\
         [Install]\nWantedBy=multi-user.target\n",
        name = request.name,
        user = account.name,
        dir = install_dir(&request.name),
    ))
}

// Packages.

/// A runtime library the .NET-based runner needs, with the Debian and Ubuntu
/// packages that provide it and Fedora's. Fedora 45 moved to OpenSSL 4 while
/// the runner's .NET loads libssl.so.3.
struct Library {
    file: &'static str,
    packages: &'static [&'static str],
    fedora: &'static str,
}

const LIBRARIES: [Library; 4] = [
    Library { file: "libicuuc.so", packages: &["libicu"], fedora: "libicu" },
    Library { file: "libgssapi_krb5.so.2", packages: &["libkrb5-3"], fedora: "krb5-libs" },
    Library { file: "libz.so.1", packages: &["zlib1g"], fedora: "zlib-ng-compat" },
    Library { file: "libssl.so.3", packages: &["libssl3t64", "libssl3"], fedora: "openssl3-libs" },
];

/// Tells a non-apt system what to install: shared libraries by file name
/// (package names differ between distributions), tools by package, and on
/// Fedora the exact dnf command.
pub(in crate::runners) fn dependency_advice(missing: &[&str], libraries: &[&str], fedora: bool) -> String {
    let mut libraries: Vec<_> = LIBRARIES.iter().filter(|l| libraries.contains(&l.file)).collect();
    libraries.sort_by_key(|l| l.file);
    let mut needs: Vec<_> = libraries.iter().map(|l| l.file).collect();
    let mut dnf: Vec<_> = libraries.iter().map(|l| l.fedora).collect();
    for package in missing.iter().filter(|p| !libraries.iter().any(|l| l.packages[0] == **p)) {
        needs.push(package);
        dnf.push(match *package {
            "uidmap" => "shadow-utils",
            "dbus-user-session" => "dbus-daemon",
            other => other,
        });
    }
    let needs = needs.join(", ");
    if fedora {
        return format!("the runner needs {needs}; install them with: sudo dnf install {}", dnf.join(" "));
    }
    format!("the runner needs {needs}; install the packages that provide them with your package manager (automatic installation supports apt-based systems)")
}

/// Picks the newest available candidate; libicu has a versioned name.
fn apt_package(cancel: &CancellationToken, family: &str) -> Result<String> {
    let known = LIBRARIES.iter().find(|l| l.packages[0] == family).map_or(vec![family], |l| l.packages.to_vec());
    for candidate in known {
        let pattern = if candidate == "libicu" { "^libicu[0-9]+$".into() } else { format!("^{}$", regex::escape(candidate).replace(r"\-", "-")) };
        let found = tool(cancel, "/usr/bin/apt-cache", &["search", "--names-only", &pattern]).unwrap_or_default();
        if let Some(name) = found.lines().filter_map(|l| l.split_whitespace().next()).max() {
            return Ok(name.to_owned());
        }
    }
    bail!("no apt package provides {family}")
}
