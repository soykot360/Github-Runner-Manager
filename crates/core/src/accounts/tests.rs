use super::backup::valid_provider;
use super::device::{DeviceConfig, INVALID};
use super::gh::valid_selection;
use super::*;
use crate::githubapi::AppKey;
use crate::testserver::{Server, reply};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Memory(Arc<Mutex<HashMap<String, String>>>);

impl Memory {
    fn secret(&self, id: &str) -> Option<String> {
        self.0.lock().unwrap().get(id).cloned()
    }

    fn put(&self, id: &str, secret: &str) {
        self.0.lock().unwrap().insert(id.into(), secret.into());
    }

    fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

impl Vault for Memory {
    fn get(&self, id: &str) -> Result<String> {
        self.secret(id).ok_or_else(|| anyhow!(SecretMissing))
    }

    fn set(&self, id: &str, secret: &str) -> Result<()> {
        self.put(id, secret);
        Ok(())
    }

    fn delete(&self, id: &str) -> Result<()> {
        self.0.lock().unwrap().remove(id).map(drop).ok_or_else(|| anyhow!(SecretMissing))
    }
}

/// Knows a few tokens and one App, and counts the tokens it was shown.
#[derive(Clone, Default)]
struct Fake(Arc<AtomicUsize>);

impl Identity for Fake {
    fn user(&self, token: String) -> Answer<User> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let (id, login) = match token.as_str() {
                "token-a" | "new-token-a" => (123, "alice"),
                "token-b" => (456, "bob"),
                "device-token" => (789, "octo-device"),
                _ => bail!("authentication failed"),
            };
            Ok(User { login: login.into(), id })
        })
    }

    fn app(&self, id: i64, key: Vec<u8>) -> Answer<(AppInfo, Vec<Installation>)> {
        Box::pin(async move {
            AppKey::parse(&key)?;
            let account = User { login: "octo-org".into(), id: 0 };
            Ok((AppInfo { id, slug: "runner-app".into(), name: "Runner App".into() }, vec![Installation { id: 77, account, ..Default::default() }]))
        })
    }
}

async fn open(dir: &Path, vault: &Memory) -> Result<Profiles> {
    Profiles::open_in(dir, Box::new(vault.clone()), Box::new(Fake::default())).await
}

fn error<T>(result: Result<T>) -> String {
    format!("{:#}", result.err().expect("an error"))
}

fn account(id: &str, login: &str, github_id: i64, host: &str, method: &str) -> Account {
    Account { id: id.into(), login: login.into(), github_id, host: host.into(), method: method.into(), ..Default::default() }
}

/// A new key, as GitHub's .pem file would hold it.
fn pem_key() -> Vec<u8> {
    use aws_lc_rs::encoding::{AsDer, Pkcs8V1Der};
    use aws_lc_rs::rsa::{KeyPair, KeySize};
    use base64::engine::general_purpose::STANDARD;
    let pair = KeyPair::generate(KeySize::Rsa2048).unwrap();
    let der: Pkcs8V1Der = pair.as_der().unwrap();
    format!("-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n", STANDARD.encode(der.as_ref())).into_bytes()
}

#[tokio::test]
async fn profiles_remain_isolated_across_sessions() {
    let root = tempfile::tempdir().unwrap();
    let (dir, vault) = (root.path().join("state"), Memory::default());
    let profiles = open(&dir, &vault).await.unwrap();
    assert!(profiles.add("rejected").await.is_err());
    let a = profiles.add("token-a").await.unwrap();
    let b = profiles.add("token-b").await.unwrap();
    assert_eq!(error(profiles.rotate(&a.id, "token-b").await), "credential belongs to a different GitHub identity");
    profiles.rotate(&a.id, "new-token-a").await.unwrap();
    profiles.close().unwrap();
    let profiles = open(&dir, &vault).await.unwrap();
    assert_eq!(profiles.token(&a.id).unwrap(), "new-token-a");
    assert_eq!(profiles.token(&b.id).unwrap(), "token-b");
    profiles.remove(&a.id).unwrap();
    assert!(profiles.token(&a.id).is_err() && vault.secret(&a.id).is_none());
    assert_eq!(profiles.list().unwrap(), [b]);
}

