//! Permissions of files and folders, read and written as SDDL text.
use super::winapi::{Local, NO_LUID, Sid, attributes, check, code, is, sid_text, text_at, wide};
use anyhow::{Result, bail};
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GENERIC_ALL, GENERIC_WRITE};
use windows_sys::Win32::Security::Authorization::{
    AUTHZ_ACCESS_REPLY, AUTHZ_ACCESS_REQUEST, AUTHZ_CLIENT_CONTEXT_HANDLE, AUTHZ_RESOURCE_MANAGER_HANDLE, AUTHZ_RM_FLAG_NO_AUDIT, AuthzAccessCheck,
    AuthzFreeContext, AuthzFreeResourceManager, AuthzInitializeContextFromSid, AuthzInitializeResourceManager,
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetNamedSecurityInfoW,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorDacl, GetSecurityDescriptorOwner,
    INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{CreateDirectoryW, DELETE, FILE_APPEND_DATA, FILE_DELETE_CHILD, FILE_WRITE_DATA, WRITE_DAC, WRITE_OWNER};
use windows_sys::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, MAXIMUM_ALLOWED};

const SYSTEM: &str = "S-1-5-18";
pub const ADMINISTRATORS: &str = "S-1-5-32-544";
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// Read, write, execute and delete.
pub const MODIFY: &str = "0x1301bf";
/// Read and execute.
pub const READ: &str = "0x1200a9";

const SYSTEM_FULL: &str = "(A;OICI;FA;;;SY)";
const ADMINISTRATORS_FULL: &str = "(A;OICI;FA;;;BA)";

pub const WRITE_FILE: u32 = FILE_WRITE_DATA | FILE_APPEND_DATA | DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_WRITE | GENERIC_ALL;
/// In a folder: adding files (a planted DLL in the app's folder) or replacing
/// what is there.
pub const WRITE_OWN_FOLDER: u32 = WRITE_FILE | FILE_DELETE_CHILD;
/// Above it: creating new entries is harmless, replacing existing ones is not.
pub const WRITE_FOLDER_ABOVE: u32 = FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_ALL;

/// Accounts that may own and change the manager's files.
pub fn is_trusted(sid: &str) -> bool {
    [SYSTEM, ADMINISTRATORS, TRUSTED_INSTALLER].contains(&sid)
}

pub struct Descriptor(Local);

impl Descriptor {
    pub fn parse(sddl: &str) -> io::Result<Descriptor> {
        let mut descriptor = null_mut();
        // SAFETY: the text is NUL-terminated and descriptor receives an allocation.
        check(unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(sddl).as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) })?;
        Ok(Descriptor(Local(descriptor)))
    }

    /// The owner and DACL of a file or folder.
    pub fn of(path: &str) -> io::Result<Descriptor> {
        let what = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
        let mut descriptor = null_mut();
        // SAFETY: the path is NUL-terminated and descriptor receives an allocation.
        let result = unsafe { GetNamedSecurityInfoW(wide(path).as_ptr(), SE_FILE_OBJECT, what, null_mut(), null_mut(), null_mut(), null_mut(), &mut descriptor) };
        code(result)?;
        Ok(Descriptor(Local(descriptor)))
    }

    /// For creating an object with this descriptor, which must outlive them.
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        attributes(self.0.0)
    }

    pub fn owner(&self) -> io::Result<String> {
        let (mut owner, mut defaulted) = (null_mut(), 0);
        // SAFETY: owner points into this descriptor, which is alive.
        unsafe {
            check(GetSecurityDescriptorOwner(self.0.0, &mut owner, &mut defaulted))?;
            sid_text(owner)
        }
    }

    /// The access list, null when everyone may do everything.
    fn dacl(&self) -> io::Result<*mut ACL> {
        let (mut present, mut dacl, mut defaulted) = (0, null_mut(), 0);
        // SAFETY: dacl points into this descriptor.
        check(unsafe { GetSecurityDescriptorDacl(self.0.0, &mut present, &mut dacl, &mut defaulted) })?;
        Ok(if present == 0 { null_mut() } else { dacl })
    }

    fn sddl(&self) -> io::Result<String> {
        let mut text = null_mut();
        // SAFETY: the descriptor is alive and text receives an allocation.
        unsafe {
            check(ConvertSecurityDescriptorToStringSecurityDescriptorW(self.0.0, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut text, null_mut()))?;
            let _free = Local(text.cast());
            Ok(text_at(text))
        }
    }
}

