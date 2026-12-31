//! Windows: local accounts, account rights, permissions and services.
mod acl;
mod ipc;
mod services;
mod winapi;
pub(crate) use winapi::known_folder;

use super::care::{ENV_FILE, private_file};
use super::host::{Account, AclRecord, AclSnapshot, DOCKER_GROUP, DockerInfo, Host, ServiceState};
use super::paths::{file_name, files, join, last_lines, within};
use super::process::{Failed, capture};
use super::rbac::AccessGrant;
use super::record::{Isolation, Person, Record, RootlessState, state_dir};
use super::request::{OUTBOUND_WEB, READ_ONLY, READ_WRITE, Request, base, install_dir, service_name};
use super::setup::stage_into;
use super::shared::{load_added_rights, note_added_right, save_added_rights};
use super::toolchains::tool_cache;
use crate::errors::join as join_errors;
use crate::runnerpkg::Asset;
use crate::platform::look_path;
use crate::task::Cancelled;
use acl::{ADMINISTRATORS, Descriptor, MODIFY, READ, allow, effective_access, entries_for, explicit_entries, is_trusted, owner_of, protect, set_explicit_entries};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use regex::Regex;
use services::{Manager, Service, Setup};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::{LazyLock, OnceLock};
use tokio_util::sync::CancellationToken;
use winapi::{
    PrivateDesktop, Sid, account_rights, add_rights, change_member, check, elevated, in_job, is, join_job, limited_job, local_groups, logon_service, logon_sid, lookup_name, lookup_sid,
    open_process, owned, process_image, registry_key, registry_text, remove_rights, start_with_token, text_in, wide,
};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND, INVALID_HANDLE_VALUE, LocalFree, WAIT_FAILED, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData};
use windows_sys::Win32::Security::{SidTypeAlias, SidTypeGroup, SidTypeUser, SidTypeWellKnownGroup};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_DATA, FILE_WRITE_DATA, GetDiskFreeSpaceExW,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, KEY_SET_VALUE, REG_DWORD, REG_EXPAND_SZ, RegCloseKey, RegCreateKeyExW, RegSetValueExW};
use windows_sys::Win32::System::Services::{
    SC_MANAGER_ALL_ACCESS, SC_MANAGER_CONNECT, SERVICE_ALL_ACCESS, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START_PENDING,
};
use windows_sys::Win32::System::SystemInformation::{
    COMPUTER_NAME_FORMAT, ComputerNameNetBIOS, ComputerNamePhysicalDnsHostname, GetComputerNameExW, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, TerminateProcess, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Windows};

pub use ipc::serve;
pub(super) use ipc::call;
#[cfg(test)]
pub(super) use {
    acl::{dacl_parts, entries_for as acl_entries_for, is_inherited},
    ipc::{helper_pipe, pipe_name},
};

pub(super) const CONFIG_SCRIPT: &str = "config.cmd";
pub(super) const CONFIG_COMMAND: &str = "config.cmd";

/// What Windows forbids in names, plus '%' and '"', which cmd.exe expands or
/// splits on.
pub(super) const FORBIDDEN: [char; 11] = ['\0', '\n', '\r', '\t', '%', '"', '*', '?', '<', '>', '|'];

pub(super) const PRIVATE_HOME_FOLDERS: [&str; 9] = [".ssh", ".gnupg", ".config", "AppData", ".docker", ".aws", ".kube", ".netrc", "_netrc"];

/// These keep runner accounts from signing in at the console, over Remote
/// Desktop, over the network (SMB, WinRM, OpenSSH) or as a batch job. Services
/// still start: they use the service right.
const DENY_LOGONS: [&str; 4] = ["SeDenyInteractiveLogonRight", "SeDenyRemoteInteractiveLogonRight", "SeDenyNetworkLogonRight", "SeDenyBatchLogonRight"];
const SERVICE_LOGON: &str = "SeServiceLogonRight";

const REMOTE_DESKTOP_USERS: &str = "S-1-5-32-555";
const REMOTE_MANAGEMENT_USERS: &str = "S-1-5-32-580";

const NO_ROOTLESS: &str = "rootless Docker is available on Linux only; on Windows choose rootful Docker, which needs the standard profile";

pub fn host() -> &'static dyn Host {
    &Native
}

pub(super) struct Native;

pub(super) fn default_base() -> String {
    join(&known_folder(&FOLDERID_ProgramData).unwrap_or_else(|| r"C:\ProgramData".into()), "github-runner-manager")
}

/// Drive paths only: no network shares, device paths or alternate data streams.
pub(super) fn local_path(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic()) && !path[2..].contains(':')
}

pub(super) fn same_path(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

pub(super) fn system_roots() -> Vec<String> {
    let folders = [&FOLDERID_Windows, &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramData];
    let drive = std::env::var("SystemDrive").ok().filter(|d| d.len() == 2 && d.ends_with(':')).unwrap_or_else(|| "C:".into());
    let on_drive = ["$Recycle.Bin", "System Volume Information", "Recovery", "Boot", r"Users\Default", r"Users\All Users"];
    folders.into_iter().filter_map(known_folder).chain(on_drive.map(|p| format!(r"{drive}\{p}"))).collect()
}

/// The home folder a path is in, and its last part.
pub(super) fn home_folder(path: &str) -> Option<(String, String)> {
    static HOME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z]:\\users\\([^\\]+)").unwrap());
    HOME.captures(path).map(|c| (c[0].to_owned(), c[1].to_owned()))
}

pub(super) fn shared_home(name: &str) -> bool {
    ["public", "default", "default user", "all users"].contains(&name.to_lowercase().as_str())
}

// Accounts.

pub(super) fn privileged() -> bool {
    elevated()
}

/// The SID of the person the elevated helper acts for, which it reads from the
/// requesting process. Elsewhere it is this process's own account.
static HELPER_OWNER: OnceLock<String> = OnceLock::new();

pub(super) fn current_id() -> String {
    HELPER_OWNER.get().cloned().unwrap_or_else(|| winapi::current_sid().unwrap_or_default())
}

