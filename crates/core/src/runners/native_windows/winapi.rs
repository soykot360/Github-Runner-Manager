//! Windows calls as plain functions: SIDs, account rights, local users,
//! tokens, private desktops and profiles.
use anyhow::{Context, Result, bail};
use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_NONE_MAPPED, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, GetLastError, HANDLE, HLOCAL, LUID, LocalFree, NTSTATUS,
    OBJ_CASE_INSENSITIVE, STATUS_OBJECT_NAME_NOT_FOUND, UNICODE_STRING,
};
use windows_sys::Win32::NetworkManagement::NetManagement::{
    LG_INCLUDE_INDIRECT, LOCALGROUP_MEMBERS_INFO_0, LOCALGROUP_USERS_INFO_0, MAX_PREFERRED_LENGTH, NERR_UserNotFound as USER_NOT_FOUND, NetApiBufferFree, NetLocalGroupAddMembers, NetLocalGroupDelMembers, NetUserAdd, NetUserDel, NetUserGetLocalGroups,
    NetUserSetInfo, UF_DONT_EXPIRE_PASSWD, UF_PASSWD_CANT_CHANGE, UF_SCRIPT, USER_INFO_1, USER_INFO_1003, USER_PRIV_USER,
};
use windows_sys::Win32::Security::Authentication::Identity::{
    LSA_HANDLE, LSA_OBJECT_ATTRIBUTES, LSA_UNICODE_STRING, LsaAddAccountRights, LsaClose, LsaEnumerateAccountRights, LsaFreeMemory, LsaNtStatusToWinError,
    LsaOpenPolicy, LsaRemoveAccountRights, POLICY_CREATE_ACCOUNT, POLICY_LOOKUP_NAMES,
};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
use windows_sys::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LOGON32_LOGON_SERVICE, LOGON32_PROVIDER_DEFAULT, LogonUserW, LookupAccountNameW, LookupAccountSidW,
    LookupPrivilegeValueW, PSID, SE_PRIVILEGE_ENABLED, SECURITY_ATTRIBUTES, SID_NAME_USE, TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_GROUPS,
    TOKEN_INFORMATION_CLASS, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenLogonSid, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::STANDARD_RIGHTS_REQUIRED;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_CPU_RATE_CONTROL_ENABLE, JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION, JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectCpuRateControlInformation, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::Registry::{HKEY, HKEY_USERS, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegGetValueW, RegOpenKeyExW};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, CloseWindowStation, CreateDesktopW, CreateWindowStationW, GetProcessWindowStation, HDESK, HWINSTA, SetProcessWindowStation,
};
use windows_sys::Win32::System::SystemServices::REG_FORCE_UNLOAD;
use windows_sys::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessWithTokenW, GetActiveProcessorCount, GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_INFORMATION,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE, QueryFullProcessImageNameW, STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows_sys::Win32::UI::Shell::{DeleteProfileW, SHGetKnownFolderPath};
use windows_sys::Win32::UI::WindowsAndMessaging::{CWF_CREATE_ONLY, SW_HIDE, WINSTA_ALL_ACCESS};
use windows_sys::core::GUID;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Text up to its NUL.
///
/// # Safety
/// `text` is null or points to a NUL-terminated string.
pub unsafe fn text_at(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: the caller promises a NUL ends the string.
    unsafe {
        let length = (0..).take_while(|i| *text.add(*i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
    }
}

pub fn text_in(buffer: &[u16]) -> String {
    String::from_utf16_lossy(buffer.split(|c| *c == 0).next().unwrap_or_default())
}

/// The result of a call that sets the last error when it returns 0.
pub fn check(done: i32) -> io::Result<()> {
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The result of a call that returns its error code.
pub fn code(error: u32) -> io::Result<()> {
    if error == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(error as i32)) }
}

pub fn is(error: &io::Error, code: u32) -> bool {
    error.raw_os_error() == Some(code as i32)
}

/// Memory a Windows call left for LocalFree.
pub struct Local(pub HLOCAL);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: the pointer came from a call that says to free it so.
        unsafe { LocalFree(self.0) };
    }
}

