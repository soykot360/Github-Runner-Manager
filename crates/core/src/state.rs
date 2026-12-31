//! Manager metadata in SQLCipher.
use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior, ffi, params};
use serde::{Deserialize, Serialize};
use std::ffi::CStr;
use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub id: String,
    pub login: String,
    pub github_id: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub method: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub display_name: String,
    #[serde(rename = "default", skip_serializing_if = "std::ops::Not::not")]
    pub is_default: bool,
}

/// Each entry upgrades the schema by one version.
const MIGRATIONS: [&str; 3] = [
    "CREATE TABLE accounts (
        id TEXT PRIMARY KEY NOT NULL,
        login TEXT NOT NULL,
        github_id INTEGER NOT NULL CHECK (github_id > 0)
    ) STRICT;
    PRAGMA user_version = 1;",
    "ALTER TABLE accounts ADD COLUMN host TEXT NOT NULL DEFAULT '';
    ALTER TABLE accounts ADD COLUMN method TEXT NOT NULL DEFAULT '';
    PRAGMA user_version = 2;",
    "ALTER TABLE accounts ADD COLUMN display_name TEXT NOT NULL DEFAULT '';
    ALTER TABLE accounts ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1));
    CREATE UNIQUE INDEX accounts_one_default ON accounts(is_default) WHERE is_default = 1;
    PRAGMA user_version = 3;",
];

/// SQLite calls itself started before SQLCipher is, and a second thread that opens a database in between gets an error.
/// One thread opens an empty one first; if that fails, the real one reports why.
static STARTED: LazyLock<()> = LazyLock::new(|| drop(Connection::open_in_memory()));

pub struct Db(Mutex<Option<Connection>>);

impl Db {
    pub fn open(path: &Path, key: &[u8]) -> Result<Db> {
        check_key(key)?;
        let (Some(name), Some(parent)) = (path.file_name(), path.parent()) else { bail!("invalid database path") };
        let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
        let path = fs::canonicalize(parent)?.join(name);
        // SQLite uses the database mode when creating its journals.
        let mut create = OpenOptions::new();
        create.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut create, 0o600);
        if let Err(e) = create.open(&path)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        if !fs::symlink_metadata(&path)?.is_file() {
            bail!("database path is not a regular file");
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        LazyLock::force(&STARTED);
        let mut db = Connection::open_with_flags(&path, flags).map_err(failed("open"))?;
        initialize(&mut db, key)?;
        Ok(Db(Mutex::new(Some(db))))
    }

    /// Re-encrypts the whole database with a new 32-byte key.
    pub fn rekey(&self, key: &[u8]) -> Result<()> {
        check_key(key)?;
        self.with(|db| db.key(None::<&str>, key, true).map_err(failed("change encryption key")))?;
        self.check()
    }

    pub fn close(&self) -> Result<()> {
        match self.lock().take() {
            Some(db) => db.close().map_err(|(_, e)| failed("close")(e)),
            None => Ok(()),
        }
    }

    pub fn check(&self) -> Result<()> {
        self.with(|db| {
            let mut pages = db.prepare("PRAGMA cipher_integrity_check").map_err(failed("prepare statement"))?;
            if pages.query([]).and_then(|mut rows| Ok(rows.next()?.is_some())).map_err(failed("verify encrypted pages"))? {
                bail!("SQLCipher detected a damaged or unauthenticated database page");
            }
            let result: String =
                db.query_row("PRAGMA integrity_check", [], |r| r.get(0)).map_err(failed("verify database structure"))?;
            if result != "ok" {
                bail!("SQLCipher reported a database structure error");
            }
            Ok(())
        })
    }

    pub fn add_account(&self, account: &Account) -> Result<()> {
        self.with(|db| insert(db, account))
    }

    /// Adds all of the accounts or none.
    pub fn add_accounts(&self, accounts: &[Account]) -> Result<()> {
        self.transaction(|db| accounts.iter().try_for_each(|account| insert(db, account)))
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        self.with(|db| {
            db.prepare("SELECT id, login, github_id, host, method, display_name, is_default FROM accounts ORDER BY login, id")
                .map_err(failed("prepare statement"))?
                .query_map([], |r| {
                    Ok(Account {
                        id: r.get(0)?,
                        login: r.get(1)?,
                        github_id: r.get(2)?,
                        host: r.get(3)?,
                        method: r.get(4)?,
                        display_name: r.get(5)?,
                        is_default: r.get(6)?,
                    })
                })
                .and_then(Iterator::collect)
                .map_err(failed("list accounts"))
        })
    }