/// The last part of a SID, which the shared code keeps as an owner ID.
fn last_part(sid: &str) -> i64 {
    sid.rsplit('-').next().and_then(|n| n.parse().ok()).unwrap_or(-1)
}

pub(super) fn current_owner() -> i64 {
    last_part(&current_id())
}

pub(super) fn owner_sid(owner: i64) -> String {
    Some(current_id()).filter(|sid| last_part(sid) == owner).unwrap_or_default()
}

pub(super) fn owner_id(_: i64, sid: &str) -> String {
    sid.to_owned()
}

fn profile(sid: &str) -> String {
    let key = format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}");
    registry_text(HKEY_LOCAL_MACHINE, &key, "ProfileImagePath").unwrap_or_default()
}

pub(super) fn person(id: &str) -> Option<Person> {
    let (domain, name) = lookup_sid(id).ok()?;
    let mut home = profile(id);
    if home.is_empty() {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        home = format!(r"{drive}\Users\{name}"); // it never signed in
    }
    Some(Person { id: id.to_owned(), name: format!(r"{domain}\{name}"), home })
}

pub(super) fn person_named(name: &str) -> Option<Person> {
    let (sid, kind) = lookup_name(name).ok()??;
    if kind == SidTypeUser { person(&sid) } else { None }
}

pub(super) fn group_named(name: &str) -> Option<String> {
    let (sid, kind) = lookup_name(name).ok()??;
    [SidTypeGroup, SidTypeAlias, SidTypeWellKnownGroup].contains(&kind).then_some(sid)
}

/// The groups of an account named DOMAIN\name.
pub(super) fn group_ids(person: &Person) -> Vec<String> {
    groups_of(&person.name, &person.id)
}

fn groups_of(name: &str, sid: &str) -> Vec<String> {
    let local = machine_sid().is_ok_and(|machine| sid.starts_with(&format!("{machine}-")));
    let query = if local { name.rsplit('\\').next().unwrap_or(name) } else { name };
    let mut groups = local_groups(query).unwrap_or_default();
    // Every ordinary account's own group: None here, Domain Users in a domain.
    groups.extend(sid.rsplit_once('-').map(|(domain, _)| format!("{domain}-513")));
    groups
}

fn computer_name(kind: COMPUTER_NAME_FORMAT) -> io::Result<String> {
    let mut name = [0u16; 256];
    let mut length = name.len() as u32;
    // SAFETY: the length matches the buffer.
    check(unsafe { GetComputerNameExW(kind, name.as_mut_ptr(), &mut length) })?;
    Ok(text_in(&name))
}

pub fn hostname() -> String {
    computer_name(ComputerNamePhysicalDnsHostname).unwrap_or_default()
}

/// What the SID of every local account starts with.
fn machine_sid() -> Result<String> {
    let name = computer_name(ComputerNameNetBIOS)?;
    Ok(lookup_name(&name)?.with_context(|| format!("this computer's name {name} has no SID"))?.0)
}

/// More random than any guess, with a suffix that meets any password policy.
fn random_password() -> Result<String> {
    let mut bytes = [0; 30];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes) + "aA1!")
}

/// Gives an account a right, recording it first when the account lacked it, so
/// release_rights takes back only what the manager added.
pub(super) fn ensure_right(account: &Account, right: &str) -> Result<()> {
    let sid = Sid::parse(&account.sid)?;
    if account_rights(&sid)?.iter().any(|r| r == right) {
        return Ok(());
    }
    note_added_right(&account.name, right)?;
    Ok(add_rights(&sid, &[right])?)
}

fn denied(rights: &[String]) -> bool {
    DENY_LOGONS[..3].iter().all(|d| rights.iter().any(|r| r == d))
}

/// Whether nobody can sign in as the account, which makes its password the
/// manager's to replace.
fn sign_in_denied(account: &Account) -> bool {
    !account.admin && Sid::parse(&account.sid).and_then(|sid| account_rights(&sid)).is_ok_and(|rights| denied(&rights))
}

fn service_account(account: &Account) -> String {
    format!(r".\{}", account.name)
}

/// Gives the account a fresh random password and hands it to every runner
/// service that runs as the account. Nothing keeps a copy. An account people
/// can sign in with is refused: replacing its password would lock them out.
fn new_password(account: &Account) -> Result<String> {
    if !sign_in_denied(account) {
        bail!(
            "{} is an account people can sign in with; its password stays unchanged. Create a dedicated runner account instead",
            account.name
        );
    }
    let password = random_password()?;
    winapi::set_password(&account.name, &password).with_context(|| format!("could not set a new password for {}", account.name))?;
    let manager = Manager::connect(SC_MANAGER_ALL_ACCESS)?;
    let user = service_account(account);
    let hand_over = |name: String| -> Result<()> {
        let Some(service) = manager.open(&name, SERVICE_ALL_ACCESS)? else { return Ok(()) };
        if service.config()?.0.eq_ignore_ascii_case(&user) {
            service.set_password(&user, &password)?;
        }
        Ok(())
    };
    join_errors(manager.names()?.into_iter().filter(|n| n.starts_with(&service_name(""))).map(hand_over))?;
    Ok(password)
}

// Files and folders.

/// Folders the helper made can belong to the person it acts for, so any known
/// owner will do; only administrators can write where they are.
pub(super) fn owned_by_admin(path: &str) -> bool {
    owned_by_admin_or(path, None)
}

pub(super) fn owned_by_admin_or(path: &str, owner: Option<&Person>) -> bool {
    owner_of(path).is_ok_and(|sid| is_trusted(&sid) || owner.is_none_or(|o| o.id.eq_ignore_ascii_case(&sid)))
}

/// Lets the runner account change a path the manager made, and nobody else.
/// What is below inherits it.
pub(super) fn give_to(path: &str, account: &Account) -> Result<()> {
    protect(path, &[&allow(&account.sid, MODIFY)]).with_context(|| format!("could not change the permissions of {path}"))
}

pub(super) fn give_file(_: &File, path: &str, account: &Account) -> Result<()> {
    give_to(path, account)
}