// SIDs and names.

pub struct Sid(Local);

impl Sid {
    pub fn parse(text: &str) -> io::Result<Sid> {
        let mut sid = null_mut();
        // SAFETY: the text is NUL-terminated and sid receives an allocation.
        check(unsafe { ConvertStringSidToSidW(wide(text).as_ptr(), &mut sid) })?;
        Ok(Sid(Local(sid)))
    }

    pub fn raw(&self) -> PSID {
        self.0.0
    }
}

/// # Safety
/// `sid` points to a valid SID.
pub unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: the caller promises a valid SID; text receives an allocation.
    unsafe {
        check(ConvertSidToStringSidW(sid, &mut text))?;
        let _free = Local(text.cast());
        Ok(text_at(text))
    }
}

/// The SID and kind of a name, or none when nothing has it.
pub fn lookup_name(name: &str) -> io::Result<Option<(String, SID_NAME_USE)>> {
    let mut sid = [0u64; 9]; // the largest SID has 68 bytes
    let mut domain = [0u16; 256];
    let (mut size, mut length, mut kind) = (size_of_val(&sid) as u32, domain.len() as u32, 0);
    // SAFETY: the sizes match the buffers.
    let found = check(unsafe { LookupAccountNameW(null(), wide(name).as_ptr(), sid.as_mut_ptr().cast(), &mut size, domain.as_mut_ptr(), &mut length, &mut kind) });
    match found {
        // SAFETY: the call filled in the SID.
        Ok(()) => Ok(Some((unsafe { sid_text(sid.as_mut_ptr().cast()) }?, kind))),
        Err(e) if is(&e, ERROR_NONE_MAPPED) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The domain (this computer's name for local accounts) and name of a SID.
pub fn lookup_sid(sid: &str) -> io::Result<(String, String)> {
    let sid = Sid::parse(sid)?;
    let (mut name, mut domain) = ([0u16; 257], [0u16; 257]);
    let (mut name_length, mut domain_length, mut kind) = (name.len() as u32, domain.len() as u32, 0);
    // SAFETY: the sizes match the buffers.
    check(unsafe { LookupAccountSidW(null(), sid.raw(), name.as_mut_ptr(), &mut name_length, domain.as_mut_ptr(), &mut domain_length, &mut kind) })?;
    Ok((text_in(&domain), text_in(&name)))
}

/// The SIDs of the local groups an account is in, also through other groups.
/// Local accounts are named without this computer's name.
pub fn local_groups(name: &str) -> io::Result<Vec<String>> {
    let (mut found, mut count, mut total) = (null_mut(), 0, 0);
    // SAFETY: found receives an allocation that NetApiBufferFree releases.
    let names: Vec<String> = unsafe {
        code(NetUserGetLocalGroups(null(), wide(name).as_ptr(), 0, LG_INCLUDE_INDIRECT, &mut found, MAX_PREFERRED_LENGTH, &mut count, &mut total))?;
        let entries = found.cast::<LOCALGROUP_USERS_INFO_0>();
        let names = (0..count as usize).map(|i| text_at((*entries.add(i)).lgrui0_name)).collect();
        NetApiBufferFree(found.cast());
        names
    };
    names.iter().filter_map(|n| lookup_name(n).transpose()).map(|r| r.map(|(sid, _)| sid)).collect()
}

/// Adds an account to a group of this computer, or takes it out.
pub fn change_member(group: &str, sid: &Sid, add: bool) -> io::Result<()> {
    let member = LOCALGROUP_MEMBERS_INFO_0 { lgrmi0_sid: sid.raw() };
    let change = if add { NetLocalGroupAddMembers } else { NetLocalGroupDelMembers };
    // SAFETY: the name and the one member are valid for the call.
    code(unsafe { change(null(), wide(group).as_ptr(), 0, (&raw const member).cast(), 1) })
}

pub fn known_folder(id: &GUID) -> Option<String> {
    let mut path = null_mut();
    // SAFETY: path receives an allocation that CoTaskMemFree releases, also after a failure.
    unsafe {
        let result = SHGetKnownFolderPath(id, 0, null_mut(), &mut path);
        let text = text_at(path);
        CoTaskMemFree(path.cast());
        (result == 0).then_some(text)
    }
}

/// A text value; Windows fills in the variables of an expandable one.
pub fn registry_text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: the size matches the buffer.
    let result = unsafe { RegGetValueW(root, wide(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), buffer.as_mut_ptr().cast(), &mut size) };
    (result == 0).then(|| text_in(&buffer))
}

/// Whether a registry key exists.
pub fn registry_key(root: HKEY, key: &str) -> io::Result<bool> {
    let mut opened = null_mut();
    // SAFETY: opened receives a handle that RegCloseKey releases.
    match code(unsafe { RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_READ, &mut opened) }) {
        Ok(()) => {
            // SAFETY: the key was opened above.
            unsafe { RegCloseKey(opened) };
            Ok(true)
        }
        Err(e) if is(&e, ERROR_FILE_NOT_FOUND) => Ok(false),
        Err(e) => Err(e),
    }
}

// Rights of the local security authority, such as SeServiceLogonRight.

struct Policy(LSA_HANDLE);

impl Drop for Policy {
    fn drop(&mut self) {
        // SAFETY: LsaOpenPolicy opened it.
        unsafe { LsaClose(self.0) };
    }
}

fn status(status: NTSTATUS) -> io::Result<()> {
    // SAFETY: a plain conversion.
    if status == 0 { Ok(()) } else { code(unsafe { LsaNtStatusToWinError(status) }) }
}

fn policy() -> io::Result<Policy> {
    let attributes = LSA_OBJECT_ATTRIBUTES { Length: size_of::<LSA_OBJECT_ATTRIBUTES>() as u32, ..Default::default() };
    let mut handle = LSA_HANDLE::default();
    // SAFETY: the attributes outlive the call and handle receives the policy.
    status(unsafe { LsaOpenPolicy(null(), &attributes, (POLICY_LOOKUP_NAMES | POLICY_CREATE_ACCOUNT) as u32, &mut handle) })?;
    Ok(Policy(handle))
}

fn with_rights<T>(rights: &[&str], call: impl FnOnce(&[LSA_UNICODE_STRING]) -> T) -> T {
    let mut names: Vec<Vec<u16>> = rights.iter().map(|r| wide(r)).collect();
    let as_lsa = |name: &mut Vec<u16>| {
        let size = (name.len() * 2) as u16;
        LSA_UNICODE_STRING { Length: size - 2, MaximumLength: size, Buffer: name.as_mut_ptr() }
    };
    let strings: Vec<_> = names.iter_mut().map(as_lsa).collect();
    call(&strings)
}

pub fn add_rights(sid: &Sid, rights: &[&str]) -> io::Result<()> {
    let policy = policy()?;
    // SAFETY: the policy, SID and strings outlive the call.
    status(with_rights(rights, |r| unsafe { LsaAddAccountRights(policy.0, sid.raw(), r.as_ptr(), r.len() as u32) }))
}

/// Takes rights back; none means every right the account has.
pub fn remove_rights(sid: &Sid, rights: Option<&[&str]>) -> io::Result<()> {
    let policy = policy()?;
    // SAFETY: the policy, SID and strings outlive the call.
    let result = with_rights(rights.unwrap_or_default(), |r| unsafe {
        LsaRemoveAccountRights(policy.0, sid.raw(), rights.is_none().into(), if rights.is_some() { r.as_ptr() } else { null() }, r.len() as u32)
    });
    if result == STATUS_OBJECT_NAME_NOT_FOUND { Ok(()) } else { status(result) }
}

pub fn account_rights(sid: &Sid) -> io::Result<Vec<String>> {
    let policy = policy()?;
    let (mut list, mut count) = (null_mut(), 0);
    // SAFETY: list receives an allocation that LsaFreeMemory releases.
    unsafe {
        let result = LsaEnumerateAccountRights(policy.0, sid.raw(), &mut list, &mut count);
        if result == STATUS_OBJECT_NAME_NOT_FOUND {
            return Ok(vec![]);
        }
        status(result)?;
        let name = |r: &LSA_UNICODE_STRING| String::from_utf16_lossy(std::slice::from_raw_parts(r.Buffer, usize::from(r.Length / 2)));
        let rights = std::slice::from_raw_parts(list, count as usize).iter().map(name).collect();
        LsaFreeMemory(list.cast());
        Ok(rights)
    }
}

// Local users.

pub fn add_user(name: &str, password: &str, comment: &str) -> io::Result<()> {
    let (mut name, mut password, mut comment) = (wide(name), wide(password), wide(comment));
    let user = USER_INFO_1 {
        usri1_name: name.as_mut_ptr(),
        usri1_password: password.as_mut_ptr(),
        usri1_priv: USER_PRIV_USER,
        usri1_comment: comment.as_mut_ptr(),
        usri1_flags: UF_SCRIPT | UF_DONT_EXPIRE_PASSWD | UF_PASSWD_CANT_CHANGE,
        ..Default::default()
    };
    // SAFETY: every pointer refers to a buffer that outlives the call.
    code(unsafe { NetUserAdd(null(), 1, (&raw const user).cast(), null_mut()) })
}

pub fn delete_user(name: &str) -> io::Result<()> {
    // SAFETY: the name is NUL-terminated.
    match unsafe { NetUserDel(null(), wide(name).as_ptr()) } {
        USER_NOT_FOUND => Ok(()),
        error => code(error),
    }
}

pub fn set_password(name: &str, password: &str) -> io::Result<()> {
    let mut password = wide(password);
    let user = USER_INFO_1003 { usri1003_password: password.as_mut_ptr() };
    // SAFETY: every pointer refers to a buffer that outlives the call.
    code(unsafe { NetUserSetInfo(null(), wide(name).as_ptr(), 1003, (&raw const user).cast(), null_mut()) })
}

/// Deletes an account's profile. The service manager loads a service account's
/// profile and leaves it loaded after the service stops, its keys held by
/// system services for 20 minutes or more, so a held profile is unloaded.
pub fn delete_profile(sid: &str) -> Result<()> {
    for attempt in 0.. {
        // SAFETY: the SID is NUL-terminated.
        let Err(e) = check(unsafe { DeleteProfileW(wide(sid).as_ptr(), null(), null()) }) else { break };
        if is(&e, ERROR_FILE_NOT_FOUND) || is(&e, ERROR_PATH_NOT_FOUND) {
            break;
        }
        if !is(&e, ERROR_SHARING_VIOLATION) || attempt >= 60 {
            return Err(e).context("could not delete the account's profile");
        }
        if attempt == 0 {
            unload_hives(sid)?;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root: HANDLE,
    name: *const UNICODE_STRING,
    attributes: u32,
    descriptor: *const c_void,
    quality: *const c_void,
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtUnloadKey2(key: *const ObjectAttributes, flags: u32) -> NTSTATUS;
}

/// Unloads an account's registry hives even while other processes hold keys in
/// them, as Windows does at logoff; those keys then fail. Only for an account
/// being deleted, after its runner stopped.
pub fn unload_hives(sid: &str) -> Result<()> {
    let failed = || format!("could not unload the profile of {sid}");
    let _privileges = Privileges::enable(&["SeBackupPrivilege", "SeRestorePrivilege"]).with_context(failed)?;
    for hive in [format!("{sid}_Classes"), sid.to_owned()] {
        // Windows answers "invalid parameter" for a hive that is not loaded,
        // as for real mistakes, so only loaded ones are unloaded.
        if !registry_key(HKEY_USERS, &hive).with_context(failed)? {
            continue;
        }
        let mut path = wide(&format!(r"\Registry\User\{hive}"));
        let size = (path.len() * 2) as u16;
        let name = UNICODE_STRING { Length: size - 2, MaximumLength: size, Buffer: path.as_mut_ptr() };
        let key = ObjectAttributes {
            length: size_of::<ObjectAttributes>() as u32,
            root: null_mut(),
            name: &name,
            attributes: OBJ_CASE_INSENSITIVE,
            descriptor: null(),
            quality: null(),
        };
        // SAFETY: the attributes and the name they point to outlive the call.
        status(unsafe { NtUnloadKey2(&key, REG_FORCE_UNLOAD) }).with_context(failed)?;
    }
    Ok(())
}

/// Privileges this process holds, enabled until this is dropped.
struct Privileges {
    token: OwnedHandle,
    before: Vec<TOKEN_PRIVILEGES>,
}

impl Privileges {
    fn enable(names: &[&str]) -> io::Result<Privileges> {
        // SAFETY: the pseudo handle of this process is always valid.
        let mut enabled = Privileges { token: open_token(unsafe { GetCurrentProcess() }, TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY)?, before: vec![] };
        for name in names {
            let mut wanted = TOKEN_PRIVILEGES { PrivilegeCount: 1, ..Default::default() };
            wanted.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            let (mut before, mut size) = (TOKEN_PRIVILEGES::default(), 0);
            // SAFETY: the structures outlive the calls and the size is before's.
            unsafe {
                check(LookupPrivilegeValueW(null(), wide(name).as_ptr(), &mut wanted.Privileges[0].Luid))?;
                check(AdjustTokenPrivileges(enabled.token.as_raw_handle(), 0, &wanted, size_of::<TOKEN_PRIVILEGES>() as u32, &mut before, &mut size))?;
            }
            enabled.before.push(before); // empty when it was already enabled; a missing privilege shows as the caller's error
        }
        Ok(enabled)
    }
}

impl Drop for Privileges {
    fn drop(&mut self) {
        for before in &self.before {
            // SAFETY: the token is open and before is what Windows reported.
            unsafe { AdjustTokenPrivileges(self.token.as_raw_handle(), 0, before, 0, null_mut(), null_mut()) };
        }
    }
}

// Processes and tokens.

/// Owns a handle a call returned; null means the call failed.
///
/// # Safety
/// `handle` is null or an open handle nothing else closes.
pub unsafe fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the caller promises an open handle of its own.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn open_token(process: HANDLE, access: u32) -> io::Result<OwnedHandle> {
    let mut token = null_mut();
    // SAFETY: token receives a handle that is ours to close.
    unsafe {
        check(OpenProcessToken(process, access, &mut token))?;
        owned(token)
    }
}

fn token_info(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut buffer = vec![0u64; 64]; // more than any class asked for here
    let mut size = 0;
    // SAFETY: the size matches the buffer.
    check(unsafe { GetTokenInformation(token.as_raw_handle(), class, buffer.as_mut_ptr().cast(), size_of_val(&buffer[..]) as u32, &mut size) })?;
    Ok(buffer)
}

fn token_user(token: &OwnedHandle) -> io::Result<String> {
    let info = token_info(token, TokenUser)?;
    // SAFETY: Windows wrote a TOKEN_USER whose SID lies in the same buffer.
    unsafe { sid_text((*info.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// The SID of the logon session a token belongs to.
pub fn logon_sid(token: &OwnedHandle) -> Result<String> {
    let info = token_info(token, TokenLogonSid)?;
    // SAFETY: Windows wrote a TOKEN_GROUPS whose SIDs lie in the same buffer.
    unsafe {
        let groups = &*info.as_ptr().cast::<TOKEN_GROUPS>();
        if groups.GroupCount == 0 {
            bail!("the token has no logon session SID");
        }
        Ok(sid_text(groups.Groups[0].Sid)?)
    }
}

pub fn elevated() -> bool {
    let (mut info, mut size) = (TOKEN_ELEVATION { TokenIsElevated: 0 }, 0);
    // Windows refuses this class with a buffer of any other size.
    let exact = size_of::<TOKEN_ELEVATION>() as u32;
    // SAFETY: the pseudo handle of this process is always valid, and the size matches the buffer.
    unsafe {
        let read = open_token(GetCurrentProcess(), TOKEN_QUERY).and_then(|t| check(GetTokenInformation(t.as_raw_handle(), TokenElevation, (&raw mut info).cast(), exact, &mut size)));
        read.is_ok() && info.TokenIsElevated != 0
    }
}

/// The SID of the account this process runs as.
pub fn current_sid() -> io::Result<String> {
    // SAFETY: the pseudo handle of this process is always valid.
    token_user(&open_token(unsafe { GetCurrentProcess() }, TOKEN_QUERY)?)
}

pub fn open_process(pid: u32) -> io::Result<OwnedHandle> {
    // SAFETY: the returned handle is ours to close.
    unsafe { owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid)) }
}

/// A job object that holds its processes and all they start to these limits, 0 for none, until the last of them ends.
pub fn limited_job(cpu_percent: i64, memory_mb: i64) -> io::Result<OwnedHandle> {
    // SAFETY: the handle is ours to close; each structure outlives its call, which gets its size.
    unsafe {
        let job = owned(CreateJobObjectW(null(), null()))?;
        let handle = job.as_raw_handle();
        if memory_mb > 0 {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION { JobMemoryLimit: memory_mb as usize * (1 << 20), ..Default::default() };
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY;
            check(SetInformationJobObject(handle, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32))?;
        }
        // Counted in hundredths of a percent of all processors.
        let rate = cpu_percent * 100 / i64::from(GetActiveProcessorCount(ALL_PROCESSOR_GROUPS)).max(1);
        if cpu_percent > 0 && rate < 10_000 {
            let limits = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
                ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
                Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: rate.max(1) as u32 },
            };
            check(SetInformationJobObject(handle, JobObjectCpuRateControlInformation, (&raw const limits).cast(), size_of_val(&limits) as u32))?;
        }
        Ok(job)
    }
}

/// Whether a process is in a job object already.
/// shortcut: any job counts, not only one of ours; Windows starts services in none.
pub fn in_job(pid: u32) -> io::Result<bool> {
    // SAFETY: the process handle is ours to close, and inside receives the answer.
    unsafe {
        let process = owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))?;
        let mut inside = 0;
        check(IsProcessInJob(process.as_raw_handle(), null_mut(), &mut inside))?;
        Ok(inside != 0)
    }
}

pub fn join_job(job: &OwnedHandle, pid: u32) -> io::Result<()> {
    // SAFETY: both handles are open during the call, and the process handle is ours to close.
    unsafe {
        let process = owned(OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid))?;
        check(AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()))
    }
}

