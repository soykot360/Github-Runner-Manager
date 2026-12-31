use super::host::{Account, Host};
use super::process::{self, Failed};
use super::record::{Record, ensure_state_dir, list, load_record, lock_host, replace_file, state_dir};
use super::request::{base, first_set, is_false};
use super::{Progress, native, note};
use crate::errors::join as join_errors;
use crate::toolchain::{Artifact, Platform, Tool, compare, extract, valid_spec};
use crate::{json, platform};
use super::paths::{exists, join, make_dir, remove_all, set_mode};
use anyhow::{Context, Result, anyhow, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize, Serializer};
use std::io;
use tokio_util::sync::CancellationToken;

/// Asks the helper to change toolchains.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolRequest {
    /// install, remove, pin, update, rollback or repair.
    pub action: String,
    pub tool: String,
    /// A version or prefix; latest; lts (Node, Java).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub spec: String,
    /// None: every managed runner (administrators).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runners: Vec<String>,
    /// A writable copy per runner instead of a link to the shared store.
    #[serde(skip_serializing_if = "is_false")]
    pub copy: bool,
    /// remove: also delete the shared copy when no runner uses it.
    #[serde(skip_serializing_if = "is_false")]
    pub purge: bool,
}

/// What is installed; readable by everyone, written by the helper.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolState {
    #[serde(serialize_with = "null_if_empty")]
    pub store: Vec<StoredTool>,
    #[serde(serialize_with = "null_if_empty")]
    pub attached: Vec<AttachedTool>,
    #[serde(serialize_with = "null_if_empty")]
    pub pins: Vec<ToolPin>,
    #[serde(serialize_with = "null_if_empty")]
    pub history: Vec<ToolEvent>,
}

