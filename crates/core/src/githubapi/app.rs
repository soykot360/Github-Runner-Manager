use super::{API, Client, Credential, StatusCode, User, valid_token};
use anyhow::{Result, anyhow, bail};
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeyPair;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, KeyPair as _};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jiff::{SignedDuration, Timestamp};
use reqwest::Method;
use rustls_pki_types::PrivateKeyDer;
use rustls_pki_types::pem::PemObject;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Mutex;

/// A GitHub App's RSA private key.
#[derive(Clone)]
pub struct AppKey {
    pair: Arc<KeyPair>,
    pkcs1: Vec<u8>,
}

impl AppKey {
    /// Reads a GitHub App private key in PEM (PKCS#1 or PKCS#8) or the base64
    /// DER form the vault stores.
    pub fn parse(data: &[u8]) -> Result<AppKey> {
        let der = match PrivateKeyDer::from_pem_slice(data) {
            Ok(key) => key.secret_der().to_vec(),
            Err(_) => STANDARD.decode(data).unwrap_or_else(|_| data.to_vec()),
        };
        let pkcs1 = match pkcs8::PrivateKeyInfoRef::try_from(der.as_slice()) {
            Ok(info) if info.algorithm.oid.to_string() != "1.2.840.113549.1.1.1" => bail!("a GitHub App private key must be an RSA key"),
            Ok(info) => info.private_key.as_bytes().to_vec(),
            Err(_) => der,
        };
        let pair = KeyPair::from_der(&pkcs1).map_err(|e| match e.to_string().as_str() {
            "TooSmall" => anyhow!("the GitHub App private key is shorter than 2048 bits"),
            _ => anyhow!("not a GitHub App private key: use the .pem file GitHub gave you"),
        })?;
        if pair.public_modulus_len() < 256 {
            bail!("the GitHub App private key is shorter than 2048 bits");
        }
        Ok(AppKey { pair: Arc::new(pair), pkcs1 })
    }

    /// The compact form kept in the OS vault.
    pub fn encode(&self) -> String {
        STANDARD.encode(&self.pkcs1)
    }

    pub fn public_key(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }
}

/// A GitHub App's identity: its ID and private key. Requests made with the key
/// itself only reach /app endpoints; everything else uses short-lived
/// installation tokens.
#[derive(Clone)]
pub struct App {
    pub id: i64,
    pub key: AppKey,
    pub(super) base: String,
}

/// The App as GitHub reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppInfo {
    pub id: i64,
    pub slug: String,
    pub name: String,
}

/// Where an App is installed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Installation {
    pub id: i64,
    pub account: User,
    #[serde(rename = "target_type")]
    pub target: String,
    /// "all" or "selected".
    pub repository_selection: String,
}

impl App {
    pub fn new(id: i64, key: AppKey) -> App {
        App { id, key, base: API.into() }
    }

    /// Signs a token GitHub accepts as the App itself for up to nine minutes.
    pub(super) fn jwt(&self, now: Timestamp) -> Result<String> {
        if self.id <= 0 {
            bail!("a GitHub App ID and private key are required");
        }
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#);
        // Backdated a minute for clock drift; GitHub refuses tokens over ten minutes.
        let now = now.as_second();
        let claims = json!({"iat": now - 60, "exp": now + 9 * 60, "iss": self.id.to_string()});
        let unsigned = format!("{header}.{}", URL_SAFE_NO_PAD.encode(claims.to_string()));
        let mut signature = vec![0; self.key.pair.public_modulus_len()];
        self.key
            .pair
            .sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), unsigned.as_bytes(), &mut signature)
            .map_err(|_| anyhow!("could not sign with the GitHub App private key"))?;
        Ok(format!("{unsigned}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }

    /// A client authenticated as the App, for /app endpoints.
    fn client(&self) -> Result<Client> {
        let mut client = Client::new(&self.jwt(Timestamp::now())?)?;
        client.base.clone_from(&self.base);
        Ok(client)
    }

    /// Reads the App and the installations it can act through.
    pub async fn describe(&self) -> Result<(AppInfo, Vec<Installation>)> {
        let client = self.client()?;
        Ok((client.get("/app").await?, client.get("/app/installations?per_page=100").await?))
    }

    /// A client that acts through one installation. Its token is requested when
    /// first needed and renewed shortly before it expires. account is where the
    /// App is installed, as saved with the profile.
    pub fn installation(&self, id: i64, account: User, target: &str) -> Result<Client> {
        if id <= 0 {
            bail!("choose where the GitHub App is installed");
        }
        self.jwt(Timestamp::now())?;
        let source = InstallationToken { app: self.clone(), id, current: Mutex::new(None) };
        let installed = Installation { id, account, target: target.into(), ..Default::default() };
        let mut client = Client::with(Credential::Installation(Arc::new(source)), Some(installed))?;
        client.base.clone_from(&self.base);
        Ok(client)
    }
}

pub(super) struct InstallationToken {
    app: App,
    id: i64,
    current: Mutex<Option<(String, Timestamp)>>,
}

impl InstallationToken {
    pub(super) async fn get(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct Issued {
            #[serde(default)]
            token: String,
            #[serde(default)]
            expires_at: Timestamp,
        }
        let mut current = self.current.lock().await;
        if let Some((token, expires)) = &*current
            && expires.duration_since(Timestamp::now()) > SignedDuration::from_mins(5)
        {
            return Ok(token.clone());
        }
        let path = format!("/app/installations/{}/access_tokens", self.id);
        // Boxed: the App's client could in theory be an installation client again.
        let client = self.app.client()?;
        let issued: Issued = Box::pin(client.send(Method::POST, &path, StatusCode::CREATED, Some(json!({})))).await?;
        if !valid_token(&issued.token) {
            bail!("GitHub returned an unusable installation token");
        }
        *current = Some((issued.token.clone(), issued.expires_at));
        Ok(issued.token)
    }
}