    pub fn rename_account(&self, id: &str, name: &str) -> Result<()> {
        self.with(|db| changed(db.execute("UPDATE accounts SET display_name = ? WHERE id = ?", [name, id]), "update account"))
    }

    /// An empty ID leaves no default account.
    pub fn set_default_account(&self, id: &str) -> Result<()> {
        self.transaction(|db| {
            db.execute("UPDATE accounts SET is_default = 0 WHERE is_default = 1", []).map_err(failed("execute statement"))?;
            if id.is_empty() {
                return Ok(());
            }
            changed(db.execute("UPDATE accounts SET is_default = 1 WHERE id = ?", [id]), "update account")
        })
    }

    pub fn remove_account(&self, id: &str) -> Result<()> {
        self.with(|db| changed(db.execute("DELETE FROM accounts WHERE id = ?", [id]), "remove account"))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Connection>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with<T>(&self, work: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        work(self.lock().as_ref().ok_or_else(|| anyhow!("database is closed"))?)
    }

    fn transaction(&self, work: impl FnOnce(&Connection) -> Result<()>) -> Result<()> {
        self.with(|db| {
            let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(failed("execute statement"))?;
            work(&tx)?; // dropping it rolls back
            tx.commit().map_err(failed("execute statement"))
        })
    }
}

fn check_key(key: &[u8]) -> Result<()> {
    if key.len() != 32 {
        bail!("SQLCipher requires a 32-byte database key");
    }
    Ok(())
}

fn initialize(db: &mut Connection, key: &[u8]) -> Result<()> {
    // The bundled SQLCipher writes its own log lines to stderr; failures are returned as errors here.
    db.execute_batch("PRAGMA cipher_log_level = NONE").map_err(failed("execute statement"))?;
    db.key(None::<&str>, key, false).map_err(failed("set encryption key"))?;
    db.busy_timeout(Duration::from_secs(5)).map_err(failed("execute statement"))?;
    let version: Option<String> = db.query_row("PRAGMA cipher_version", [], |r| r.get(0)).ok();
    if !version.is_some_and(|v| v.starts_with("4.")) {
        bail!("SQLCipher 4 is required");
    }
    db.execute_batch("PRAGMA temp_store = MEMORY; PRAGMA trusted_schema = OFF").map_err(failed("execute statement"))?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(failed("execute statement"))?;
    let current: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed("read schema version"))?;
    let Some(pending) = usize::try_from(current).ok().and_then(|n| MIGRATIONS.get(n..)) else {
        bail!("unsupported database schema version {current}");
    };
    for migration in pending {
        tx.execute_batch(migration).map_err(failed("execute statement"))?;
    }
    tx.commit().map_err(failed("execute statement"))
}

fn insert(db: &Connection, account: &Account) -> Result<()> {
    if account.id.is_empty() || account.login.is_empty() || account.github_id <= 0 {
        bail!("account ID, login and GitHub identity are required");
    }
    db.execute(
        "INSERT INTO accounts(id, login, github_id, host, method, display_name) VALUES(?, ?, ?, ?, ?, ?)",
        params![account.id, account.login, account.github_id, account.host, account.method, account.display_name],
    )
    .map_err(failed("add account"))?;
    Ok(())
}

fn changed(rows: rusqlite::Result<usize>, operation: &'static str) -> Result<()> {
    if rows.map_err(failed(operation))? == 0 {
        bail!("account not found");
    }
    Ok(())
}

/// Names the operation and SQLite's reason, never the statement or its values.
fn failed(operation: &'static str) -> impl Fn(rusqlite::Error) -> anyhow::Error {
    move |error| match error.sqlite_error() {
        Some(e) => {
            let code = e.extended_code.get() & 0xff;
            // SAFETY: sqlite3_errstr returns a static, NUL-terminated string for every code.
            let reason = unsafe { CStr::from_ptr(ffi::sqlite3_errstr(code)) };
            anyhow!("SQLCipher {operation}: {} ({code})", reason.to_string_lossy())
        }
        None => anyhow!("SQLCipher {operation}: {error}"),
    }
}
