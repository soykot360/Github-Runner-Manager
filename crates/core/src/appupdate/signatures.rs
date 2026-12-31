//! Proof that a package was built by this repository's own workflows from the
//! commit its release tag names.
use super::release::{PACKAGE_LIMIT, Release, api};
use super::{Artifact, COMMIT, DIGEST, REPOSITORY, REPOSITORY_URL, SOURCE_REF, public_web};
use crate::web::Web;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sigstore_trust_root::{TrustedRoot, TufConfig};
use sigstore_types::{Artifact as Signed, Bundle, Sha256Hash, SignatureContent, Statement};
use sigstore_verify::{IdentityMatcher, VerificationPolicy, Verifier};

const ISSUER: &str = "https://token.actions.githubusercontent.com";
pub const PROVENANCE: &str = "https://slsa.dev/provenance/v1";

pub async fn authenticate(web: &Web, item: &Release, name: &str, platform: &str) -> Result<(Artifact, String)> {
    let commit = if item.public_web { public_web::tagged_commit(web, &item.tag).await? } else { tagged_commit(web, &item.tag).await? };
    let trusted = TrustedRoot::from_tuf(TufConfig::production().without_cache()).await.context("refresh Sigstore trust")?;
    let verifier = Verifier::new(&trusted)?;
    let manifest = item.metadata(web, "release-manifest.json").await?;
    for (proof, predicate) in [("manifest.cosign.bundle.json", None), ("release-signatures.sigstore.json", Some(PROVENANCE))] {
        let proof = item.metadata(web, proof).await?;
        verify(&verifier, &proof, "release.yml", &commit, predicate, manifest.as_slice()).context("release manifest verification failed")?;
    }
    let artifact = manifest_package(&manifest, item, &commit, name, platform)?;
    let proof = item.metadata(web, "build-provenance.sigstore.json").await?;
    verify(&verifier, &proof, "ci.yml", &commit, Some(PROVENANCE), Sha256Hash::from_hex(&artifact.sha256)?).context("package build provenance verification failed")?;
    Ok((artifact, commit))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct GitObject {
    r#type: String,
    sha: String,
}

/// Either kind of answer about a tag.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Reference {
    r#ref: String,
    tag: String,
    object: GitObject,
}

async fn tagged_commit(web: &Web, tag: &str) -> Result<String> {
    let found: Reference = api(web, &format!("/git/ref/tags/{tag}")).await?;
    if found.r#ref != format!("refs/tags/{tag}") || found.object.r#type != "tag" || !COMMIT.is_match(&found.object.sha) {
        bail!("release has no matching annotated tag");
    }
    let found: Reference = api(web, &format!("/git/tags/{}", found.object.sha)).await?;
    if found.tag != tag || found.object.r#type != "commit" || !COMMIT.is_match(&found.object.sha) {
        bail!("release tag does not point to a commit");
    }
    Ok(found.object.sha)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
    schema: i64,
    repository: String,
    source_ref: String,
    source_commit: String,
    tag: String,
    version: String,
    channel: String,
    assets: Vec<Artifact>,
}

pub fn manifest_package(manifest: &[u8], item: &Release, commit: &str, name: &str, platform: &str) -> Result<Artifact> {
    let m: Manifest = crate::json::decode(manifest)?;
    let channel = if item.prerelease { "preview" } else { "stable" };
    if m.schema != 1
        || m.repository != REPOSITORY
        || m.source_ref != SOURCE_REF
        || m.source_commit != commit
        || m.tag != item.tag
        || format!("v{}", m.version) != item.tag
        || m.channel != channel
    {
        bail!("signed manifest does not match the release tag");
    }
    let mut named = m.assets.into_iter().filter(|a| a.name == name);
    let asset = match (named.next(), named.next()) {
        (Some(a), None) if a.platform == platform && a.size > 0 && a.size <= PACKAGE_LIMIT && DIGEST.is_match(&a.sha256) => a,
        _ => bail!("signed manifest does not uniquely identify a valid compatible package"),
    };
    let remote = item.asset(name)?;
    if !item.public_web && remote.size != asset.size || remote.digest != format!("sha256:{}", asset.sha256) {
        bail!("public release asset metadata differs from the signed manifest");
    }
    Ok(asset)
}

/// The bundle must hold a signature over artifact by this workflow on GitHub's
/// own machines, for this commit, recorded in the public transparency log.
pub fn verify<'a>(verifier: &Verifier, bundle: &[u8], workflow: &str, commit: &str, predicate: Option<&str>, artifact: impl Into<Signed<'a>>) -> Result<()> {
    let bundle: Bundle = serde_json::from_slice(bundle)?;
    let identity = IdentityMatcher::Uri(format!("{REPOSITORY_URL}/.github/workflows/{workflow}@{SOURCE_REF}"));
    let result = verifier.verify(artifact, &bundle, &VerificationPolicy::new(identity, ISSUER))?;
    if !(result.certificate_verified() && result.sct_verified() && result.tlog_verified() && result.identity_policy_checked()) || result.verified_timestamps().is_empty() {
        bail!("the Sigstore proof is incomplete");
    }
    let claims = &result.certificate().context("the Sigstore proof has no certificate")?.ci_claims;
    let expected = [
        ("source repository", &claims.source_repository_uri, REPOSITORY_URL),
        ("source branch", &claims.source_repository_ref, SOURCE_REF),
        ("source commit", &claims.source_repository_digest, commit),
        ("workflow commit", &claims.build_signer_digest, commit),
        ("build machine", &claims.runner_environment, "github-hosted"),
    ];
    for (what, claim, want) in expected {
        if claim.as_deref() != Some(want) {
            bail!("the Sigstore certificate names another {what}");
        }
    }
    let signed = match &bundle.content {
        SignatureContent::DsseEnvelope(envelope) => Some(serde_json::from_slice::<Statement>(envelope.payload.as_bytes())?.predicate_type),
        _ => None,
    };
    if signed.as_deref() != predicate {
        bail!("unexpected Sigstore signature or provenance type");
    }
    Ok(())
}
