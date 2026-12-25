use super::audit::hex;
use super::host::AclSnapshot;
use super::native;
use super::paths::is_clean;
use super::rbac::{AccessPolicy, load_policy, role_operations, save_policy};
use super::record::{Record, WORKSPACE, installed_here, is_missing, list_strict, load_record};
use super::request::{READ_ONLY, READ_WRITE, valid_name};
use super::shared::{Priors, load_added_rights, load_priors, note_added_right, save_priors};
use crate::{json, vault};
use anyhow::{Context, Result, anyhow, bail};
use aws_lc_rs::digest::{SHA256, digest};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use zeroize::Zeroizing;

/// What the manager knows about the runners on this computer: each journal
/// (request, what setup created), the access policy, and per runner user the
/// folder access the manager replaced and the rights it added, which removal
/// needs to undo exactly its own changes. It holds no secrets: registration
/// credentials stay with the runner, so a lost runner is set up again rather
/// than restored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateBackup {
    pub format: String,
    pub created: Timestamp,
    pub host: String,
    pub records: Vec<Record>,
    #[serde(rename = "access_policy")]
    pub policy: AccessPolicy,
    /// By user and path: access before the first grant.
    #[serde(rename = "acl_priors", skip_serializing_if = "BTreeMap::is_empty")]
    pub priors: BTreeMap<String, Priors>,
    /// By user: rights the manager added.
    #[serde(rename = "added_rights", skip_serializing_if = "BTreeMap::is_empty")]
    pub rights: BTreeMap<String, Vec<String>>,
    /// The SHA-256 of a version 1 backup with this field empty. Version 2
    /// files are encrypted and authenticated instead.
    pub checksum: String,
}

/// What a restore did with each runner.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestoreReport {
    pub format: String,
    pub restored: Vec<String>,
    /// Why, by runner.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub skipped: BTreeMap<String, String>,
    /// restored, kept or none.
    #[serde(rename = "access_policy")]
    pub policy: String,
}

/// Checksummed JSON; readable for migration only.
pub(super) const V1: &str = "ghrunner-state/1";
pub(super) const V2: &str = "ghrunner-state/2";
const MAGIC: &[u8] = b"GRMSTATE2";
const HEADER: usize = MAGIC.len() + 16; // and a salt
const SEAL: usize = 28;

/// Bounds the backup's JSON so a restore fits the helper's request limit and
/// the helper's reply, which carries it as an escaped string, fits the
/// client's. A larger one is refused when it is made, not when it is needed.
pub(super) const MAX_BACKUP: usize = super::ipc::MAX_REQUEST / 2 - (64 << 10);

/// Bounds an encrypted backup file.
pub const MAX_STATE_FILE: usize = HEADER + MAX_BACKUP + SEAL;

/// Rights the manager may record and therefore restore.
const KNOWN_RIGHTS: [&str; 1] = ["SeServiceLogonRight"];

const NOT_A_BACKUP: &str = "this is not a runner state backup from this program";

fn sum(backup: &impl Serialize) -> Result<String> {
    Ok(hex(digest(&SHA256, &json::encode(backup)?).as_ref()))
}

impl StateBackup {
    pub(super) fn sum(&self) -> Result<String> {
        sum(&StateBackup { checksum: String::new(), ..self.clone() })
    }
}

pub(super) fn backup_state() -> Result<StateBackup> {
    let records = list_strict()?; // a backup must not silently leave a runner out
    let users: HashSet<_> = records.iter().map(|r| r.request.user.clone()).collect();
    let mut backup =
        StateBackup { format: V2.into(), created: Timestamp::now(), host: native::hostname(), records, policy: load_policy()?, ..StateBackup::default() };
    for user in users {
        let (priors, rights) = (load_priors(&user)?, load_added_rights(&user)?);
        if !priors.is_empty() {
            backup.priors.insert(user.clone(), priors);
        }
        if !rights.is_empty() {
            backup.rights.insert(user, rights);
        }
    }
    let size = json::encode(&backup)?.len();
    if size > MAX_BACKUP {
        bail!("the runner state is {size} bytes, more than a backup can restore ({MAX_BACKUP}); nothing was saved");
    }
    Ok(backup)
}