/// Opens a file somebody else controls. A link is opened itself, not followed,
/// and then is no regular file.
pub(super) fn open_plain(path: &str) -> io::Result<File> {
    let file = File::options().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path);
    file.map_err(|e| io::Error::new(e.kind(), format!("could not open {path}: {e}")))
}

/// Opens a folder, but never through a link in its last part.
pub(super) fn open_folder(path: &str) -> io::Result<File> {
    File::options().read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).open(path)
}

/// Windows lets nobody link to a file they can't write.
pub(super) fn linked(_: &File) -> bool {
    false
}

/// Only folders below the app's own are cleaned.
pub(super) fn own_folder(_: &File, _: &Account) -> bool {
    true
}

/// Handing over again is cheap and changes nothing.
pub(super) fn handed_over(_: &str) -> bool {
    false
}

pub(super) fn hand_over_tree(root: &str, account: &Account) -> Result<()> {
    give_to(root, account)
}

/// Keeps state\journal for administrators, and state\<owner> readable by its
/// owner as well.
pub(super) fn secure_journal_dir(dir: &str, owner: i64) -> Result<()> {
    if !privileged() {
        return Ok(());
    }
    // Like 0711 with 0644 files on Unix: users may read files directly in
    // state\ (toolchains.json) but not list it; they reach their own folder by
    // bypass traverse checking. The base's inherited grant would let them list it.
    protect(&state_dir(), &["(A;OIIO;FR;;;BU)"])?;
    let sid = owner_sid(owner);
    if owner < 0 || sid.is_empty() {
        return Ok(protect(dir, &[])?);
    }
    Ok(protect(dir, &[&allow(&sid, READ)])?)
}

/// Creates the manager's folder before anything else is written there:
/// ProgramData lets every user create folders, so it must be private from the
/// moment it exists, with runner users allowed to read.
pub(super) fn secure_base() -> Result<()> {
    if !privileged() {
        bail!("only the administrator helper changes runner state");
    }
    let users = allow("BU", READ);
    acl::create_protected(&base(), &users)?;
    Ok(protect(&base(), &[&users])?)
}

/// Whether the folder at path belongs to the runner user.
pub(super) fn owns(path: &str, account: &Account) -> Result<bool> {
    Ok(owner_of(path)?.eq_ignore_ascii_case(&account.sid))
}

/// Makes a workspace the runner user's alone. An existing folder must already
/// belong to that user and must not be a link or junction.
pub(super) fn secure_dir(path: &str, account: &Account, created: bool, _: bool) -> Result<()> {
    if !fs_err::symlink_metadata(path)?.is_dir() {
        bail!("{path} must be a folder, not a link or junction");
    }
    if !created && !owner_of(path)?.eq_ignore_ascii_case(&account.sid) {
        bail!("workspace {path} already exists and belongs to someone else; choose a new folder name");
    }
    give_to(path, account)
}

/// Deletes a runner user's work folder. Only administrators can start the
/// helper here, so nobody else picks the path.
pub(super) fn remove_folder_of(path: &str, _: Option<&Account>) -> Result<()> {
    Ok(super::paths::remove_all(path)?)
}

/// Only administrators can start the helper here.
pub(super) fn by_own_password() -> bool {
    false
}