#[tokio::test]
async fn a_second_process_waits_then_gives_up() {
    let root = tempfile::tempdir().unwrap();
    let (dir, vault) = (root.path().join("state"), Memory::default());
    let first = open(&dir, &vault).await.unwrap();
    let (second, ()) = tokio::join!(open(&dir, &vault), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        first.close().unwrap();
    });
    let second = second.unwrap();
    assert_eq!(error(open(&dir, &vault).await), "account state is locked by another process");
    drop(second);
}

#[cfg(unix)]
#[tokio::test]
async fn shared_folders_are_refused() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(error(open(root.path(), &Memory::default()).await), "account state requires a private directory");
}

#[tokio::test]
async fn a_missing_database_key_is_never_replaced() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("state");
    open(&dir, &Memory::default()).await.unwrap().close().unwrap();
    let empty = Memory::default();
    assert_eq!(error(open(&dir, &empty).await), "existing encrypted database has no key in the OS vault");
    assert_eq!(empty.len(), 0, "a replacement database key was created");
}

/// Needs a disposable unlocked vault: it writes to the real one.
#[test]
fn native_vault_round_trip() {
    if std::env::var("GHRUNNER_TEST_NATIVE_VAULT").as_deref() != Ok("1") {
        return;
    }
    let vault = Native::new(&format!("io.github.soykot360.vault-integration.{}", Uuid::new_v4()));
    assert!(vault.get("test-profile").unwrap_err().is::<SecretMissing>());
    for secret in ["test-secret", "replaced secret"] {
        vault.set("test-profile", secret).unwrap();
        assert_eq!(vault.get("test-profile").unwrap(), secret);
    }
    vault.delete("test-profile").unwrap();
    assert!(vault.get("test-profile").unwrap_err().is::<SecretMissing>());
    assert!(vault.delete("test-profile").unwrap_err().is::<SecretMissing>());
}

/// Set GHRUNNER_TEST_GO_SECRET to service/id/secret of an item another version
/// saved: it must be readable, and replacing it must leave one item.
#[test]
fn reads_secrets_of_earlier_versions() {
    let Ok(item) = std::env::var("GHRUNNER_TEST_GO_SECRET") else { return };
    let [service, id, secret] = item.split('/').collect::<Vec<_>>()[..] else { panic!("service/id/secret") };
    let vault = Native::new(service);
    assert_eq!(vault.get(id).unwrap(), secret);
    vault.set(id, "written-by-rust").unwrap();
}

#[tokio::test]
async fn key_rotation_survives_interruption() {
    let root = tempfile::tempdir().unwrap();
    let (dir, vault) = (root.path().join("state"), Memory::default());
    let p = open(&dir, &vault).await.unwrap();
    p.add("token-a").await.unwrap();
    let old = vault.secret(KEY).unwrap();
    p.rotate_key().unwrap();
    let current = vault.secret(KEY).unwrap();
    assert!(current != old && vault.secret(PENDING_KEY).is_none() && p.list().unwrap().len() == 1);
    p.close().unwrap();

    // Interrupted after re-keying, before the vault was updated.
    vault.put(KEY, &old);
    vault.put(PENDING_KEY, &current);
    let p = open(&dir, &vault).await.unwrap();
    assert_eq!(p.list().unwrap().len(), 1);
    assert!(vault.secret(KEY).unwrap() == current && vault.secret(PENDING_KEY).is_none());
    p.close().unwrap();

    // Interrupted before re-keying.
    vault.put(PENDING_KEY, &old);
    let p = open(&dir, &vault).await.unwrap();
    assert_eq!(p.list().unwrap().len(), 1);
    assert!(vault.secret(KEY).unwrap() == current && vault.secret(PENDING_KEY).is_none());
}