pub fn owner_of(path: &str) -> io::Result<String> {
    Descriptor::of(path)?.owner()
}

/// Splits SDDL text into the flags of its DACL (P is protected) and entries.
pub(in crate::runners) fn dacl_parts(sddl: &str) -> (&str, Vec<&str>) {
    let Some((_, rest)) = sddl.split_once("D:") else { return ("", vec![]) };
    let Some(start) = rest.find('(') else { return (rest.split(':').next().unwrap_or_default(), vec![]) };
    let (flags, mut rest) = rest.split_at(start);
    let mut entries = vec![];
    while rest.starts_with('(')
        && let Some(end) = rest.find(')')
    {
        entries.push(&rest[..=end]);
        rest = &rest[end + 1..];
    }
    (flags, entries)
}

/// The type, flags and SID of an entry.
fn entry_fields(entry: &str) -> (&str, &str, &str) {
    let fields: Vec<_> = entry.trim_matches(['(', ')']).split(';').collect();
    if let [kind, flags, _, _, _, sid, ..] = fields[..] { (kind, flags, sid) } else { ("", "", "") }
}

pub(in crate::runners) fn is_inherited(entry: &str) -> bool {
    entry_fields(entry).1.contains("ID")
}

/// The entries sid has, and all the others.
pub(in crate::runners) fn entries_for<S: AsRef<str>>(entries: Vec<S>, sid: &str) -> (Vec<S>, Vec<S>) {
    entries.into_iter().partition(|e| entry_fields(e.as_ref()).2.eq_ignore_ascii_case(sid))
}

/// A path's own (not inherited) entries, and whether its DACL is protected.
pub fn explicit_entries(path: &str) -> io::Result<(Vec<String>, bool)> {
    let sddl = Descriptor::of(path)?.sddl()?;
    let (flags, entries) = dacl_parts(&sddl);
    Ok((entries.into_iter().filter(|e| !is_inherited(e)).map(str::to_owned).collect(), flags.contains('P')))
}

/// Replaces a path's own entries; Windows recomputes inherited ones and passes
/// inheritable changes on to what is below.
pub fn set_explicit_entries<S: AsRef<str>>(path: &str, entries: &[S], protected: bool) -> io::Result<()> {
    let (deny, allow): (Vec<&str>, Vec<&str>) = entries.iter().map(AsRef::as_ref).partition(|e| entry_fields(e).0 == "D");
    let (flag, mode) = if protected { ("P", PROTECTED_DACL_SECURITY_INFORMATION) } else { ("", UNPROTECTED_DACL_SECURITY_INFORMATION) };
    let descriptor = Descriptor::parse(&format!("D:{flag}{}{}", deny.concat(), allow.concat()))?;
    let dacl = descriptor.dacl()?;
    if dacl.is_null() {
        return Err(io::Error::other("refusing to open a path to everyone")); // what a missing list would do
    }
    // SAFETY: dacl points into the descriptor, which outlives the call.
    code(unsafe { SetNamedSecurityInfoW(wide(path).as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | mode, null_mut(), null_mut(), dacl, null()) })
}

pub fn allow(sid: &str, mask: &str) -> String {
    format!("(A;OICI;{mask};;;{sid})")
}

/// Gives a path a protected DACL that everything below inherits: SYSTEM and
/// administrators may do everything, and more adds to that.
pub fn protect(path: &str, more: &[&str]) -> io::Result<()> {
    set_explicit_entries(path, &[&[SYSTEM_FULL, ADMINISTRATORS_FULL], more].concat(), true)
}