/// The end of a regular file.
fn read_end(path: &str, limit: u64) -> io::Result<String> {
    let mut file = open_plain(path)?;
    let info = file.metadata()?;
    let mut data = vec![];
    if info.is_file() {
        file.seek(SeekFrom::Start(info.len().saturating_sub(limit)))?;
        file.take(limit).read_to_end(&mut data)?;
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

// Programs.

fn system_folder() -> String {
    std::env::var("SystemRoot").ok().filter(|r| !r.is_empty()).unwrap_or_else(|| r"C:\Windows".into())
}

fn powershell(cancel: &CancellationToken, script: &str, env: &[(&str, &str)]) -> Result<String, Failed> {
    let root = system_folder();
    let folder = format!(r"{root}\System32\WindowsPowerShell\v1.0");
    let mut command = Command::new(format!(r"{folder}\powershell.exe"));
    command.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    command.env_clear().env("SystemRoot", root).env("PSModulePath", format!(r"{folder}\Modules")).envs(env.iter().copied());
    capture(command, cancel, None)
}

/// The command line that runs a script and keeps what it prints in output.
/// cmd.exe must take every argument as it is.
fn script_command(program: &str, args: &[&str], output: &str) -> Result<String> {
    if let Some(bad) = args.iter().chain([&program, &output]).find(|a| a.contains(['"', '%', '\r', '\n', '\0'])) {
        bail!("refusing an argument cmd.exe would reinterpret: {bad:?}");
    }
    let args: String = args.iter().map(|a| format!(r#" "{a}""#)).collect();
    let command = format!(r#""{}\System32\cmd.exe" /d /s /c ""{program}"{args} > "{output}" 2>&1""#, system_folder());
    let length = command.encode_utf16().count();
    if length > 1024 {
        // CreateProcessWithTokenW's limit; beyond it Windows only says "parameter is incorrect".
        bail!("the command for {} is longer than Windows allows ({length} of 1024 characters)", file_name(program));
    }
    Ok(command)
}

/// Runs a runner script as the runner account, never as administrator: the
/// install folder is the account's, so its files must not run elevated.
fn run_as(cancel: &CancellationToken, account: &Account, dir: &str, env: &[String], program: &str, args: &[&str]) -> Result<String, Failed> {
    let prepare = || -> Result<_> {
        ensure_right(account, SERVICE_LOGON)?;
        let password = new_password(account)?;
        let token = logon_service(&account.name, &password).with_context(|| format!("could not sign in as {} for setup", account.name))?;
        let desktop = PrivateDesktop::create(&logon_sid(&token)?).with_context(|| format!("could not prepare a private desktop for {}", account.name))?;
        Ok((token, desktop))
    };
    let folder = join(&state_dir(), &format!("run-{}", uuid::Uuid::new_v4().simple()));
    let output = join(&folder, "out.txt");
    let program = if program.contains([':', '\\']) { program.to_owned() } else { join(dir, program) };
    let run = || -> Result<(String, u32)> {
        let command = script_command(&program, args, &output)?;
        let root = system_folder();
        let path = format!(r"{root}\System32;{root};{root}\System32\WindowsPowerShell\v1.0");
        let own = [
            ("SystemRoot", root.as_str()),
            ("SystemDrive", root.get(..2).unwrap_or("C:")),
            ("windir", &root),
            ("ComSpec", &format!(r"{root}\System32\cmd.exe")),
            ("PATHEXT", ".COM;.EXE;.BAT;.CMD"),
            ("PATH", &path),
            ("TEMP", &folder),
            ("TMP", &folder),
            ("USERNAME", &account.name),
        ];
        let own = own.iter().map(|(name, value)| format!("{name}={value}"));
        let mut block: Vec<u16> = own.chain(env.iter().cloned()).flat_map(|v| wide(&v)).collect();
        block.push(0);
        let (token, desktop) = prepare()?;
        acl::create_protected(&folder, &allow(&account.sid, MODIFY))?;
        let process = start_with_token(&token, &command, dir, &block, &desktop.name)
            .with_context(|| format!("could not start {} as {}", file_name(&program), account.name))?;
        let process = process.as_raw_handle();
        loop {
            // SAFETY: the process handle is open until the end of this function.
            match unsafe { WaitForSingleObject(process, 250) } {
                WAIT_OBJECT_0 => break,
                WAIT_FAILED => return Err(io::Error::last_os_error().into()),
                _ if cancel.is_cancelled() => {
                    // SAFETY: as above.
                    unsafe { TerminateProcess(process, 1) };
                    bail!(Cancelled);
                }
                _ => {}
            }
        }
        let mut code = 0;
        // SAFETY: as above; code receives the answer.
        check(unsafe { GetExitCodeProcess(process, &mut code) })?;
        Ok((read_end(&output, 1 << 20).unwrap_or_default(), code))
    };
    let result = run();
    let _ = super::paths::remove_all(&folder);
    match result {
        Ok((output, 0)) => Ok(output),
        Ok((output, code)) => Err(Failed::status(output, code as i32)),
        Err(e) => Err(Failed::new(e)),
    }
}

// Services.

/// Names the runner's own tool cache in its .env, which the runner reads at
/// start. A service inherits the machine's environment, and a RUNNER_TOOL_CACHE
/// set there (GitHub's images set one) would hide the toolchains the manager
/// installed.
pub(super) fn pin_tool_cache(record: &Record, account: &Account) -> Result<()> {
    const NAME: &str = "RUNNER_TOOL_CACHE=";
    let path = join(&install_dir(&record.request.name), ENV_FILE);
    let text = match read_end(&path, 1 << 20) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()), // written again without them, it would lose its variables
        read => read.unwrap_or_default(),
    };
    let other = |line: &&str| !line.is_empty() && !line.to_uppercase().starts_with(NAME);
    let lines: String = text.lines().filter(other).map(|l| format!("{l}\r\n")).collect();
    let _ = fs_err::remove_file(&path); // never write through a link the runner user left
    let mut file = private_file(&path)?;
    write!(file, "{lines}{NAME}{}\r\n", tool_cache(record))?;
    give_to(&path, account)
}

pub(super) fn service_setup(record: &Record, account: &Account, password: String) -> Setup {
    let name = &record.request.name;
    Setup {
        display: format!("GitHub Actions runner {name}"),
        description: "Self-hosted GitHub Actions runner managed by GitHub Runner Manager".into(),
        program: format!(r#""{}\bin\RunnerService.exe""#, install_dir(name)),
        at_boot: record.request.start_at_boot,
        account: service_account(account),
        password,
    }
}

/// Registers the Application event source RunnerService.exe logs to, as the
/// runner's own "RunnerService.exe init" does. Without it the service starts
/// but its first log call fails, so the listener never runs. Registered here
/// rather than by running that file: the runner account can change it, and
/// this process is an administrator.
fn register_event_source() -> Result<()> {
    const KEY: &str = r"SYSTEM\CurrentControlSet\Services\EventLog\Application\ActionsRunnerService";
    if registry_key(HKEY_LOCAL_MACHINE, KEY).unwrap_or(false) {
        return Ok(());
    }
    let message_file: Vec<u8> = wide(r"%SystemRoot%\System32\EventCreate.exe").iter().flat_map(|c| c.to_le_bytes()).collect();
    let values = [
        ("CustomSource", REG_DWORD, 1u32.to_le_bytes().to_vec()),
        ("EventMessageFile", REG_EXPAND_SZ, message_file),
        ("TypesSupported", REG_DWORD, 7u32.to_le_bytes().to_vec()), // errors, warnings and information
    ];
    let mut key = null_mut();
    // SAFETY: names are NUL-terminated, sizes match the data, and the key is
    // closed once after its last use.
    let result = unsafe {
        winapi::code(RegCreateKeyExW(HKEY_LOCAL_MACHINE, wide(KEY).as_ptr(), 0, null(), 0, KEY_SET_VALUE, null(), &mut key, null_mut())).and_then(|()| {
            let result = values.iter().try_for_each(|(name, kind, data)| winapi::code(RegSetValueExW(key, wide(name).as_ptr(), 0, *kind, data.as_ptr(), data.len() as u32)));
            RegCloseKey(key);
            result
        })
    };
    result.context("could not register the runner service's event log source")
}

fn open_service(name: &str) -> Result<Option<Service>> {
    Ok(Manager::connect(SC_MANAGER_CONNECT)?.open(name, SERVICE_ALL_ACCESS)?)
}

/// Removes the Windows service config.cmd installed.
pub(super) fn remove_foreign_service(host: &dyn Host, dir: &str, recorded: &str) -> Result<String> {
    if !super::adopt::foreign_service(recorded) {
        bail!(r"unexpected service name {recorded:?} in {dir}\.service");
    }
    host.remove_service(recorded)?;
    Ok(format!("Removed its service {recorded}"))
}

/// Encrypts a JIT runner's RSA key as the runner does when it saves one: DPAPI,
/// machine scope. A plain key file fails to load on Windows.
pub(super) fn protect_runner_key(mut key: Vec<u8>) -> Result<Vec<u8>> {
    if key.is_empty() {
        bail!("the runner key is empty");
    }
    let plain = CRYPT_INTEGER_BLOB { cbData: key.len() as u32, pbData: key.as_mut_ptr() };
    let mut sealed = CRYPT_INTEGER_BLOB::default();
    // SAFETY: plain refers to key, and sealed receives an allocation that
    // LocalFree releases after it was copied.
    unsafe {
        check(CryptProtectData(&plain, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN | CRYPTPROTECT_LOCAL_MACHINE, &mut sealed))
            .context("could not encrypt the runner key")?;
        let bytes = std::slice::from_raw_parts(sealed.pbData, sealed.cbData as usize).to_vec();
        LocalFree(sealed.pbData.cast());
        Ok(bytes)
    }
}

/// Windows has no sudo: only administrators can authorize the helper, and the
/// access policy narrows or widens what each of them may do.
pub(super) const SUDOERS: &str = "";

#[allow(clippy::unnecessary_wraps)]
pub(super) fn apply_sudoers(_: &CancellationToken, _: &[AccessGrant]) -> Result<()> {
    Ok(())
}

// Health.

/// Free and total bytes of the disk that holds path.
pub(super) fn disk_space(path: &str) -> Result<(u64, u64)> {
    let (mut free, mut total) = (0, 0);
    // SAFETY: the path is NUL-terminated and the numbers receive the answer.
    check(unsafe { GetDiskFreeSpaceExW(wide(path).as_ptr(), &mut free, &mut total, null_mut()) }).with_context(|| format!("could not read the disk of {path}"))?;
    Ok((free, total))
}

pub(super) fn mount_options(_: &str) -> String {
    String::new()
}

/// Windows has no load average.
pub(super) fn load_average() -> f64 {
    -1.0
}

/// Total and available bytes.
pub(super) fn memory() -> Result<(u64, u64)> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the structure carries its size.
    check(unsafe { GlobalMemoryStatusEx(&mut status) })?;
    Ok((status.ullTotalPhys, status.ullAvailPhys))
}

// The outbound limit, kept by Windows Firewall.

/// Every process: its ID, that of the one that started it, and its program's name.
fn processes() -> Result<Vec<(u32, u32, String)>> {
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: the snapshot is ours to close, and entry carries its size.
    let snapshot = unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        owned(snapshot)?
    };
    let mut all = vec![];
    // SAFETY: as above.
    let mut found = check(unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) });
    while found.is_ok() {
        all.push((entry.th32ProcessID, entry.th32ParentProcessID, text_in(&entry.szExeFile)));
        // SAFETY: as above.
        found = check(unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) });
    }
    match found {
        Err(e) if !is(&e, ERROR_NO_MORE_FILES) => Err(e.into()),
        _ => Ok(all),
    }
}

