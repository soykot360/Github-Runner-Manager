use ghrunner_core::state::{Account, Db};
use std::fs;
use std::path::Path;

fn key() -> [u8; 32] {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).unwrap();
    key
}

fn account(id: &str, login: &str, github_id: i64) -> Account {
    Account { id: id.into(), login: login.into(), github_id, ..Default::default() }
}

fn error<T>(result: anyhow::Result<T>) -> String {
    result.err().expect("an error").to_string()
}

#[test]
fn opens_a_database_written_by_the_go_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/go-state-v3.bin"), &path).unwrap();
    let go_key: Vec<u8> = (0..32u8).map(|i| i.wrapping_mul(7)).collect();
    let db = Db::open(&path, &go_key).unwrap();
    db.check().unwrap();
    let mut second = account("22222222-2222-4222-8222-222222222222", "example-two", 43);
    second.method = "gh".into();
    second.is_default = true;
    assert_eq!(db.accounts().unwrap(), [account("11111111-1111-4111-8111-111111111111", "example-one", 42), second]);
}

#[test]
fn encrypted_accounts_survive_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let key = key();
    let want = account("99d8c703-53c8-4b67-84e4-b514d2816adc", "sensitive-account-metadata", 42);
    let db = Db::open(&path, &key).unwrap();
    db.add_account(&want).unwrap();
    db.check().unwrap();
    assert_eq!(error(db.add_account(&account(&want.id, "changed", 43))), "SQLCipher add account: constraint failed (19)");
    db.close().unwrap();
    assert_eq!(error(db.accounts()), "database is closed");

    let contents = fs::read(&path).unwrap();
    assert!(!contents.starts_with(b"SQLite format 3"));
    assert!(!contents.windows(want.login.len()).any(|w| w == want.login.as_bytes()));
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
    assert!(Db::open(&path, &self::key()).is_err(), "wrong key opened the database");

    let db = Db::open(&path, &key).unwrap();
    assert_eq!(db.accounts().unwrap(), std::slice::from_ref(&want));
    db.remove_account(&want.id).unwrap();
    assert!(db.accounts().unwrap().is_empty());
    assert_eq!(error(db.remove_account(&want.id)), "account not found");
}

#[test]
fn integrity_check_detects_a_tampered_page() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let key = key();
    let db = Db::open(&path, &key).unwrap();
    db.add_account(&account("f44a403e-86e9-4013-a521-bfc6436cf7e0", "example", 67)).unwrap();
    db.close().unwrap();
    let mut encrypted = fs::read(&path).unwrap();
    let at = encrypted.len() - 128;
    encrypted[at] ^= 0x80;
    fs::write(&path, encrypted).unwrap();
    assert!(Db::open(&path, &key).and_then(|db| db.check()).is_err());
}

#[test]
fn rekey_default_and_batches_are_all_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.db");
    let (old, new) = (key(), key());
    let db = Db::open(&path, &old).unwrap();
    let (a, b) = (account("a", "one", 1), account("b", "two", 2));
    assert!(db.add_accounts(&[a.clone(), a.clone()]).is_err());
    assert!(db.accounts().unwrap().is_empty(), "a failed batch left rows");
    db.add_accounts(&[a, b]).unwrap();
    db.set_default_account("a").unwrap();
    db.set_default_account("b").unwrap();
    assert_eq!(error(db.set_default_account("missing")), "account not found");
    db.rename_account("a", "First").unwrap();
    let saved = db.accounts().unwrap();
    assert_eq!((saved[0].is_default, saved[1].is_default, saved[0].display_name.as_str()), (false, true, "First"));
    db.rekey(&new).unwrap();
    db.close().unwrap();
    assert!(Db::open(&path, &old).is_err());
    assert_eq!(Db::open(&path, &new).unwrap().accounts().unwrap(), saved);
}

#[test]
fn rejects_bad_keys_and_paths() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(error(Db::open(&dir.path().join("s.db"), &[0; 31])), "SQLCipher requires a 32-byte database key");
    assert_eq!(error(Db::open(Path::new(""), &[0; 32])), "invalid database path");
    #[cfg(unix)]
    {
        fs::write(dir.path().join("real"), "").unwrap();
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
        assert_eq!(error(Db::open(&dir.path().join("link"), &[0; 32])), "database path is not a regular file");
    }
}

#[test]
fn many_threads_can_open_first() {
    let dir = tempfile::tempdir().unwrap();
    let start = std::sync::Barrier::new(16);
    std::thread::scope(|scope| {
        for n in 0..16 {
            let (dir, start) = (&dir, &start);
            scope.spawn(move || {
                start.wait();
                Db::open(&dir.path().join(format!("{n}.db")), &[7; 32]).unwrap();
            });
        }
    });
}
