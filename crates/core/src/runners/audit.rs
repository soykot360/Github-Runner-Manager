use super::ipc::{HelperRequest, HelperResult};
use super::native;
use super::paths::{exists, file_name, files, join, make_dir};
use super::record::{ensure_state_dir, journal_dir};
use super::request::{RESTRICTED, first_set};
use crate::json;
use anyhow::{Context, Result, bail};
use aws_lc_rs::digest::{SHA256, digest};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};

/// One change the privileged helper made or refused. Entries form a hash
/// chain: each names the hash of the one before it, so editing or deleting an
/// entry breaks every hash after it. Tokens never appear here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditEntry {
    pub seq: i64,
    pub time: Timestamp,
    /// Account name of the person who asked.
    pub actor: String,
    /// Their uid, or SID on Windows.
    pub actor_id: String,
    pub op: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub runner: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// ok or failed.
    pub result: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub prev: String,
    pub hash: String,
}

/// The outcome of checking the chain.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditReport {
    pub entries: i64,
    #[serde(rename = "first_seq")]
    pub first: i64,
    /// Hash of the newest entry; keep a copy to detect a rewritten log.
    pub head: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem: String,
}

pub(super) const ROTATE_BYTES: u64 = 1 << 20; // kept files (at most 21 MiB) fit one helper reply
const KEEP_FILES: usize = 20;
const MAX_LINE: u64 = 1 << 20;

pub(super) fn audit_dir() -> String {
    join(&journal_dir(), "audit")
}

pub(super) fn audit_file() -> String {
    join(&audit_dir(), "audit.log")
}

impl AuditEntry {
    fn digest(&self) -> Result<String> {
        let mut data = format!("{}\n", self.prev).into_bytes();
        data.extend(json::encode(&AuditEntry { hash: String::new(), ..self.clone() })?);
        Ok(crate::hex(digest(&SHA256, &data).as_ref()))
    }
}

/// The operations that change the computer.
const AUDITED: [&str; 22] = [
    "toolchain", "toolchain-all", "jit", "reconfigure", "backup", "restore", "access", "install", "repair", "rename", "register", "clean", "remove", "control",
    "update", "rollback", "deps", "change-user", "edit-user", "schedule-clean", "schedule-backup", "autoscale",
];

/// Appends what a helper request did. A failure to record is returned so the
/// caller can report it; the change itself already happened.
pub(super) fn record_audit(request: &HelperRequest, owner: i64, result: &HelperResult) -> Result<()> {
    if !AUDITED.contains(&request.op.as_str()) || (request.op == "access" && request.action == "list") {
        return Ok(());
    }
    let id = native::owner_id(owner, &native::owner_sid(owner));
    let mut entry = AuditEntry {
        time: Timestamp::now(),
        actor: native::person(&id).map(|p| p.name).unwrap_or_default(),
        actor_id: id,
        op: request.op.clone(),
        runner: request.name.clone(),
        result: if result.error.is_empty() { "ok" } else { "failed" }.into(),
        error: result.error.clone(),
        ..AuditEntry::default()
    };
    let list = |items: &[String]| format!("[{}]", items.join(" "));
    entry.detail = match (request.op.as_str(), &request.request, &request.toolchain, &request.remove) {
        ("install", Some(r), ..) => {
            entry.runner = r.name.clone();
            format!("{} {} as {}, profile {}", r.target.scope, r.target.name, r.user, first_set(&r.profile, RESTRICTED))
        }
        ("reconfigure", Some(r), ..) => format!(
            "target={} jit={} user={} profile={} workspace={:?} ephemeral={} updates={} rootful={} folders={} docker={} boot={} outbound={:?} labels={} group={:?} variables={} cpu={} memory={}",
            r.target.name,
            r.jit,
            r.user,
            first_set(&r.profile, RESTRICTED),
            r.workspace,
            r.ephemeral,
            !r.disable_update,
            r.docker_rootful,
            r.folders.len(),
            r.docker,
            r.start_at_boot,
            r.outbound,
            list(&r.labels),
            r.group,
            r.env.len(),
            r.cpu_percent,
            r.memory_mb
        ),
        ("edit-user", Some(r), ..) => format!("{}: profile={} docker={} rootful={} outbound={:?}", r.user, first_set(&r.profile, RESTRICTED), r.docker, r.docker_rootful, r.outbound),
        ("change-user", Some(r), ..) => format!("to {}{}", if r.create_user { "new user " } else { "" }, r.user),
        ("rename", Some(r), ..) => format!("to {}", r.name),
        (_, _, Some(t), _) => format!("{} {} {} runners={} copy={} purge={}", t.action, t.tool, t.spec, list(&t.runners), t.copy, t.purge),
        ("schedule-clean", ..) => format!("every {} days", request.lines),
        ("schedule-backup", ..) => request.schedule.as_ref().map(|s| format!("every {} days to {}", s.days, s.folder)).unwrap_or_default(),
        ("autoscale", ..) => request.scale.map(|s| format!("{} to {} runners", s.min, s.max)).unwrap_or_default(),
        ("control", ..) => request.action.clone(),
        ("access", ..) => format!("{} {} to {} {}", request.action, request.role, request.kind, request.name),
        ("update", ..) => format!("to {}", first_set(&request.runner_version, "the pinned version")),
        ("remove", _, _, Some(o)) => format!("unregister={} delete_workspace={} delete_user={}", o.unregister, o.delete_workspace, o.delete_user),
        _ => String::new(),
    };
    if request.force || request.remove.as_ref().is_some_and(|o| o.force) {
        entry.detail = format!("{} (forced)", entry.detail).trim().to_owned();
    }
    append_audit(entry)
}