const FIREWALL_GROUP: &str = "GitHub Runner Manager outbound";

/// Replaces the manager's firewall rules: the new set is in place before the
/// old one goes, so the limit never lapses.
const OUTBOUND_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$g = $env:GHRM_GROUP
$old = @(Get-NetFirewallRule -Group $g -ErrorAction SilentlyContinue)
if ($env:GHRM_USERS) {
  $tag = [guid]::NewGuid().ToString('N')
  $c = @{ Group = $g; Direction = 'Outbound'; Action = 'Block'; LocalUser = $env:GHRM_USERS; Profile = 'Any' }
  New-NetFirewallRule @c -Name "ghrm-tcp-$tag" -DisplayName "$g (TCP)" -Protocol TCP -RemotePort '1-52','54-79','81-442','444-65535' | Out-Null
  New-NetFirewallRule @c -Name "ghrm-udp-$tag" -DisplayName "$g (UDP)" -Protocol UDP -RemotePort '1-52','54-65535' | Out-Null
  New-NetFirewallRule @c -Name "ghrm-icmp4-$tag" -DisplayName "$g (ICMPv4)" -Protocol ICMPv4 | Out-Null
  New-NetFirewallRule @c -Name "ghrm-icmp6-$tag" -DisplayName "$g (ICMPv6)" -Protocol ICMPv6 | Out-Null
}
$old | Remove-NetFirewallRule"#;

const OUTBOUND_STATE_SCRIPT: &str = r#"$r = @(Get-NetFirewallRule -Group $env:GHRM_GROUP -ErrorAction SilentlyContinue | Where-Object Enabled -eq 'True')
$p = @(Get-NetFirewallProfile | Where-Object Enabled -eq 'True')
$u = ($r | Select-Object -First 1 | Get-NetFirewallSecurityFilter).LocalUser
"rules=$($r.Count) profiles=$($p.Count) users=$u""#;