/// The program a process runs.
pub fn process_image(process: &OwnedHandle) -> io::Result<String> {
    let mut path = vec![0u16; 1 << 15];
    let mut length = path.len() as u32;
    // SAFETY: the length matches the buffer.
    check(unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length) })?;
    Ok(text_in(&path))
}

/// The SID of the account a process runs as.
pub fn process_user(process: &OwnedHandle) -> io::Result<String> {
    token_user(&open_token(process.as_raw_handle(), TOKEN_QUERY)?)
}

/// Signs a local account in as a service would be.
pub fn logon_service(name: &str, password: &str) -> io::Result<OwnedHandle> {
    let mut token = null_mut();
    // SAFETY: the texts are NUL-terminated and token receives a handle of ours.
    unsafe {
        check(LogonUserW(wide(name).as_ptr(), wide(".").as_ptr(), wide(password).as_ptr(), LOGON32_LOGON_SERVICE, LOGON32_PROVIDER_DEFAULT, &mut token))?;
        owned(token)
    }
}

/// Starts a hidden program with a token. environment is a block of
/// NUL-terminated NAME=value texts that an empty one ends.
pub fn start_with_token(token: &OwnedHandle, command: &str, folder: &str, environment: &[u16], desktop: &str) -> io::Result<OwnedHandle> {
    let (mut command, mut desktop) = (wide(command), wide(desktop));
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: desktop.as_mut_ptr(),
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_HIDE as u16,
        ..Default::default()
    };
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: every pointer refers to a buffer that outlives the call; both
    // returned handles are ours to close.
    unsafe {
        check(CreateProcessWithTokenW(
            token.as_raw_handle(),
            0,
            null(),
            command.as_mut_ptr(),
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            environment.as_ptr().cast(),
            wide(folder).as_ptr(),
            &startup,
            &mut started,
        ))?;
        drop(owned(started.hThread));
        owned(started.hProcess)
    }
}