/// Encrypts and authenticates a backup with a passphrase.
pub fn seal_state_backup(backup: &StateBackup, passphrase: &[u8]) -> Result<Vec<u8>> {
    vault::check_passphrase(passphrase)?;
    if backup.format != V2 {
        bail!("only current runner state backups can be saved");
    }
    let plain = Zeroizing::new(json::encode(backup)?);
    if plain.len() > MAX_BACKUP {
        bail!("the runner state is too large to back up");
    }
    let mut header = [0; HEADER];
    header[..MAGIC.len()].copy_from_slice(MAGIC);
    getrandom::fill(&mut header[MAGIC.len()..])?;
    let key = Zeroizing::new(vault::passphrase_key(passphrase, &header[MAGIC.len()..])?);
    let sealed = vault::seal(&key[..], &plain, &header)?;
    Ok([&header[..], &sealed].concat())
}

/// Whether this is a version 1 file: plain checksummed JSON that needs no
/// passphrase.
pub fn is_legacy_state_backup(data: &[u8]) -> bool {
    data.trim_ascii_start().starts_with(b"{")
}

/// Decrypts a backup file (or reads a version 1 one) and validates it.
/// Nothing on this computer changes.
pub fn open_state_backup(data: &[u8], passphrase: &[u8]) -> Result<StateBackup> {
    if data.len() > MAX_STATE_FILE {
        bail!("the backup is larger than a runner state backup can be");
    }
    let legacy = is_legacy_state_backup(data);
    let opened;
    let plain = if legacy {
        data
    } else {
        vault::check_passphrase(passphrase)?;
        if data.len() < HEADER + SEAL || !data.starts_with(MAGIC) {
            bail!(NOT_A_BACKUP);
        }
        let (header, sealed) = data.split_at(HEADER);
        let key = Zeroizing::new(vault::passphrase_key(passphrase, &header[MAGIC.len()..])?);
        opened = Zeroizing::new(
            vault::open(&key[..], sealed, header)
                .map_err(|_| anyhow!("the passphrase is wrong, or the backup was changed or damaged; nothing was restored"))?,
        );
        opened.as_slice()
    };
    let mut text = serde_json::Deserializer::from_slice(plain);
    let mut value = Value::deserialize(&mut text).map_err(|_| anyhow!(NOT_A_BACKUP))?;
    text.end().map_err(|_| anyhow!("the backup has trailing data; nothing was restored"))?;
    let mut backup: StateBackup = json::decode_strict(value.clone()).map_err(|_| anyhow!(NOT_A_BACKUP))?;
    if legacy != (backup.format == V1) {
        bail!(NOT_A_BACKUP);
    }
    if legacy {
        // The sum covers the file's own text, nulls included. The helper
        // checks again what it is given, so it gets a sum of that.
        value["checksum"] = "".into();
        if backup.checksum != sum(&value)? {
            bail!(CHANGED);
        }
        backup.checksum = backup.sum()?;
    }
    validate(&backup)?;
    Ok(backup)
}

const CHANGED: &str = "the backup was changed or damaged after it was made; nothing was restored";

/// A recorded path: absolute, clean, no control characters. Requested paths
/// were checked against the full rules by validate.
fn recorded_path(path: &str) -> bool {
    is_clean(path) && !path.contains(['\0', '\n', '\r'])
}

/// Checks every entry before anything is applied: formats, checksums, runner
/// settings, names, owners, recorded paths, roles, and that saved permissions
/// and rights belong to a user one of its runners uses.
fn validate(backup: &StateBackup) -> Result<()> {
    match backup.format.as_str() {
        V1 if backup.checksum != backup.sum()? => bail!(CHANGED),
        V1 if !backup.priors.is_empty() || !backup.rights.is_empty() => bail!("a version 1 backup cannot hold saved permissions; nothing was restored"),
        V2 if !backup.checksum.is_empty() => bail!("the backup was changed after it was made; nothing was restored"),
        V1 | V2 => {}
        _ => bail!("{NOT_A_BACKUP}; nothing was restored"),
    }
    match first_problem(backup) {
        Some(what) => bail!("the backup holds {what}; nothing was restored"),
        None => Ok(()),
    }
}