impl Host for Native {
    fn os(&self) -> &'static str {
        "windows"
    }

    fn lookup_user(&self, name: &str) -> Result<Option<Account>> {
        // People are named COMPUTER\name or DOMAIN\name already.
        let qualified = if name.contains('\\') { name.to_owned() } else { format!(r"{}\{name}", computer_name(ComputerNameNetBIOS)?) };
        let Some((sid, kind)) = lookup_name(&qualified)? else { return Ok(None) };
        if kind != SidTypeUser {
            bail!("{name} is a group or built-in name, not a user account");
        }
        let admin = groups_of(&qualified, &sid).iter().any(|g| g == ADMINISTRATORS);
        Ok(Some(Account { name: name.into(), uid: last_part(&sid), home: person(&sid).unwrap_or_default().home, admin, sid, ..Account::default() }))
    }

    /// Adds a local account nobody knows the password of. It can only start
    /// runner services: every kind of sign-in is denied from the start.
    fn create_user(&self, name: &str, _: &str) -> Result<Account> {
        winapi::add_user(name, &random_password()?, "GitHub Actions runner account managed by GitHub Runner Manager")
            .with_context(|| format!("could not create user {name}"))?;
        let account = self.lookup_user(name)?.context("the new user could not be found")?;
        add_rights(&Sid::parse(&account.sid)?, &DENY_LOGONS)?;
        Ok(account)
    }

    fn delete_user(&self, account: &Account) -> Result<()> {
        let sid = Sid::parse(&account.sid)?;
        // The account goes only after its profile: a retry then still finds it.
        winapi::delete_profile(&account.sid)?;
        join_errors([winapi::delete_user(&account.name).map_err(Into::into), remove_rights(&sid, None).map_err(Into::into)])
    }

    fn release_rights(&self, account: &Account) -> Result<()> {
        let rights = load_added_rights(&account.name)?;
        if rights.is_empty() {
            return Ok(());
        }
        let names: Vec<_> = rights.iter().map(String::as_str).collect();
        remove_rights(&Sid::parse(&account.sid)?, Some(&names))?;
        save_added_rights(&account.name, &[])
    }

    fn user_problems(&self, _: &CancellationToken, account: &Account) -> Vec<String> {
        let mut problems = vec![];
        if !machine_sid().is_ok_and(|machine| account.sid.starts_with(&format!("{machine}-"))) {
            problems.push("use a local account of this computer, not a domain or Microsoft account".into());
        }
        match Sid::parse(&account.sid).and_then(|sid| account_rights(&sid)) {
            Err(_) => problems.push("its sign-in rights could not be read".into()),
            Ok(rights) if !denied(&rights) => problems.push("it can sign in at the console, over Remote Desktop or over the network".into()),
            Ok(_) => {}
        }
        if groups_of(&account.name, &account.sid).iter().any(|g| [REMOTE_DESKTOP_USERS, REMOTE_MANAGEMENT_USERS].contains(&g.as_str())) {
            problems.push("it is in Remote Desktop Users or Remote Management Users".into());
        }
        problems
    }

    /// Records the account's own entries on path. Grants change only the
    /// path's explicit entries; what lies below follows through inheritance.
    fn snapshot_acl(&self, path: &str, account: &Account, recursive: bool) -> Result<AclSnapshot> {
        let (entries, protected) = explicit_entries(path).with_context(|| format!("could not read the permissions of {path}"))?;
        let access = entries_for(entries, &account.sid).0.concat();
        Ok(AclSnapshot { recursive, files: vec![AclRecord { path: path.into(), access, has_default: protected, ..AclRecord::default() }] })
    }

    fn grant(&self, path: &str, account: &Account, access: &str, _: &AclSnapshot) -> Result<()> {
        let mask = match access {
            READ_ONLY => READ,
            READ_WRITE => MODIFY,
            "traverse" => return Ok(()), // every account may pass through folders it cannot open (bypass traverse checking)
            _ => bail!("unknown access {access:?}"),
        };
        let (mut entries, protected) = explicit_entries(path)?;
        let entry = allow(&account.sid, mask);
        if !entries.contains(&entry) {
            entries.push(entry);
            set_explicit_entries(path, &entries, protected)?;
        }
        Ok(())
    }

    fn restore_acl(&self, path: &str, account: &Account, prior: &AclSnapshot) -> Result<()> {
        let (entries, protected) = match explicit_entries(path) {
            Err(e) if is(&e, ERROR_FILE_NOT_FOUND) || is(&e, ERROR_PATH_NOT_FOUND) => return Ok(()),
            found => found?,
        };
        let mut entries = entries_for(entries, &account.sid).1;
        for file in prior.files.iter().filter(|f| same_path(&f.path, path)) {
            let before = format!("D:{}", file.access);
            entries.extend(acl::dacl_parts(&before).1.into_iter().map(str::to_owned));
        }
        Ok(set_explicit_entries(path, &entries, protected)?)
    }

    fn can_access(&self, _: &CancellationToken, account: &Account, path: &str, mode: &str) -> bool {
        let need = match mode {
            "traverse" => return true,
            "read" => FILE_READ_DATA,
            "write" => FILE_WRITE_DATA,
            _ => return false,
        };
        let granted = || effective_access(&Sid::parse(&account.sid)?, &Descriptor::of(path)?);
        granted().is_ok_and(|granted| granted & need == need)
    }

    fn docker(&self) -> DockerInfo {
        let mut info = DockerInfo { installed: look_path("docker").is_ok(), mode: "none".into(), rootless_reason: NO_ROOTLESS.into(), ..DockerInfo::default() };
        let listens = std::fs::read_dir(r"\\.\pipe\").is_ok_and(|pipes| pipes.flatten().any(|p| p.file_name() == "docker_engine"));
        if !lookup_name(DOCKER_GROUP).is_ok_and(|found| found.is_some()) {
            info.reason = format!("Docker is not installed, or the {DOCKER_GROUP} group that may use it is missing");
        } else if !listens {
            info.reason = "Docker is not running; Docker Desktop runs only while the person who uses it is signed in".into();
        } else {
            (info.supported, info.mode) = (true, "rootful".into());
            info.grant = format!(
                "Adds the runner user to the {DOCKER_GROUP} group. Docker runs with administrator rights, so jobs can gain control of this computer. Steps can use docker commands; GitHub runs container jobs, service containers and container actions on Linux only"
            );
        }
        info
    }

    fn docker_group(&self, account: &Account, add: bool) -> Result<bool> {
        let (group, _) = lookup_name(DOCKER_GROUP)?.with_context(|| format!("the {DOCKER_GROUP} group does not exist"))?;
        if local_groups(&account.name)?.contains(&group) == add {
            return Ok(false);
        }
        change_member(DOCKER_GROUP, &Sid::parse(&account.sid)?, add).with_context(|| format!("could not change the {DOCKER_GROUP} group"))?;
        Ok(true)
    }

    fn enable_rootless(&self, _: &CancellationToken, _: &Account, _: &mut RootlessState) -> Result<()> {
        bail!(NO_ROOTLESS)
    }

    fn disable_rootless(&self, _: &CancellationToken, _: &Account, _: &RootlessState) -> Result<()> {
        Ok(())
    }

    /// Makes sure each listed account has every sign-in denied. Accounts that
    /// leave the list keep the denial: the manager created them that way, and
    /// an existing account was only accepted once it already had it.
    fn restrict_logins(&self, _: &CancellationToken, users: &[String]) -> Result<()> {
        let accounts = users.iter().filter_map(|name| self.lookup_user(name).ok().flatten());
        join_errors(accounts.map(|a| Ok(add_rights(&Sid::parse(&a.sid)?, &DENY_LOGONS)?)))
    }

    /// Blocks every outbound port except DNS, HTTP and HTTPS for processes
    /// running as these accounts.
    fn restrict_outbound(&self, cancel: &CancellationToken, users: &BTreeMap<i64, Option<Vec<String>>>, _: &[String]) -> Result<()> {
        let mut list = String::new();
        if !users.is_empty() {
            let machine = machine_sid()?;
            list = format!("D:{}", users.keys().map(|uid| format!("(A;;CC;;;{machine}-{uid})")).collect::<String>());
        }
        powershell(cancel, OUTBOUND_SCRIPT, &[("GHRM_GROUP", FIREWALL_GROUP), ("GHRM_USERS", &list)])?;
        Ok(())
    }

    fn controls(&self, cancel: &CancellationToken, record: &Record, account: &Account) -> Vec<Isolation> {
        let control = |name: &str, enforced: bool, detail: String| Isolation { name: name.into(), available: true, enforced, detail };
        let mut controls = vec![
            control(
                "Interactive login",
                sign_in_denied(account),
                "Console, Remote Desktop and network sign-in denied; nobody knows the password".into(),
            ),
            control("Administrator rights", !account.admin, format!("{} is not in Administrators", account.name)),
        ];
        if record.request.outbound == OUTBOUND_WEB {
            let state = powershell(cancel, OUTBOUND_STATE_SCRIPT, &[("GHRM_GROUP", FIREWALL_GROUP)]);
            let enforced = state.is_ok_and(|s| !s.contains("rules=0") && !s.contains("profiles=0") && s.contains(&format!("{})", account.sid)));
            let detail = format!(
                "Windows Firewall lets only DNS, HTTP and HTTPS leave this computer as {}; it applies while a firewall profile is on",
                account.name
            );
            controls.push(control("Outbound network", enforced, detail));
        }
        controls
    }

    fn missing_dependencies(&self, _: Option<&Request>) -> Result<Vec<String>> {
        Ok(vec![])
    }

    fn install_dependencies(&self, _: &CancellationToken, _: &[String]) -> Result<()> {
        Ok(())
    }

    fn stage(&self, cancel: &CancellationToken, dir: &str, asset: &Asset) -> Result<()> {
        stage_into(cancel, dir, asset)?;
        Ok(protect(dir, &[])?)
    }

    fn run_as(&self, cancel: &CancellationToken, account: &Account, dir: &str, env: &[String], program: &str, args: &[&str]) -> Result<String, Failed> {
        run_as(cancel, account, dir, env, program, args)
    }

    fn install_service(&self, record: &Record, account: &Account) -> Result<()> {
        ensure_right(account, SERVICE_LOGON)?;
        let password = new_password(account)?;
        register_event_source()?;
        pin_tool_cache(record, account).context("could not set the runner's tool cache")?;
        let manager = Manager::connect(SC_MANAGER_ALL_ACCESS)?;
        let service = manager.install(&service_name(&record.request.name), &service_setup(record, account, password))?;
        let _ = service.restart_on_failure();
        service.stop()?; // one that runs keeps its old settings until then
        service.start()?;
        self.limit_service(record)
    }

    fn limits_each_start(&self) -> bool {
        true
    }

    /// Children join with their parent, so the service goes first, then what it started before that.
    fn limit_service(&self, record: &Record) -> Result<()> {
        let request = &record.request;
        let Some(service) = open_service(&service_name(&request.name))?.filter(|_| request.is_limited()) else { return Ok(()) };
        let main = service.process()?;
        if main == 0 {
            return Ok(());
        }
        let job = limited_job(request.cpu_percent, request.memory_mb)?;
        let join = |pid| if in_job(pid)? { Ok(()) } else { join_job(&job, pid) }; // a limited one stays where it is
        join(main).context("could not limit the runner service")?;
        let all = processes()?;
        let mut family = vec![main];
        let mut next = 0;
        while let Some(parent) = family.get(next).copied() {
            for (pid, _, _) in all.iter().filter(|(pid, from, _)| *from == parent && !family.contains(pid)).collect::<Vec<_>>() {
                family.push(*pid);
                let _ = join(*pid); // one that just ended needs no limit
            }
            next += 1;
        }
        Ok(())
    }

    fn remove_service(&self, name: &str) -> Result<()> {
        let Some(service) = open_service(name)? else { return Ok(()) };
        service.stop()?;
        service.delete()?;
        drop(service);
        // Windows keeps it until every program that looks at it, such as a monitor, has let go.
        for _ in 0..40 {
            if !matches!(open_service(name), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        Ok(())
    }

    fn schedule_maintenance(&self, command: Option<&[String]>) -> Result<()> {
        const NAME: &str = "GitHub Runner Manager maintenance";
        let (script, env) = match command {
            Some([program, args @ ..]) => (
                "$ErrorActionPreference = 'Stop'
$action = New-ScheduledTaskAction -Execute ('\"' + $env:PROGRAM + '\"') -Argument $env:ARGUMENTS
$hourly = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(5) -RepetitionInterval (New-TimeSpan -Hours 1)
# A runner service logs this event as it starts; its limits are set then.
$started = New-CimInstance -ClientOnly -CimClass (Get-CimClass -Namespace Root/Microsoft/Windows/TaskScheduler -ClassName MSFT_TaskEventTrigger)
$started.Enabled = $true
$started.Subscription = '<QueryList><Query Id=\"0\" Path=\"Application\"><Select Path=\"Application\">*[System[Provider[@Name=`ActionsRunnerService`]]]</Select></Query></QueryList>'.Replace('`', [string][char]39)
$settings = New-ScheduledTaskSettingsSet -MultipleInstances Queue -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
Register-ScheduledTask -TaskName $env:TASK -Action $action -Trigger $hourly, $started -Settings $settings -User 'S-1-5-18' -RunLevel Highest -Force | Out-Null",
                [("TASK", NAME.to_owned()), ("PROGRAM", program.clone()), ("ARGUMENTS", args.join(" "))],
            ),
            _ => (
                "$ErrorActionPreference = 'Stop'
if (Get-ScheduledTask -TaskName $env:TASK -ErrorAction SilentlyContinue) { Unregister-ScheduledTask -TaskName $env:TASK -Confirm:$false }",
                [("TASK", NAME.to_owned()), ("PROGRAM", String::new()), ("ARGUMENTS", String::new())],
            ),
        };
        let env = env.each_ref().map(|(name, value)| (*name, value.as_str()));
        powershell(&CancellationToken::new(), script, &env).map(drop).map_err(|e| anyhow!("could not schedule maintenance: {}", e.brief(4)))
    }

    fn control_service(&self, name: &str, action: &str) -> Result<()> {
        let service = open_service(name)?.context("the runner service is not installed; use repair")?;
        match action {
            "start" => service.start()?,
            "stop" => service.stop()?,
            "restart" => {
                service.stop()?;
                service.start()?;
            }
            "enable" | "disable" => service.set_start(action == "enable")?,
            _ => bail!("unknown service action"),
        }
        Ok(())
    }

    /// Asks for query rights only, so it works without administrator rights.
    fn service_state(&self, name: &str) -> Result<ServiceState> {
        let manager = Manager::connect(SC_MANAGER_CONNECT)?;
        let Some(service) = manager.open(name, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)? else { return Ok(ServiceState::default()) };
        let running = [SERVICE_RUNNING, SERVICE_START_PENDING].contains(&service.state()?);
        Ok(ServiceState { installed: true, running, start_at_boot: service.config()?.1, busy: false })
    }

    /// Looks for this runner's job worker: a Runner.Worker.exe started from the
    /// runner's own folder, so runners sharing an account are told apart.
    fn busy(&self, record: &Record, _: &Account) -> Result<bool> {
        let folder = install_dir(&record.request.name);
        for (pid, _, program) in processes()? {
            if program.eq_ignore_ascii_case("Runner.Worker.exe") {
                let worker = open_process(pid).and_then(|p| process_image(&p)).context("a job worker could not be inspected")?;
                if within(&worker, &folder) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn logs(&self, record: &Record, lines: usize) -> Result<String> {
        let logs = files(&join(&install_dir(&record.request.name), "_diag"), "Runner_", ".log");
        Ok(match logs.last() {
            None => "No runner diagnostic log yet.".into(),
            Some(newest) => format!("--- {} ---\n{}", file_name(newest), last_lines(&read_end(newest, 4 << 20)?, lines)),
        })
    }
}

/// What the tests look at or set up around the public functions.
#[cfg(test)]
pub(super) mod checks {
    use super::*;
    pub(in crate::runners) use winapi::{in_job, join_job, limited_job, unload_hives};
    use windows_sys::Win32::Security::Cryptography::CryptUnprotectData;
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_USERS, KEY_READ, RegOpenKeyExW};
    use windows_sys::Win32::UI::Shell::{LoadUserProfileW, PROFILEINFOW};

    pub(in crate::runners) fn unseal(sealed: &[u8]) -> io::Result<Vec<u8>> {
        let mut data = sealed.to_vec();
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() };
        let mut plain = CRYPT_INTEGER_BLOB::default();
        // SAFETY: input refers to data, and plain receives an allocation.
        unsafe {
            check(CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut plain))?;
            let _free = winapi::Local(plain.pbData.cast());
            Ok(std::slice::from_raw_parts(plain.pbData, plain.cbData as usize).to_vec())
        }
    }

    pub(in crate::runners) fn rights(account: &Account) -> Vec<String> {
        account_rights(&Sid::parse(&account.sid).unwrap()).unwrap()
    }

    pub(in crate::runners) fn set_right(account: &Account, right: &str, add: bool) {
        let sid = Sid::parse(&account.sid).unwrap();
        if add { add_rights(&sid, &[right]) } else { remove_rights(&sid, Some(&[right])) }.unwrap();
    }

    pub(in crate::runners) fn hive_loaded(name: &str) -> bool {
        registry_key(HKEY_USERS, name).unwrap()
    }

    pub(in crate::runners) fn install_service_without_start(record: &Record, account: &Account) -> Result<()> {
        ensure_right(account, SERVICE_LOGON)?;
        let setup = service_setup(record, account, new_password(account)?);
        Manager::connect(SC_MANAGER_ALL_ACCESS)?.install(&service_name(&record.request.name), &setup)?.restart_on_failure()?;
        Ok(())
    }

    /// Loads an account's profile as the service manager does for a runner
    /// service, and keeps a key in its hive open. Nothing is closed, on purpose.
    pub(in crate::runners) fn hold_profile(account: &Account) {
        ensure_right(account, SERVICE_LOGON).unwrap();
        let token = logon_service(&account.name, &new_password(account).unwrap()).unwrap();
        let mut name = wide(&account.name);
        let mut profile = PROFILEINFOW { dwSize: size_of::<PROFILEINFOW>() as u32, dwFlags: 1, lpUserName: name.as_mut_ptr(), ..Default::default() }; // PI_NOUI
        let mut key: HKEY = null_mut();
        // SAFETY: the structure and texts outlive the calls.
        unsafe {
            check(LoadUserProfileW(token.as_raw_handle(), &mut profile)).unwrap();
            winapi::code(RegOpenKeyExW(HKEY_USERS, wide(&format!(r"{}\Software", account.sid)).as_ptr(), 0, KEY_READ, &mut key)).unwrap();
        }
    }
}