/// A window station and desktop that only SYSTEM, administrators and one logon
/// session may use. A program started as a runner account hangs while
/// initializing without one, and the signed-in user's own desktop must not be
/// shared: runner jobs can change the scripts that run there, which would let
/// them drive that user's windows.
pub struct PrivateDesktop {
    /// As STARTUPINFO names it.
    pub name: String,
    station: HWINSTA,
    desktop: HDESK,
}

impl PrivateDesktop {
    pub fn create(logon: &str) -> io::Result<PrivateDesktop> {
        const DESKTOP_ALL_ACCESS: u32 = 0x1FF | STANDARD_RIGHTS_REQUIRED;
        // The desktop is created on the process's window station, so switching
        // it briefly must not overlap another switch.
        static SWITCH: Mutex<()> = Mutex::new(());
        let descriptor = super::acl::Descriptor::parse(&format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;{logon})"))?;
        let access = descriptor.attributes();
        let name = format!("ghrm-{}", uuid::Uuid::new_v4().simple());
        let _switching = SWITCH.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // SAFETY: names and attributes outlive the calls; what was created is
        // closed when this is dropped, also after a failure.
        unsafe {
            let station = CreateWindowStationW(wide(&name).as_ptr(), CWF_CREATE_ONLY, WINSTA_ALL_ACCESS as u32, &access);
            if station.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut made = PrivateDesktop { name: format!(r"{name}\default"), station, desktop: null_mut() };
            let own = GetProcessWindowStation();
            if own.is_null() {
                return Err(io::Error::last_os_error());
            }
            check(SetProcessWindowStation(station))?;
            made.desktop = CreateDesktopW(wide("default").as_ptr(), null(), null(), 0, DESKTOP_ALL_ACCESS, &access);
            let created = if made.desktop.is_null() { Err(io::Error::last_os_error()) } else { Ok(()) };
            check(SetProcessWindowStation(own)).map_err(|e| io::Error::new(e.kind(), format!("could not restore the window station: {e}")))?;
            created.map(|()| made)
        }
    }
}

impl Drop for PrivateDesktop {
    fn drop(&mut self) {
        // SAFETY: both were opened by create.
        unsafe {
            if !self.desktop.is_null() {
                CloseDesktop(self.desktop);
            }
            CloseWindowStation(self.station);
        }
    }
}

/// The attributes a call takes to create an object with a descriptor.
pub fn attributes(descriptor: *mut c_void) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 }
}

/// No identifier, for calls that take one by value.
pub const NO_LUID: LUID = LUID { LowPart: 0, HighPart: 0 };

/// The error of the call that just failed.
pub fn last_error() -> u32 {
    // SAFETY: reads this thread's last error.
    unsafe { GetLastError() }
}