#[tokio::test]
async fn app_and_legacy_enterprise_profiles() {
    let root = tempfile::tempdir().unwrap();
    let (vault, github) = (Memory::default(), Fake::default());
    let p = Profiles::open_in(&root.path().join("state"), Box::new(vault.clone()), Box::new(github.clone())).await.unwrap();

    // Profiles an older version saved for a GitHub Enterprise host stay saved
    // under their identity, are never used, and can be removed.
    let ghes = account("00000000-0000-4000-8000-000000000001", "carol", 9, "ghe.example.com", "");
    let ghes_cli = account("00000000-0000-4000-8000-000000000002", "carol", 9, "ghe.example.com", "gh");
    p.store(&ghes, "ghes-token").unwrap();
    p.db.add_account(&ghes_cli).unwrap();
    for a in [&ghes, &ghes_cli] {
        let refusal = error(p.client(&a.id).await);
        assert!(refusal.contains("ghe.example.com") && refusal.contains(&format!("account remove {}", a.id)), "{refusal}");
    }
    assert!(p.rotate(&ghes.id, "token-a").await.is_err());
    assert_eq!((github.0.load(Ordering::SeqCst), vault.secret(&ghes.id).as_deref()), (0, Some("ghes-token")));

    let key = pem_key();
    assert!(error(p.add_app(1234, &key, 5).await).contains("not installed"));
    let app = p.add_app(1234, &key, 77).await.unwrap();
    assert_eq!((app.method.as_str(), app.host.as_str(), app.github_id, app.login.as_str()), (METHOD_APP, "", 77, "runner-app on octo-org"));
    assert_eq!(error(p.add_app(1234, &key, 77).await), "this App installation is already saved as runner-app on octo-org");
    let stored = vault.secret(&app.id).unwrap();
    assert!(!stored.contains("BEGIN") && stored.len() <= 2560, "not in compact form ({} bytes)", stored.len());
    assert!(p.token(&app.id).is_err(), "an App profile handed out a fixed token");
    p.client(&app.id).await.unwrap();
    p.rotate_app_key(&app.id, &pem_key()).await.unwrap();
    assert_ne!(vault.secret(&app.id).unwrap(), stored);
    assert!(p.rotate(&app.id, "token-a").await.is_err(), "a token replaced an App key");
    for a in [&app, &ghes, &ghes_cli] {
        assert!(valid_provider(a), "backup would refuse {a:?}");
    }
    assert!(!valid_provider(&account("", "", 1, "github.com", "")) && !valid_provider(&account("", "", 1, "", "oauth")));
    for a in [&app, &ghes] {
        p.remove(&a.id).unwrap();
        assert!(vault.secret(&a.id).is_none(), "a secret was left in the vault");
    }
}

#[tokio::test]
async fn portable_profile_recovery() {
    let root = tempfile::tempdir().unwrap();
    let (source_vault, vault) = (Memory::default(), Memory::default());
    let source = open(&root.path().join("source"), &source_vault).await.unwrap();
    let profile = account("7f4ef337-c8fc-41de-8629-b7cb1f166ba4", "private-profile-name", 30, "", "");
    source.store(&profile, "fixture-credential-only-in-vault").unwrap();
    let backup = root.path().join("account.grmbackup");
    let password = b"fixture passphrase used only for tests";
    source.backup(&backup, password).unwrap();
    let again = source.backup(&backup, password).unwrap_err();
    assert_eq!(again.downcast_ref::<std::io::Error>().unwrap().kind(), std::io::ErrorKind::AlreadyExists);
    let mut data = fs::read(&backup).unwrap();
    assert!(!data.windows(profile.login.len()).any(|w| w == profile.login.as_bytes()));

    let destination = open(&root.path().join("destination"), &vault).await.unwrap();
    *data.last_mut().unwrap() ^= 1;
    let tampered = root.path().join("tampered.grmbackup");
    fs::write(&tampered, data).unwrap();
    assert_eq!(error(destination.restore(&tampered, password)), "backup authentication failed");
    assert_eq!(error(destination.restore(&backup, b"wrong fixture passphrase")), "backup authentication failed");
    vault.put(&profile.id, "orphaned-fixture-credential");
    assert_eq!(error(destination.restore(&backup, password)), "a backup profile conflicts with an existing vault entry");
    vault.delete(&profile.id).unwrap();
    assert_eq!(destination.restore(&backup, password).unwrap(), 1);
    assert_eq!(destination.restore(&backup, password).unwrap(), 0, "restore was not idempotent");
    assert_eq!(destination.list().unwrap(), std::slice::from_ref(&profile));
    assert!(destination.token(&profile.id).unwrap_err().is::<SecretMissing>());
}

#[tokio::test]
async fn device_authorization_rejects_other_verification_hosts() {
    let answer = r#"{"device_code":"test","user_code":"ABCD-EFGH","verification_uri":"https://other.example/login/device","interval":5,"expires_in":900}"#;
    let server = Server::start(move |_| reply(200, answer)).await;
    assert_eq!(error(DeviceConfig::new("testPublicID", &server.url).unwrap().start(false).await), INVALID);
}