/// Makes a folder that is private from the start, so no one can open it
/// between creation and a change of its DACL. An existing folder must already
/// belong to an administrator.
pub fn create_protected(path: &str, more: &str) -> Result<()> {
    let descriptor = Descriptor::parse(&format!("O:BAD:P{SYSTEM_FULL}{ADMINISTRATORS_FULL}{more}"))?;
    // SAFETY: the path and the descriptor outlive the call.
    match check(unsafe { CreateDirectoryW(wide(path).as_ptr(), &descriptor.attributes()) }) {
        Err(e) if is(&e, ERROR_ALREADY_EXISTS) => {
            if !is_trusted(&owner_of(path)?) {
                bail!("{path} already exists and belongs to another account; an administrator must delete it first");
            }
            Ok(())
        }
        other => Ok(other?),
    }
}

/// Names an account other than SYSTEM, Administrators, TrustedInstaller or
/// also that owns path or can change it as mask describes.
pub fn replaceable_by(path: &str, mask: u32, also: &str) -> io::Result<Option<String>> {
    let trusted = |sid: &str| is_trusted(sid) || sid.eq_ignore_ascii_case(also);
    let descriptor = Descriptor::of(path)?;
    let owner = descriptor.owner()?;
    if !trusted(&owner) {
        return Ok(Some(owner));
    }
    let dacl = descriptor.dacl()?;
    if dacl.is_null() {
        return Ok(Some("everyone".into()));
    }
    // SAFETY: the DACL and its entries lie in the descriptor, which is alive;
    // an entry of this type is an ACCESS_ALLOWED_ACE that a SID ends.
    unsafe {
        for i in 0..u32::from((*dacl).AceCount) {
            let mut entry = null_mut();
            check(GetAce(dacl, i, &mut entry))?;
            let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
            let header = (*entry).Header;
            if u32::from(header.AceType) != ACCESS_ALLOWED_ACE_TYPE || u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
                continue;
            }
            let sid = sid_text((&raw mut (*entry).SidStart).cast())?;
            if !trusted(&sid) && (*entry).Mask & mask != 0 {
                return Ok(Some(sid));
            }
        }
    }
    Ok(None)
}

/// What an account may do to an object with a descriptor, including through
/// its groups, without signing in as it.
pub fn effective_access(sid: &Sid, descriptor: &Descriptor) -> io::Result<u32> {
    struct Manager(AUTHZ_RESOURCE_MANAGER_HANDLE);
    impl Drop for Manager {
        fn drop(&mut self) {
            // SAFETY: opened below.
            unsafe { AuthzFreeResourceManager(self.0) };
        }
    }
    struct Client(AUTHZ_CLIENT_CONTEXT_HANDLE);
    impl Drop for Client {
        fn drop(&mut self) {
            // SAFETY: opened below.
            unsafe { AuthzFreeContext(self.0) };
        }
    }
    let (mut manager, mut client) = (Default::default(), Default::default());
    let (mut granted, mut error) = (0, 0);
    let request = AUTHZ_ACCESS_REQUEST { DesiredAccess: MAXIMUM_ALLOWED, ..Default::default() };
    let mut reply = AUTHZ_ACCESS_REPLY { ResultListLength: 1, GrantedAccessMask: &mut granted, SaclEvaluationResults: null_mut(), Error: &mut error };
    // SAFETY: every pointer refers to something that outlives the calls.
    unsafe {
        check(AuthzInitializeResourceManager(AUTHZ_RM_FLAG_NO_AUDIT, None, None, None, null(), &mut manager))?;
        let manager = Manager(manager);
        check(AuthzInitializeContextFromSid(0, sid.raw(), manager.0, null(), NO_LUID, null(), &mut client))?;
        let client = Client(client);
        check(AuthzAccessCheck(0, client.0, &request, Default::default(), descriptor.0.0, null(), 0, &mut reply, null_mut()))?;
    }
    Ok(granted)
}
