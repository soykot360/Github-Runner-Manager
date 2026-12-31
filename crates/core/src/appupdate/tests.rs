use super::release::RemoteAsset;
use super::signatures::{PROVENANCE, manifest_package, verify};
use super::*;
use crate::testserver::{Reply, Server, reply};
use sigstore_trust_root::{SIGSTORE_PRODUCTION_TRUSTED_ROOT, TrustedRoot};
use sigstore_types::Sha256Hash;
use sigstore_verify::Verifier;

const COMMIT: &str = "c5ed1ddb8ae49b59f7ca57f2f3a625b8b6bf3c13";
const MANIFEST: &[u8] = include_bytes!("../../tests/data/release/release-manifest.json");

fn release(tag: &str, immutable: bool, prerelease: bool) -> Release {
    Release { tag: tag.into(), immutable, prerelease, ..Release::default() }
}

#[test]
fn each_channel_offers_its_newest_release() {
    let mut draft = release("v1.0.0", true, false);
    draft.draft = true;
    let releases = [
        draft,
        release("v0.2.0", true, false),
        release("v0.2.1-beta.2", true, true),
        release("v0.2.1-beta.10", true, true),
        release("v0.3.0", false, false),
        release("v0.4.0-dev.99", true, true),
        release("v0.5.0-beta.1", true, false),
    ];
    for (channel, want) in [("stable", "v0.2.0"), ("beta", "v0.2.1-beta.10")] {
        assert_eq!(eligible(&releases, "v0.1.0-alpha.1", channel)[0].tag, want);
    }
    assert!(eligible(&releases, "v0.2.1-beta.10", "beta").is_empty(), "an equal or older version was offered");
    // The first Rust build must reach people on either channel.
    let releases = [release("v0.1.1-beta.12", true, true), release("v1.0.0-beta.1", true, true), release("v1.0.0", true, false)];
    for channel in ["beta", "stable"] {
        assert_eq!(eligible(&releases, "v0.1.1-beta.12", channel)[0].tag, "v1.0.0");
    }
    assert_eq!(eligible(&releases[..2], "v0.1.1-beta.12", "beta")[0].tag, "v1.0.0-beta.1");
}

#[test]
fn a_package_must_match_to_the_last_byte() {
    let asset = Artifact { size: 13, sha256: crate::hex(aws_lc_rs::digest::digest(&SHA256, b"release-bytes").as_ref()), ..Artifact::default() };
    verify_payload(&b"release-bytes"[..], &asset).unwrap();
    for wrong in ["short", "substitution", "release-bytex", "release-bytes-extra"] {
        assert!(verify_payload(wrong.as_bytes(), &asset).is_err(), "{wrong}");
    }
}

#[test]
fn a_selected_file_is_checked_itself() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("ghrunner.deb");
    std::fs::write(&path, "release-bytes").unwrap();
    let sha256 = crate::hex(aws_lc_rs::digest::digest(&SHA256, b"release-bytes").as_ref());
    let result = Update { artifact: Some(Artifact { name: "ghrunner.deb".into(), size: 13, sha256, ..Artifact::default() }), ..Update::default() };
    assert!(verify_file(result.clone(), &path).unwrap().verified);
    assert!(verify_file(result.clone(), &folder.path().join("other.deb")).is_err());
    #[cfg(unix)]
    {
        let elsewhere = folder.path().join("elsewhere");
        std::fs::rename(&path, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert!(verify_file(result, &path).is_err(), "a link was followed");
        assert!(open_no_link(&path).is_err());
    }
}