/// Every way a browser sign-in ends, against a fake GitHub: only completion
/// saves an account, it is the account the token belongs to, and no other
/// ending leaves a profile or a secret behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn device_sign_in_endings() {
    const PENDING: &str = r#"{"error":"authorization_pending"}"#;
    // Answers (the last one repeats), seconds until the code expires, whether
    // GitHub takes 1.5 s per poll, whether the person cancels, and the error.
    let cases: [(&str, &[&str], u64, bool, bool, &str); 7] = [
        ("completed", &[PENDING, r#"{"access_token":"device-token","token_type":"bearer"}"#], 30, false, false, ""),
        ("declined", &[r#"{"error":"access_denied"}"#], 30, false, false, "declined"),
        ("code expired", &[r#"{"error":"expired_token"}"#], 30, false, false, "expired"),
        ("nobody entered it", &[PENDING], 2, false, false, "expired"),
        ("expired mid-poll", &[PENDING], 2, true, false, "expired"),
        ("cancelled", &[PENDING], 30, false, true, "cancelled"),
        ("token rejected", &[r#"{"access_token":"revoked-token","token_type":"bearer"}"#], 30, false, false, "authentication failed"),
    ];
    let mut running = tokio::task::JoinSet::new();
    for (name, replies, expires, slow, cancel, want) in cases {
        running.spawn(async move {
            let polls = AtomicUsize::new(0);
            let server = Server::start(move |r| {
                if r.path == "/login/device/code" {
                    return reply(200, format!(r#"{{"device_code":"dc","user_code":"ABCD-EFGH","verification_uri":"https://github.com/login/device","interval":1,"expires_in":{expires}}}"#));
                }
                if slow {
                    std::thread::sleep(Duration::from_millis(1500));
                }
                reply(200, replies[polls.fetch_add(1, Ordering::SeqCst).min(replies.len() - 1)])
            })
            .await;
            let root = tempfile::tempdir().unwrap();
            let vault = Memory::default();
            let profiles = open(&root.path().join("state"), &vault).await.unwrap();
            let keys = vault.len(); // the database's own key
            let session = DeviceConfig::new("testPublicID", &server.url).unwrap().start(false).await.unwrap();
            assert_eq!(session.prompt.user_code, "ABCD-EFGH");
            let sign_in = async { profiles.add(&session.wait().await?).await };
            let result = tokio::select! {
                result = sign_in => result,
                () = tokio::time::sleep(Duration::from_millis(1500)), if cancel => Err(anyhow!("cancelled")),
            };
            let saved = profiles.list().unwrap();
            if want.is_empty() {
                let account = result.unwrap();
                assert_eq!((account.login.as_str(), account.github_id), ("octo-device", 789));
                assert_eq!(vault.secret(&account.id).as_deref(), Some("device-token"));
                assert_eq!((saved.len(), vault.len()), (1, keys + 1));
            } else {
                let error = error(result);
                assert!(error.contains(want), "{name}: {error}");
                assert_eq!((saved.len(), vault.len()), (0, keys), "{name} left something behind");
            }
            for request in server.requests() {
                assert_eq!((request.method.as_str(), request.header("accept")), ("POST", "application/json"));
                assert!(request.body.contains("client_id=testPublicID") && !request.body.contains("client_secret"));
                let expected = if request.path == "/login/device/code" { "scope=read%3Aorg" } else { "device_code=dc&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code" };
                assert!(request.body.ends_with(expected), "{}", request.body);
            }
        });
    }
    running.join_all().await;
}

#[test]
fn cli_selections() {
    for (host, login, valid) in [
        ("github.com", "example-user", true),
        ("git.enterprise.example", "someone_example", true),
        ("https://github.com", "example", false),
        ("github.com:443", "example", false),
        ("10.0.0.1", "example", false),
        ("github.com", "--hostname", false),
        ("github.com", "another user", false),
    ] {
        assert_eq!(valid_selection(host, login), valid, "{host} {login}");
    }
}

#[test]
fn profile_names() {
    assert!(name_valid("") && name_valid(&"ß".repeat(80)) && name_valid("Work 🏢"));
    assert!(!name_valid(&"a".repeat(81)) && !name_valid("a\u{202e}b") && !name_valid("a\nb"));
}