pub(super) fn append_audit(mut entry: AuditEntry) -> Result<()> {
    ensure_state_dir()?;
    for folder in [journal_dir(), audit_dir()] {
        make_dir(&folder, 0o700)?;
        native::secure_journal_dir(&folder, -1)?;
    }
    let mut options = File::options();
    options.read(true).create(true).append(true); // Windows locks no file opened only for appending
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let lock = options.open(join(&audit_dir(), "audit.lock"))?;
    lock.lock()?;
    let last = last_audit()?;
    (entry.seq, entry.prev) = (last.seq + 1, last.hash);
    entry.hash = entry.digest()?;
    if std::fs::metadata(audit_file()).is_ok_and(|i| i.len() > ROTATE_BYTES) {
        fs_err::rename(audit_file(), join(&audit_dir(), &format!("audit-{:012}.log", last.seq)))?;
        prune();
    }
    let mut line = json::encode(&entry)?;
    line.push(b'\n');
    let mut log = options.open(audit_file())?;
    log.write_all(&line)?;
    Ok(log.sync_all()?)
}

/// The log files, oldest first.
fn audit_files() -> Vec<String> {
    let mut all = files(&audit_dir(), "audit-", ".log");
    if exists(&audit_file()) {
        all.push(audit_file());
    }
    all
}

fn prune() {
    let all = audit_files();
    for old in &all[..all.len().saturating_sub(KEEP_FILES + 1)] {
        let _ = std::fs::remove_file(old);
    }
}

fn last_audit() -> Result<AuditEntry> {
    let mut last = AuditEntry::default();
    for path in audit_files().iter().rev().take(2) {
        scan(path, &mut |entry, _| {
            last = entry;
            Ok(())
        })?;
        if last.seq != 0 {
            break;
        }
    }
    Ok(last)
}

fn scan(path: &str, visit: &mut dyn FnMut(AuditEntry, &[u8]) -> Result<()>) -> Result<()> {
    let mut reader = BufReader::new(fs_err::File::open(path)?);
    let mut line = vec![];
    loop {
        line.clear();
        if reader.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let entry = json::decode(text).with_context(|| format!("{}: unreadable audit entry", file_name(path)))?;
        visit(entry, text)?;
    }
}

/// Checks every hash and link of the kept log files. Entries removed by
/// retention are reported through first.
pub(super) fn verify_audit() -> AuditReport {
    let mut report = AuditReport::default();
    let mut previous = String::new();
    for path in audit_files() {
        let checked = scan(&path, &mut |entry, _| {
            if report.entries == 0 {
                report.first = entry.seq;
            } else if entry.seq != report.first + report.entries {
                bail!("entry {} follows {}: entries are missing or reordered", entry.seq, report.first + report.entries - 1);
            } else if entry.prev != previous {
                bail!("entry {} does not link to the entry before it", entry.seq);
            }
            if entry.digest()? != entry.hash {
                bail!("entry {} was changed after it was written", entry.seq);
            }
            previous = entry.hash;
            report.entries += 1;
            Ok(())
        });
        if let Err(e) = checked {
            report.problem = format!("{e:#}");
            return report;
        }
    }
    (report.head, report.ok) = (previous, true);
    report
}

/// The newest entries, newest last.
pub(super) fn read_audit(limit: i64) -> Result<Vec<AuditEntry>> {
    let limit = if (1..=10000).contains(&limit) { limit as usize } else { 200 };
    let mut entries = std::collections::VecDeque::new();
    for path in audit_files() {
        scan(&path, &mut |entry, _| {
            entries.push_back(entry);
            if entries.len() > limit {
                entries.pop_front();
            }
            Ok(())
        })?;
    }
    Ok(entries.into())
}

/// The kept entries as JSON Lines, exactly as recorded, so an exported copy
/// verifies on its own.
pub(super) fn export_audit() -> Result<String> {
    let mut lines = vec![];
    for path in audit_files() {
        scan(&path, &mut |_, line| {
            lines.extend_from_slice(line);
            lines.push(b'\n');
            Ok(())
        })?;
    }
    Ok(String::from_utf8(lines)?)
}

/// Serves the helper's read-only audit operations as text.
pub(super) fn audit_text(action: &str, limit: i64) -> Result<String> {
    Ok(match action {
        "list" => serde_json::to_string(&read_audit(limit)?)?,
        "verify" => serde_json::to_string(&verify_audit())?,
        "export" => export_audit()?,
        _ => bail!("audit action must be list, verify or export"),
    })
}