/// The proofs published with v0.1.1-beta.12, against the trust root the
/// verification library carries; the app itself fetches the current one.
#[test]
fn published_proofs_are_verified() {
    let verifier = Verifier::new(&TrustedRoot::from_json(SIGSTORE_PRODUCTION_TRUSTED_ROOT).unwrap()).unwrap();
    let zeros = "0".repeat(40);
    for (proof, predicate) in [
        (&include_bytes!("../../tests/data/release/manifest.cosign.bundle.json")[..], None),
        (include_bytes!("../../tests/data/release/release-signatures.sigstore.json"), Some(PROVENANCE)),
    ] {
        verify(&verifier, proof, "release.yml", COMMIT, predicate, MANIFEST).unwrap();
        assert!(verify(&verifier, proof, "release.yml", &zeros, predicate, MANIFEST).is_err(), "another commit");
        assert!(verify(&verifier, proof, "ci.yml", COMMIT, predicate, MANIFEST).is_err(), "another workflow");
        assert!(verify(&verifier, proof, "release.yml", COMMIT, Some("other"), MANIFEST).is_err(), "another kind of proof");
        assert!(verify(&verifier, proof, "release.yml", COMMIT, predicate, &MANIFEST[1..]).is_err(), "another manifest");
    }
    let manifest: serde_json::Value = serde_json::from_slice(MANIFEST).unwrap();
    let digest = |name: &str| {
        let asset = manifest["assets"].as_array().unwrap().iter().find(|a| a["name"] == name).unwrap();
        Sha256Hash::from_hex(asset["sha256"].as_str().unwrap()).unwrap()
    };
    let proof = include_bytes!("../../tests/data/release/build-provenance.sigstore.json");
    let package = digest("ghrunner-cli_0.1.1-beta.12_amd64.deb");
    verify(&verifier, proof, "ci.yml", COMMIT, Some(PROVENANCE), package).unwrap();
    assert!(verify(&verifier, proof, "release.yml", COMMIT, Some(PROVENANCE), package).is_err());
    assert!(verify(&verifier, proof, "ci.yml", COMMIT, Some(PROVENANCE), Sha256Hash::from_hex(&"0".repeat(64)).unwrap()).is_err());
}

#[test]
fn the_manifest_binds_source_platform_and_package() {
    let (tag, name) = ("v0.1.1-beta.12", "ghrunner-cli_0.1.1-beta.12_macos_arm64.tar.gz");
    let mut item = release(tag, true, true);
    let manifest: serde_json::Value = serde_json::from_slice(MANIFEST).unwrap();
    let signed = manifest["assets"].as_array().unwrap().iter().find(|a| a["name"] == name).unwrap();
    let digest = format!("sha256:{}", signed["sha256"].as_str().unwrap());
    item.assets = vec![RemoteAsset { name: name.into(), url: release_url(tag, name), size: signed["size"].as_u64().unwrap(), digest }];
    let package = |item: &Release, commit: &str, platform: &str| manifest_package(MANIFEST, item, commit, name, platform);
    package(&item, COMMIT, "macos_arm64").unwrap();
    assert!(package(&item, &"c".repeat(40), "macos_arm64").is_err(), "another source");
    assert!(package(&item, COMMIT, "macos_amd64").is_err(), "another platform");
    assert!(package(&Release { prerelease: false, ..item.clone() }, COMMIT, "macos_arm64").is_err(), "another channel");
    let mut changed = item.clone();
    changed.assets[0].size += 1;
    assert!(package(&changed, COMMIT, "macos_arm64").is_err(), "another size");
    changed.assets.push(changed.assets[0].clone());
    assert!(changed.asset(name).is_err(), "listed twice");
    item.assets[0].url = "https://example.com/package".into();
    assert!(item.asset(name).is_err(), "another address");
}

