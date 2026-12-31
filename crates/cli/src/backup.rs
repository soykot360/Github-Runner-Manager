//! Backups of accounts and of runner state.
use crate::invalid;
use ghrunner_core::files::{read_limited, write_new};
use crate::tree::{Args, Call, Cmd, cmd, group};
use anyhow::{Result, anyhow, bail};
use ghrunner_core::accounts::Profiles;
use ghrunner_core::runners::{self, BackupSchedule};
use serde_json::json;
use std::path::Path;
use zeroize::Zeroizing;

pub fn database() -> Cmd {
    let check = cmd("check", "Check SQLCipher page authentication and SQLite structure", Args::None, async |c: &Call| {
        Profiles::open().await?.check_state()?;
        c.io.output(&json!({"integrity": "ok"}))
    });
    group("database", "Manage encrypted local application state", vec![check])
}

/// Runner state is journals, roles, the folder permissions setup replaced and
/// the OS rights it added. The file is encrypted and authenticated with a
/// passphrase; version 1 files (plain, checksummed) are still restored.
pub fn backup() -> Cmd {
    let with_passphrase = |command: Cmd| command.flag("passphrase-stdin", "Read one passphrase from redirected input");
    group(
        "backup",
        "Back up and restore local account profiles and runner state",
        vec![
            with_passphrase(cmd("create FILE", "Save an encrypted backup of profile metadata", Args::Exactly(1), async |c: &Call| {
                let passphrase = passphrase(c, true).await?;
                Profiles::open().await?.backup(Path::new(&c.args[0]), passphrase.as_bytes())?;
                c.io.output(&json!({"backup": c.args[0]}))
            })),
            with_passphrase(cmd("restore FILE", "Merge profiles from an encrypted backup", Args::Exactly(1), async |c: &Call| {
                let passphrase = passphrase(c, false).await?;
                let restored = Profiles::open().await?.restore(Path::new(&c.args[0]), passphrase.as_bytes())?;
                c.io.output(&json!({"restored_profiles": restored}))
            })),
            with_passphrase(cmd(
                "runners FILE",
                "Save an encrypted backup of the runner journals, roles and saved permissions of this computer (administrator)",
                Args::Exactly(1),
                async |c: &Call| {
                    let passphrase = passphrase(c, true).await?;
                    let state = runners::backup_state(&c.cancel).await?;
                    write_new(&c.args[0], &runners::seal_state_backup(&state, passphrase.as_bytes())?).map_err(invalid)?;
                    c.io.output(&json!({"backup": c.args[0], "format": state.format, "runners": state.records.len()}))
                },
            )),
            with_passphrase(cmd(
                "restore-runners FILE",
                "Bring back lost runner journals for runners still installed here, and roles if none are set (administrator)",
                Args::Exactly(1),
                async |c: &Call| {
                    let data = read_limited(&c.args[0], runners::MAX_STATE_FILE).map_err(invalid)?;
                    let passphrase = if runners::is_legacy_state_backup(&data) { Zeroizing::default() } else { passphrase(c, false).await? };
                    let state = runners::open_state_backup(&data, passphrase.as_bytes()).map_err(invalid)?;
                    c.io.output(&runners::restore_state(&c.cancel, state).await?)
                },
            )),
            with_passphrase(cmd(
                "schedule [FOLDER]",
                "Back up the runner state by itself, or show the schedule (administrator)",
                Args::AtMost(1),
                async |c: &Call| {
                    if let Some(folder) = c.args.first() {
                        let number = |flag: &str| u32::try_from(c.int(flag)).ok().filter(|n| *n > 0).ok_or_else(|| invalid(anyhow!("--{flag} must be at least 1")));
                        let want = BackupSchedule { folder: folder.clone(), days: number("every")?, keep: number("keep")?, ..BackupSchedule::default() };
                        let passphrase = passphrase(c, true).await?;
                        runners::schedule_backup_host(&c.cancel, want, passphrase.to_string()).await?;
                    } else if c.on("off") {
                        runners::schedule_backup_host(&c.cancel, BackupSchedule::default(), String::new()).await?;
                    }
                    c.io.output(&runners::backup_schedule()?)
                },
            ))
            .long(
                "Saves an encrypted backup to FOLDER now and then every --every days, also when
nobody is signed in, and deletes its own oldest files above --keep. The
passphrase is kept on this computer in a file only administrators can read, so
keep a copy of it elsewhere: without it nobody can open the backups. Without
FOLDER it shows the schedule; health reports a backup that failed.",
            )
            .int("every", 1, "Days between two backups")
            .int("keep", 14, "How many of its backups stay in the folder")
            .flag("off", "No longer back up by itself; the files stay"),
            cmd("rotate-key", "Re-encrypt the account database with a new key kept in the OS vault", Args::None, async |c: &Call| {
                Profiles::open().await?.rotate_key()?;
                c.io.output(&json!({"rotated": true}))
            }),
        ],
    )
}

async fn passphrase(c: &Call, confirm: bool) -> Result<Zeroizing<String>> {
    if c.io.terminal() {
        let first = c.io.hidden(&c.cancel, "Backup passphrase: ").await?;
        if confirm && c.io.hidden(&c.cancel, "Confirm backup passphrase: ").await? != first {
            bail!("backup passphrases did not match");
        }
        return Ok(first);
    }
    if !c.on("passphrase-stdin") {
        bail!("use a terminal or pass --passphrase-stdin with redirected input");
    }
    const LIMIT: usize = 1024;
    let wrong = || anyhow!("expected one backup passphrase");
    let data = c.io.everything(LIMIT as u64 + 2).map_err(|_| wrong())?;
    let line = std::str::from_utf8(&data).map_err(|_| wrong())?;
    let line = line.strip_suffix('\n').unwrap_or(line);
    let line = line.strip_suffix('\r').unwrap_or(line);
    if line.len() > LIMIT || line.contains(['\r', '\n']) {
        return Err(wrong());
    }
    Ok(Zeroizing::new(line.to_owned()))
}