fn first_problem(backup: &StateBackup) -> Option<String> {
    let (mut users, mut names) = (HashSet::new(), HashSet::new());
    for record in &backup.records {
        let name = &record.request.name;
        if !valid_name(name) || record.request.validate().is_err() {
            return Some(format!("an invalid runner journal ({name:?})"));
        }
        if !names.insert(name) {
            return Some(format!("runner {name} twice"));
        }
        users.insert(&record.request.user);
        if record.owner < 0 || (!record.owner_sid.is_empty() && !record.owner_sid.starts_with("S-1-")) {
            return Some(format!("an invalid owner for {name}"));
        }
        if !record.workspace.is_empty() && !recorded_path(&record.workspace) {
            return Some(format!("an invalid workspace for {name}"));
        }
        for grant in &record.grants {
            if ![WORKSPACE, READ_ONLY, READ_WRITE].contains(&grant.access.as_str()) || !recorded_path(&grant.path) {
                return Some(format!("an invalid folder grant for {name}"));
            }
            if !grant.traverse.iter().all(|t| recorded_path(t)) {
                return Some(format!("an invalid traversed folder for {name}"));
            }
        }
    }
    for grant in &backup.policy.grants {
        let known = role_operations(&grant.role).is_some() && ["user", "group"].contains(&grant.kind.as_str());
        if !known || grant.name.is_empty() || grant.id.is_empty() {
            return Some("an invalid role grant".into());
        }
    }
    for (user, priors) in &backup.priors {
        if !users.contains(user) {
            return Some(format!("saved permissions for {user}, whom none of its runners use"));
        }
        let mut paths = priors.keys().chain(priors.values().flat_map(|s: &AclSnapshot| s.files.iter().map(|f| &f.path)));
        if !paths.all(|p| recorded_path(p)) {
            return Some("saved permissions for an invalid path".into());
        }
    }
    for (user, rights) in &backup.rights {
        if !users.contains(user) {
            return Some(format!("rights for {user}, whom none of its runners use"));
        }
        if let Some(unknown) = rights.iter().find(|r| !KNOWN_RIGHTS.contains(&r.as_str())) {
            return Some(format!("an unknown OS right {unknown:?}"));
        }
    }
    None
}

/// Whether the runner's owner is an account on this computer.
fn owner_here(record: &Record) -> bool {
    (record.owner == 0 && record.owner_sid.is_empty()) || record.owner_person().is_some()
}

/// Brings back journals that are missing here, only for runners whose
/// installation still exists on this computer and whose owner is an account
/// here, so a restore never claims host changes that were not made here.
/// Saved permissions and recorded rights are written before the journal that
/// needs them, so an interrupted restore can be run again. Existing journals,
/// permissions and rights are never replaced.
pub(super) fn restore_state(backup: &StateBackup) -> Result<RestoreReport> {
    validate(backup)?;
    let mut report = RestoreReport { format: backup.format.clone(), policy: "none".into(), ..RestoreReport::default() };
    for record in &backup.records {
        let name = &record.request.name;
        match restore_record(backup, record).with_context(|| format!("restoring {name}"))? {
            None => report.restored.push(name.clone()),
            Some(why) => _ = report.skipped.insert(name.clone(), why),
        }
    }
    if !backup.policy.grants.is_empty() {
        report.policy = "kept".into();
        if load_policy()?.grants.is_empty() {
            save_policy(&backup.policy)?;
            report.policy = "restored; run ghrunner access grant again on each role to renew sudo rules".into();
        }
    }
    Ok(report)
}

/// Restores one journal, or says why not.
fn restore_record(backup: &StateBackup, record: &Record) -> Result<Option<String>> {
    let (name, user) = (&record.request.name, &record.request.user);
    let skip = |why: &str| Ok(Some(why.to_owned()));
    match load_record(name) {
        Ok(_) => return skip("already managed here; its journal was kept"),
        Err(e) if !is_missing(&e) => return skip("its journal here is damaged; remove the runner and set it up again"),
        Err(_) => {}
    }
    if !installed_here(name) {
        return skip("not installed on this computer; set it up again");
    }
    if !owner_here(record) {
        return skip("its owner is not an account on this computer");
    }
    let mut priors = load_priors(user)?;
    let saved = backup.priors.get(user);
    let (mut missing, mut added) = (vec![], false);
    for grant in &record.grants {
        let own = (grant.access != WORKSPACE).then_some(&grant.path);
        for path in grant.traverse.iter().chain(own) {
            if priors.contains_key(path) {
                continue;
            }
            match saved.and_then(|s| s.get(path)) {
                Some(snapshot) => {
                    priors.insert(path.clone(), snapshot.clone());
                    added = true;
                }
                None => missing.push(path.as_str()),
            }
        }
    }
    if !missing.is_empty() {
        let missing = missing.join(", ");
        return Ok(Some(if backup.format == V1 {
            format!("a version 1 backup holds no saved permissions for {missing}; make a new backup where they are still on record, or set the runner up again")
        } else {
            format!("this backup has no saved permissions for {missing}, so removal could not restore them")
        }));
    }
    if added {
        save_priors(user, &priors)?;
    }
    for right in backup.rights.get(user).into_iter().flatten() {
        note_added_right(user, right)?;
    }
    record.clone().save()?;
    Ok(None)
}