/// An empty list is null in the file and in the output, as in every version before 1.0.
fn null_if_empty<T: Serialize, S: Serializer>(list: &[T], to: S) -> Result<S::Ok, S::Error> {
    Some(list).filter(|l| !l.is_empty()).serialize(to)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoredTool {
    pub tool: String,
    pub version: String,
    pub arch: String,
    pub path: String,
    pub digest: String,
    pub source: String,
    pub installed: Timestamp,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AttachedTool {
    pub runner: String,
    pub tool: String,
    pub version: String,
    pub arch: String,
    /// link or copy.
    pub mode: String,
    pub verified: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPin {
    pub runner: String,
    pub tool: String,
    pub spec: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolEvent {
    pub time: Timestamp,
    pub action: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub runner: String,
    pub tool: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub to: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub actor_uid: i64,
}

const MAX_HISTORY: usize = 2000;

fn state_path() -> String {
    join(&state_dir(), "toolchains.json")
}

pub(super) fn tool_store() -> String {
    join(&base(), "toolcache")
}

/// The runner's own tool cache, where actions/setup-* look.
pub(super) fn tool_cache(record: &Record) -> String {
    join(&record.request.workspace_for(), "_tool")
}

/// Reads the toolchain state; it holds no secrets.
pub fn load_tool_state() -> Result<ToolState> {
    match fs_err::read(state_path()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(ToolState::default()),
        read => Ok(json::decode(&read?)?),
    }
}

pub(super) fn save_state(state: &mut ToolState) -> Result<()> {
    state.history.drain(..state.history.len().saturating_sub(MAX_HISTORY));
    ensure_state_dir()?;
    replace_file(&state_path(), &serde_json::to_vec_pretty(state)?, 0o644)
}

/// Drops the toolchains and pins of a runner that is gone: they would keep the
/// shared copies in use, and a new runner of that name would inherit them.
pub(super) fn forget_tools(runner: &str) -> Result<()> {
    let mut state = load_tool_state()?;
    let before = (state.attached.len(), state.pins.len());
    state.attached.retain(|t| t.runner != runner);
    state.pins.retain(|p| p.runner != runner);
    if before == (state.attached.len(), state.pins.len()) { Ok(()) } else { save_state(&mut state) }
}

/// This computer, for the toolchain catalogs.
pub fn tool_platform() -> Platform {
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let field = |name: &str| release.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.trim_matches('"').to_owned());
    let ubuntu = if field("ID").as_deref() == Some("ubuntu") { field("VERSION_ID").unwrap_or_default() } else { String::new() };
    Platform { os: platform::os().into(), arch: platform::arch().into(), ubuntu }
}

/// Runs one toolchain action. Owner 0 may act on every runner. The state comes
/// back even when some runners failed.
pub fn toolchain(cancel: &CancellationToken, host: &dyn Host, request: &ToolRequest, owner: i64, progress: Progress) -> (ToolState, Result<()>) {
    let mut state = ToolState::default();
    let result = (|| {
        let tool = Tool::lookup(&request.tool)?;
        valid_spec(&request.spec)?;
        if request.runners.is_empty() && owner != 0 {
            bail!("changing every runner's toolchains needs administrator rights or the admin role; name your runners with --runner");
        }
        let _host = lock_host(cancel)?;
        let records = targets(&request.runners, owner)?;
        state = load_tool_state()?;
        let mut run = Run { cancel, host, tool, state: &mut state, owner, progress };
        let result = match request.action.as_str() {
            "install" => run.install(request, &records),
            "update" => run.update(request, &records),
            "remove" => run.remove(request, &records),
            "rollback" => run.rollback(&records),
            "repair" => run.repair(request, &records),
            "pin" => {
                run.pin(request, &records);
                Ok(())
            }
            _ => Err(anyhow!("toolchain action must be install, update, remove, rollback, repair or pin")),
        };
        join_errors([result, save_state(&mut state)])
    })();
    (state, result)
}

/// Puts a runner's toolchains back after its work folder was made again.
pub(super) fn reattach(cancel: &CancellationToken, host: &dyn Host, record: &Record, owner: i64, progress: Progress) -> Result<()> {
    let mut state = load_tool_state()?;
    let own: Vec<_> = state.attached.iter().filter(|t| t.runner == record.request.name).cloned().collect();
    if own.is_empty() {
        return Ok(());
    }
    let mut results = vec![];
    for had in own {
        let stored = state.store.iter().find(|s| (&s.tool, &s.version, &s.arch) == (&had.tool, &had.version, &had.arch)).cloned();
        results.push((|| {
            let stored = stored.with_context(|| format!("{} {} is no longer stored", had.tool, had.version))?;
            Run { cancel, host, tool: Tool::lookup(&had.tool)?, state: &mut state, owner, progress }.attach(record, &stored, had.mode == "copy")
        })());
    }
    results.push(save_state(&mut state));
    join_errors(results)
}

fn targets(names: &[String], owner: i64) -> Result<Vec<Record>> {
    if names.is_empty() {
        return Ok(list());
    }
    let owned = |name: &String| {
        let record = load_record(name)?;
        record.check_owner(owner)?;
        Ok(record)
    };
    names.iter().map(owned).collect()
}

struct Run<'a> {
    cancel: &'a CancellationToken,
    host: &'a dyn Host,
    tool: Tool,
    state: &'a mut ToolState,
    owner: i64,
    progress: Progress<'a>,
}

impl Run<'_> {
    fn note(&self, detail: String) {
        note(self.progress, "toolchain", detail);
    }

    fn event(&mut self, action: &str, runner: &str, from: &str, to: &str, detail: String) {
        self.state.history.push(ToolEvent {
            time: Timestamp::now(),
            action: action.into(),
            runner: runner.into(),
            tool: self.tool.name().into(),
            from: from.into(),
            to: to.into(),
            detail,
            actor_uid: self.owner,
        });
    }

    fn cached(&self, record: &Record, version: &str, arch: &str) -> String {
        join(&join(&join(&tool_cache(record), self.tool.cache_name()), version), arch)
    }

    /// Downloads, verifies and unpacks an artifact into the shared, root-owned
    /// store unless it is already there.
    fn stored(&mut self, artifact: &Artifact, replace: bool) -> Result<StoredTool> {
        let name = self.tool.name();
        let same = |s: &StoredTool| s.tool == name && s.version == artifact.version && s.arch == artifact.arch;
        if let Some(stored) = self.state.store.iter().find(|s| same(s)).filter(|s| !replace && exists(&s.path)) {
            return Ok(stored.clone());
        }
        ensure_state_dir()?;
        let family = join(&tool_store(), self.tool.cache_name());
        let version = join(&family, &artifact.version);
        for folder in [&tool_store(), &family, &version] {
            make_dir(folder, 0o755)?;
            if !super::record::is_dir(folder) || !native::owned_by_admin(folder) {
                bail!("{folder} must be a folder owned by an administrator");
            }
        }
        let site = artifact.url.split_once("://").map_or("", |(_, rest)| rest.split('/').next().unwrap_or(""));
        self.note(format!("Downloading {name} {} ({}) from {site}", artifact.version, artifact.arch));
        let stage = tempfile::Builder::new().prefix(".stage-").tempdir_in(tool_store())?;
        let archive = self.host.fetch_tool(self.cancel, artifact, stage.path())?;
        let tree = stage.path().join("tree");
        extract(self.cancel, &archive, &artifact.format, artifact.strip, &tree).with_context(|| format!("unpacking {name} {}", artifact.version))?;
        let tree = tree.to_str().context("the store path is not valid text")?.to_owned();
        self.finish_install(&tree)?;
        set_mode(&tree, 0o755)?;
        let path = join(&version, &artifact.arch);
        let old = format!("{path}.old");
        remove_all(&old)?;
        super::paths::unless_missing(fs_err::rename(&path, &old))?;
        fs_err::rename(&tree, &path).inspect_err(|_| _ = std::fs::rename(&old, &path))?;
        let _ = remove_all(&old);
        let digest = if artifact.sha512.is_empty() { format!("sha256:{}", artifact.sha256) } else { format!("sha512:{}", artifact.sha512) };
        self.note(format!("Verified {}… and stored it in {path}", digest.get(..15).unwrap_or(&digest)));
        let entry = StoredTool {
            tool: name.into(),
            version: artifact.version.clone(),
            arch: artifact.arch.clone(),
            path,
            digest,
            source: artifact.url.clone(),
            installed: Timestamp::now(),
        };
        self.state.store.retain(|s| !same(s));
        self.state.store.push(entry.clone());
        Ok(entry)
    }

    /// Finishes builds that expect their own setup script.
    fn finish_install(&self, tree: &str) -> Result<()> {
        if self.tool != Tool::Python {
            return Ok(());
        }
        #[cfg(windows)]
        let python = join(tree, "python.exe");
        #[cfg(unix)]
        let python = {
            let bin = join(tree, "bin");
            if super::paths::gone(&join(&bin, "python")) {
                fs_err::os::unix::fs::symlink("python3", join(&bin, "python"))?;
            }
            join(&bin, "python3")
        };
        for script in ["setup.sh", "setup.ps1", "build_output.txt"] {
            let _ = std::fs::remove_file(join(tree, script));
        }
        let mut command = std::process::Command::new(python);
        // Isolated and in its own folder: Python also looks for modules where it is started.
        command.current_dir(tree).args(["-I", "-m", "ensurepip", "--default-pip"]);
        process::capture(command, self.cancel, None).map_err(|e| anyhow!("installing pip into Python: {}", e.brief(3)))?;
        Ok(())
    }

    fn account(&self, record: &Record) -> Result<Account> {
        let user = &record.request.user;
        self.host.lookup_user(user)?.with_context(|| format!("user {user} no longer exists"))
    }

    /// Puts a stored version into a runner's tool cache as the runner user: a
    /// link to the shared copy, or a writable copy of its own.
    fn attach(&mut self, record: &Record, stored: &StoredTool, copy: bool) -> Result<()> {
        let account = self.account(record)?;
        let runner = &record.request.name;
        let what = format!("{} {}", self.tool.name(), stored.version);
        let path = self.cached(record, &stored.version, &stored.arch);
        let (mode, change) = if copy { ("copy", Change::Copy) } else { ("link", Change::Link) };
        change_cache(self.cancel, self.host, &account, change, &path, &stored.path).map_err(|e| anyhow!("adding {what} to {runner}: {}", e.brief(3)))?;
        let (program, args) = self.tool.binary(&tool_platform());
        let program = join(&path, &program.replace('/', std::path::MAIN_SEPARATOR_STR));
        let output = self
            .host
            .run_as(self.cancel, &account, &record.request.workspace_for(), &[], &program, args)
            .map_err(|e| anyhow!("{what} does not run as {}: {}", account.name, e.brief(3)))?;
        let verified = output.trim().lines().next().unwrap_or("").trim().to_owned();
        self.note(format!("{runner}: {what} ready ({mode}), as {}: {verified}", account.name));
        self.forget(runner, &stored.version, &stored.arch);
        self.state.attached.push(AttachedTool {
            runner: runner.clone(),
            tool: stored.tool.clone(),
            version: stored.version.clone(),
            arch: stored.arch.clone(),
            mode: mode.into(),
            verified,
        });
        Ok(())
    }

    fn forget(&mut self, runner: &str, version: &str, arch: &str) {
        let tool = self.tool.name();
        self.state.attached.retain(|a| !(a.runner == runner && a.tool == tool && a.version == version && a.arch == arch));
    }

    fn detach(&mut self, record: &Record, version: &str, arch: &str) -> Result<()> {
        let account = self.account(record)?;
        let path = self.cached(record, version, arch);
        change_cache(self.cancel, self.host, &account, Change::Remove, &path, "")
            .map_err(|e| anyhow!("removing {} {version} from {}: {}", self.tool.name(), record.request.name, e.brief(3)))?;
        self.forget(&record.request.name, version, arch);
        Ok(())
    }

    fn install(&mut self, request: &ToolRequest, records: &[Record]) -> Result<()> {
        let artifact = self.host.resolve_tool(self.cancel, self.tool, &request.spec)?;
        let stored = self.stored(&artifact, false)?;
        self.each(records, |run, record| {
            run.attach(record, &stored, request.copy)?;
            run.event("install", &record.request.name, "", &artifact.version, String::new());
            Ok(())
        })
    }

    /// Goes on to the next runner after a failure and reports them all.
    fn each(&mut self, records: &[Record], mut change: impl FnMut(&mut Self, &Record) -> Result<()>) -> Result<()> {
        let results: Vec<_> = records.iter().map(|record| change(self, record)).collect();
        join_errors(results)
    }

    /// The versions of this tool a runner has, newest first.
    fn installed(&self, runner: &str) -> Vec<AttachedTool> {
        let mut found: Vec<_> = self.state.attached.iter().filter(|a| a.runner == runner && a.tool == self.tool.name()).cloned().collect();
        found.sort_by(|a, b| compare(&b.version, &a.version));
        found
    }

    fn pinned(&self, runner: &str) -> &str {
        let find = |key: &str| self.state.pins.iter().find(|p| p.runner == key && p.tool == self.tool.name());
        find(runner).or_else(|| find("")).map_or("", |p| &p.spec)
    }

    fn pin(&mut self, request: &ToolRequest, records: &[Record]) {
        // The empty name pins every runner.
        let runners = if request.runners.is_empty() { vec![String::new()] } else { records.iter().map(|r| r.request.name.clone()).collect() };
        for runner in runners {
            self.state.pins.retain(|p| !(p.runner == runner && p.tool == request.tool));
            if !request.spec.is_empty() {
                self.state.pins.push(ToolPin { runner: runner.clone(), tool: request.tool.clone(), spec: request.spec.clone() });
            }
            self.event("pin", &runner, "", &request.spec, String::new());
        }
    }

    /// Installs the newest version allowed by the pin (or the major version
    /// installed) beside the current one.
    fn update(&mut self, request: &ToolRequest, records: &[Record]) -> Result<()> {
        self.each(records, |run, record| {
            let runner = &record.request.name;
            let Some(newest) = run.installed(runner).into_iter().next() else {
                return Ok(());
            };
            let major = newest.version.split('.').next().unwrap_or("");
            let spec = first_set(first_set(&request.spec, run.pinned(runner)), major).to_owned();
            let artifact = run.host.resolve_tool(run.cancel, run.tool, &spec)?;
            if compare(&artifact.version, &newest.version).is_le() {
                run.note(format!("{runner}: {} {} is the newest allowed by {spec:?}", run.tool.name(), newest.version));
                return Ok(());
            }
            let stored = run.stored(&artifact, false)?;
            run.attach(record, &stored, newest.mode == "copy")?;
            run.event("update", runner, &newest.version, &artifact.version, format!("kept {} beside it", newest.version));
            Ok(())
        })
    }

    /// Removes the version the last update added; the one it replaced stayed
    /// installed.
    fn rollback(&mut self, records: &[Record]) -> Result<()> {
        self.each(records, |run, record| {
            let (runner, tool) = (&record.request.name, run.tool.name());
            let last = run.state.history.iter().rfind(|e| e.runner == *runner && e.tool == tool && ["update", "rollback"].contains(&e.action.as_str()));
            let Some(last) = last.filter(|e| e.action == "update").cloned() else {
                bail!("{runner}: no {tool} update to roll back");
            };
            let added: Vec<_> = run.installed(runner).into_iter().filter(|a| a.version == last.to).collect();
            let result = join_errors(added.iter().map(|a| run.detach(record, &a.version, &a.arch)).collect::<Vec<_>>());
            result?; // not recorded, so that it can be tried again
            run.event("rollback", runner, &last.to, &last.from, String::new());
            run.note(format!("{runner}: back to {tool} {}", last.from));
            Ok(())
        })
    }

    fn remove(&mut self, request: &ToolRequest, records: &[Record]) -> Result<()> {
        exact(&request.spec, "remove")?;
        let name = self.tool.name();
        let mut known: Vec<_> = records.iter().flat_map(|r| self.installed(&r.request.name)).map(|a| a.version).collect();
        if request.purge {
            known.extend(self.state.store.iter().filter(|s| s.tool == name).map(|s| s.version.clone()));
        }
        if !known.contains(&request.spec) {
            known.sort_by(|a, b| compare(b, a));
            known.dedup();
            let there = if known.is_empty() { "none is installed".into() } else { format!("name one exactly: {}", known.join(", ")) };
            bail!("no {name} {} to remove; {there}", request.spec);
        }
        let detached = self.each(records, |run, record| {
            for tool in run.installed(&record.request.name).iter().filter(|a| a.version == request.spec) {
                run.detach(record, &tool.version, &tool.arch)?;
                run.event("remove", &record.request.name, &tool.version, "", String::new());
            }
            Ok(())
        });
        let mut results = vec![detached];
        if request.purge {
            let stored: Vec<_> = self.state.store.iter().filter(|s| s.tool == name && s.version == request.spec).cloned().collect();
            results.extend(stored.iter().map(|s| self.purge(s)));
        }
        join_errors(results)
    }

    fn purge(&mut self, stored: &StoredTool) -> Result<()> {
        let uses = |a: &&AttachedTool| a.tool == stored.tool && a.version == stored.version && a.arch == stored.arch && a.mode == "link";
        let users: Vec<_> = self.state.attached.iter().filter(uses).map(|a| a.runner.as_str()).collect();
        if !users.is_empty() {
            bail!("kept the shared {} {}: still used by {}", stored.tool, stored.version, users.join(", "));
        }
        remove_all(&stored.path)?;
        self.state.store.retain(|s| s != stored);
        self.event("purge", "", &stored.version, "", stored.path.clone());
        Ok(())
    }

    /// Downloads and verifies a stored version again, then re-adds it to the
    /// runners that use it.
    fn repair(&mut self, request: &ToolRequest, records: &[Record]) -> Result<()> {
        exact(&request.spec, "repair")?;
        let artifact = self.host.resolve_tool(self.cancel, self.tool, &request.spec)?;
        if artifact.version != request.spec {
            bail!("{} {} is not an exact version, or no longer published; name an installed version exactly, or remove it", self.tool.name(), request.spec);
        }
        let stored = self.stored(&artifact, true)?;
        let result = self.each(records, |run, record| {
            let using = run.installed(&record.request.name).into_iter().filter(|a| a.version == stored.version && a.arch == stored.arch);
            join_errors(using.map(|a| run.attach(record, &stored, a.mode == "copy")).collect::<Vec<_>>())
        });
        self.event("repair", "", "", &stored.version, String::new());
        result
    }
}

fn exact(spec: &str, action: &str) -> Result<()> {
    if ["", "latest"].contains(&spec) {
        bail!("name the exact version to {action}");
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Link,
    Copy,
    Remove,
}

/// Changes the runner's own tool cache as the runner user, so a path the
/// runner controls is never written by root. Paths are passed as arguments,
/// never spliced into the script.
#[cfg(unix)]
pub(super) fn change_cache(cancel: &CancellationToken, host: &dyn Host, account: &Account, change: Change, path: &str, stored: &str) -> Result<String, Failed> {
    let script = match change {
        Change::Link => r#"mkdir -p "$(dirname "$1")" && rm -rf "$1" "$1.complete" && ln -s "$2" "$1" && touch "$1.complete""#,
        Change::Copy => r#"mkdir -p "$(dirname "$1")" && rm -rf "$1" "$1.complete" && cp -R "$2" "$1" && touch "$1.complete""#,
        Change::Remove => r#"rm -rf "$1" "$1.complete""#,
    };
    host.run_as(cancel, account, "/", &[], "/bin/sh", &["-c", script, "sh", path, stored])
}

/// Changes the runner's own tool cache as the runner account. Links are
/// junctions; removing one never touches the shared copy.
#[cfg(windows)]
pub(super) fn change_cache(cancel: &CancellationToken, host: &dyn Host, account: &Account, change: Change, path: &str, stored: &str) -> Result<String, Failed> {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
    let (target, source, done) = (quote(path), quote(stored), quote(&format!("{path}.complete")));
    // .NET deletes, not Remove-Item: as a runner account, Remove-Item is
    // refused files the account may delete. A junction is deleted, never followed.
    let clear = format!(
        "$i = Get-Item -LiteralPath {target} -Force -ErrorAction SilentlyContinue; if ($i) {{ if ($i.Attributes -band [IO.FileAttributes]::ReparsePoint) {{ $i.Delete() }} else {{ $i.Delete($true) }} }}; if ([IO.File]::Exists({done})) {{ [IO.File]::Delete({done}) }}"
    );
    let parent = quote(&super::paths::dir(path));
    let place = |how: String| {
        format!("New-Item -ItemType Directory -Force -Path {parent} | Out-Null; {clear}; {how}; New-Item -ItemType File -Force -Path {done} | Out-Null")
    };
    let script = match change {
        Change::Link => place(format!("New-Item -ItemType Junction -Path {target} -Target {source} | Out-Null")),
        Change::Copy => place(format!("Copy-Item -Recurse -LiteralPath {source} -Destination {target}")),
        Change::Remove => clear.clone(),
    };
    // Loaded by path: left to find Get-Item itself, PowerShell searches every
    // installed module on each call, 20 seconds or more on some machines.
    let files = r#"Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Management\Microsoft.PowerShell.Management.psd1"; "#;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    // The script creates the folder, so it cannot start in it. It travels in
    // the environment: the command line is limited to 1024 characters.
    host.run_as(
        cancel,
        account,
        &root,
        &[format!("GHRM_SCRIPT=$ErrorActionPreference = 'Stop'; {files}{script}")],
        &format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"),
        &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "& ([scriptblock]::Create($env:GHRM_SCRIPT))"],
    )
}