#[tokio::test]
async fn an_api_limit_is_told_apart() {
    let limited = |status, header: &'static str| async move {
        let server = Server::start(move |_| Reply(status, vec![(header, "0".into())], String::new())).await;
        get(&Web::to(&server), &format!("https://api.github.com/repos/{REPOSITORY}/releases")).await.unwrap_err().is::<RateLimited>()
    };
    assert!(limited(403, "X-RateLimit-Remaining").await);
    assert!(limited(403, "Retry-After").await);
    assert!(limited(429, "X-Other").await);
    assert!(!limited(403, "X-Other").await);
    assert!(!limited(500, "X-RateLimit-Remaining").await);
    let server = Server::start(|_| Reply(302, vec![("Location", "https://example.com/x".into())], String::new())).await;
    let error = get(&Web::to(&server), &release_url("v1.0.0", "x")).await.unwrap_err();
    assert!(format!("{error:#}").contains("unexpected update download redirect"), "{error:#}");
    let server = Server::start(|_| reply(200, "x".repeat(20))).await;
    assert!(release::metadata(&Web::to(&server), &release_url("v1.0.0", "x"), 19).await.is_err());
}

#[tokio::test]
async fn preferences_follow_the_installed_version_until_chosen() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("updates");
    let store = Store::at(path.clone()).unwrap();
    let channel = async |installed: &str| store.preferences(installed).await.unwrap().channel;
    assert_eq!(channel("0.1.1-beta.6").await, "beta");
    // A check stores what it saw; that must not turn the default into a choice.
    store.remember("beta", "v0.1.1-beta.9", "commit").await.unwrap();
    store.remember("beta", "v0.1.1-beta.9", "commit").await.unwrap();
    assert!(store.remember("beta", "v0.1.1-beta.9", "other").await.is_err(), "the same version from another commit");
    assert!(store.remember("beta", "v0.1.1-beta.8", "commit").await.is_err(), "an older version");
    assert!(store.check_replay("beta", "v0.1.1-beta.8").await.is_err());
    store.check_replay("beta", "v0.1.1-beta.9").await.unwrap();
    store.check_replay("stable", "v0.1.0").await.unwrap();
    for (installed, want) in [("0.1.1-beta.9", "beta"), ("1.0.0", "stable"), ("development", "stable")] {
        assert_eq!(channel(installed).await, want, "{installed}");
    }
    store.set_preferences(Preferences { channel: "stable".into(), hours: 24 }).await.unwrap();
    assert_eq!(channel("0.1.1-beta.9").await, "stable");
    assert!(store.set_preferences(Preferences { channel: "nightly".into(), hours: 0 }).await.is_err());
    assert!(store.set_preferences(Preferences { channel: "beta".into(), hours: 1 }).await.is_err());
    // The Go version of this app reads and writes the same file.
    let saved = std::fs::read_to_string(path.join("preferences.json")).unwrap();
    assert_eq!(saved, "{\"channel\":\"stable\",\"hours\":24,\"highest\":{\"beta\":{\"tag\":\"v0.1.1-beta.9\",\"commit\":\"commit\"}}}\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Store::at(path).is_err(), "others could read the settings");
    }
}

#[test]
fn results_keep_their_json_form() {
    let result = Update { current: "1.0.0".into(), channel: "beta".into(), status: "up_to_date".into(), checked: Some("2026-12-25T11:52:43.5Z".parse().unwrap()), ..Update::default() };
    let text = serde_json::to_string(&result).unwrap();
    assert_eq!(
        text,
        r#"{"current":"1.0.0","channel":"beta","status":"up_to_date","checked":"2026-12-25T11:52:43.5Z","published":"0001-01-01T00:00:00Z","artifact_verified":false}"#
    );
    assert_eq!(serde_json::from_str::<Update>(&text).unwrap(), result);
}

/// Reads and verifies the newest published release over the network, once
/// through the API and once through the public pages.
#[tokio::test]
async fn the_published_release_is_found() {
    if std::env::var_os("GHRUNNER_TEST_NETWORK").is_none() {
        return;
    }
    for public_web in [false, true] {
        let found = check_with(&client().unwrap(), "0.1.0", "beta", "cli", public_web).await.unwrap();
        assert_eq!(found.status, "available", "{found:?}");
        println!("{public_web}: {} {} {:?}", found.version, found.source, found.published);
    }
}
