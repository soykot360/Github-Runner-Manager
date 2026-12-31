//! The secret store of the operating system. Names, attributes and encodings
//! are the ones every earlier version used, so saved secrets stay readable.
use super::{SecretMissing, Vault};
use anyhow::{Result, anyhow};
use std::sync::Arc;

pub struct Native {
    service: Arc<str>,
}

impl Native {
    pub fn new(service: &str) -> Native {
        Native { service: service.into() }
    }

    /// Runs on a thread of its own: the store may block, also while it asks
    /// the person to unlock it.
    fn run<T: Send>(&self, operation: &str, work: impl FnOnce(&str) -> Result<T> + Send) -> Result<T> {
        let service = &*self.service;
        let result = std::thread::scope(|s| s.spawn(move || work(service)).join());
        match result {
            Ok(Err(e)) if e.is::<SecretMissing>() => Err(e),
            Ok(Ok(value)) => Ok(value),
            // The store's own message can hold account names.
            _ => Err(anyhow!("OS vault could not {operation} credential; check that the user vault is available and unlocked")),
        }
    }
}

impl Vault for Native {
    fn get(&self, id: &str) -> Result<String> {
        self.run("read", |service| store::get(service, id))
    }

    fn set(&self, id: &str, secret: &str) -> Result<()> {
        self.run("store", |service| store::set(service, id, secret))
    }

    fn delete(&self, id: &str) -> Result<()> {
        self.run("delete", |service| store::delete(service, id))
    }
}

/// The freedesktop.org Secret Service, such as GNOME Keyring or KWallet.
#[cfg(target_os = "linux")]
mod store {
    use super::SecretMissing;
    use anyhow::{Result, bail};
    use futures_util::StreamExt;
    use serde::de::DeserializeOwned;
    use std::collections::HashMap;
    use zbus::zvariant::{DynamicType, Type};
    use zbus::{Connection, ObjectPath, OwnedObjectPath, OwnedVariant, Proxy, Variant};

    const BUS: &str = "org.freedesktop.secrets";
    const ROOT: &str = "/org/freedesktop/secrets";
    const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
    const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";

    /// Session, parameters, value and content type.
    type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

    struct Service(Connection);

    impl Service {
        async fn connect() -> Result<Service> {
            Ok(Service(Connection::session().await?))
        }

        async fn call<R: DeserializeOwned + Type>(&self, path: &ObjectPath<'_>, interface: &str, method: &str, args: &(impl serde::Serialize + DynamicType)) -> Result<R> {
            let interface = format!("org.freedesktop.Secret.{interface}");
            let reply = self.0.call_method(Some(BUS), path, Some(interface.as_str()), method, args).await?;
            Ok(reply.body().deserialize()?)
        }

        async fn root<R: DeserializeOwned + Type>(&self, method: &str, args: &(impl serde::Serialize + DynamicType)) -> Result<R> {
            self.call(&ObjectPath::try_from(ROOT)?, "Service", method, args).await
        }

        /// Lets the service ask the person, if it wants to, and returns the answer.
        async fn prompt(&self, prompt: &OwnedObjectPath) -> Result<Option<OwnedVariant>> {
            if prompt.as_str() == "/" {
                return Ok(None);
            }
            let proxy = Proxy::new(&self.0, BUS, prompt, "org.freedesktop.Secret.Prompt").await?;
            let mut completed = proxy.receive_signal("Completed").await?;
            proxy.call_method("Prompt", &"").await?;
            let Some(answer) = completed.next().await else { bail!("the secret service went away") };
            let (dismissed, result): (bool, OwnedVariant) = answer.body().deserialize()?;
            if dismissed {
                bail!("the prompt was dismissed");
            }
            Ok(Some(result))
        }

        async fn unlock(&self, path: &OwnedObjectPath) -> Result<()> {
            let (mut unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = self.root("Unlock", &(vec![path],)).await?;
            if let Some(more) = self.prompt(&prompt).await? {
                unlocked.extend(Vec::<OwnedObjectPath>::try_from(more)?);
            }
            match unlocked.as_slice() {
                [only] if only == path || path.as_str() == DEFAULT => Ok(()),
                _ => bail!("the secret service unlocked something else"),
            }
        }

        /// The login collection, or the default one where there is none.
        async fn collection(&self) -> Result<OwnedObjectPath> {
            let service = Proxy::new(&self.0, BUS, ROOT, "org.freedesktop.Secret.Service").await?;
            let collections = service.get_property::<Vec<OwnedObjectPath>>("Collections").await;
            let has_login = collections.is_ok_and(|all| all.iter().any(|p| p.as_str() == LOGIN));
            let collection = OwnedObjectPath::try_from(if has_login { LOGIN } else { DEFAULT })?;
            self.unlock(&collection).await?;
            Ok(collection)
        }

        async fn find(&self, service: &str, id: &str) -> Result<OwnedObjectPath> {
            let wanted = HashMap::from([("username", id), ("service", service)]);
            let collection = self.collection().await?;
            let found: Vec<OwnedObjectPath> = self.call(&collection, "Collection", "SearchItems", &(wanted,)).await?;
            match found.into_iter().next() {
                Some(item) => Ok(item),
                None => bail!(SecretMissing),
            }
        }

        async fn session(&self) -> Result<OwnedObjectPath> {
            let (_, session): (OwnedVariant, OwnedObjectPath) = self.root("OpenSession", &("plain", Variant::from(""))).await?;
            Ok(session)
        }
    }

    async fn read(service: &str, id: &str) -> Result<String> {
        let bus = Service::connect().await?;
        let item = bus.find(service, id).await?;
        bus.unlock(&item).await?;
        let (secret,): (Secret,) = bus.call(&item, "Item", "GetSecret", &(bus.session().await?,)).await?;
        Ok(String::from_utf8(secret.2)?)
    }

    async fn write(service: &str, id: &str, secret: &str) -> Result<()> {
        let bus = Service::connect().await?;
        let collection = bus.collection().await?;
        let properties = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Variant::from(format!("Password for '{id}' on '{service}'"))),
            ("org.freedesktop.Secret.Item.Attributes", Variant::from(HashMap::from([("username", id), ("service", service)]))),
        ]);
        let secret: Secret = (bus.session().await?, vec![], secret.into(), "text/plain; charset=utf-8".into());
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = bus.call(&collection, "Collection", "CreateItem", &(properties, secret, true)).await?;
        bus.prompt(&prompt).await.map(drop)
    }

    async fn remove(service: &str, id: &str) -> Result<()> {
        let bus = Service::connect().await?;
        let item = bus.find(service, id).await?;
        let prompt: OwnedObjectPath = bus.call(&item, "Item", "Delete", &()).await?;
        bus.prompt(&prompt).await.map(drop)
    }

    fn wait<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
        tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(work)
    }

    pub fn get(service: &str, id: &str) -> Result<String> {
        wait(read(service, id))
    }

    pub fn set(service: &str, id: &str, secret: &str) -> Result<()> {
        wait(write(service, id, secret))
    }

    pub fn delete(service: &str, id: &str) -> Result<()> {
        wait(remove(service, id))
    }
}

/// The login keychain through Apple's own tool, which every version used: the
/// keychain lets the program that saved an item read it without asking.
#[cfg(target_os = "macos")]
mod store {
    use super::SecretMissing;
    use anyhow::{Result, bail};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use std::io::Write;
    use std::process::{Command, Output, Stdio};

    const TOOL: &str = "/usr/bin/security";
    const PREFIX: &str = "go-keyring-base64:";
    /// The longest line `security -i` reads whole; it splits a longer one.
    const MAX_LINE: usize = 4095;

    fn check(output: Output) -> Result<String> {
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        if text.contains("could not be found") || String::from_utf8_lossy(&output.stderr).contains("could not be found") {
            bail!(SecretMissing);
        }
        if !output.status.success() {
            bail!("security failed");
        }
        Ok(text)
    }

    pub fn get(service: &str, id: &str) -> Result<String> {
        let text = check(Command::new(TOOL).args(["find-generic-password", "-s", service, "-wa", id]).output()?)?;
        let text = text.trim();
        match text.strip_prefix(PREFIX) {
            Some(encoded) => Ok(String::from_utf8(STANDARD.decode(encoded)?)?),
            None => Ok(text.into()),
        }
    }

    pub fn set(service: &str, id: &str, secret: &str) -> Result<()> {
        // Nothing here needs quoting: IDs and the service name are ours.
        let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if !plain(service) || !plain(id) {
            bail!("unexpected credential name");
        }
        let line = format!("add-generic-password -U -s {service} -a {id} -w {PREFIX}{}\n", STANDARD.encode(secret));
        if line.len() > MAX_LINE {
            bail!("the credential is too long for the keychain");
        }
        // Through its input, so the secret is not in the process list.
        let mut tool = Command::new(TOOL).arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        if let Some(mut input) = tool.stdin.take() {
            input.write_all(line.as_bytes())?;
        }
        if !tool.wait()?.success() {
            bail!("security failed");
        }
        Ok(())
    }

    pub fn delete(service: &str, id: &str) -> Result<()> {
        check(Command::new(TOOL).args(["delete-generic-password", "-s", service, "-a", id]).output()?).map(drop)
    }
}

/// Windows Credential Manager.
#[cfg(windows)]
mod store {
    use super::SecretMissing;
    use anyhow::{Result, bail};
    use std::{io, ptr, slice};
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn target(service: &str, id: &str) -> Vec<u16> {
        wide(&format!("{service}:{id}"))
    }

    fn check(ok: i32) -> Result<()> {
        if ok != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) {
            bail!(SecretMissing);
        }
        Err(error.into())
    }

    pub fn get(service: &str, id: &str) -> Result<String> {
        let mut found: *mut CREDENTIALW = ptr::null_mut();
        // SAFETY: the name is NUL-terminated and found receives an allocation that CredFree releases.
        check(unsafe { CredReadW(target(service, id).as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) })?;
        // SAFETY: CredReadW succeeded, so found and its blob are valid until CredFree.
        let blob = unsafe {
            let credential = &*found;
            let blob = match credential.CredentialBlobSize {
                0 => vec![],
                size => slice::from_raw_parts(credential.CredentialBlob, size as usize).to_vec(),
            };
            CredFree(found.cast());
            blob
        };
        Ok(String::from_utf8(blob)?)
    }

    pub fn set(service: &str, id: &str, secret: &str) -> Result<()> {
        if secret.len() > 2560 {
            bail!("the credential is too long for Credential Manager");
        }
        let (mut target, mut user, mut blob) = (target(service, id), wide(id), secret.as_bytes().to_vec());
        // SAFETY: an all-zero CREDENTIALW is a valid empty one.
        let mut credential: CREDENTIALW = unsafe { std::mem::zeroed() };
        credential.Type = CRED_TYPE_GENERIC;
        credential.TargetName = target.as_mut_ptr();
        credential.UserName = user.as_mut_ptr();
        credential.CredentialBlobSize = blob.len() as u32;
        credential.CredentialBlob = blob.as_mut_ptr();
        credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
        // SAFETY: every pointer refers to a buffer that outlives the call.
        check(unsafe { CredWriteW(&credential, 0) })
    }

    pub fn delete(service: &str, id: &str) -> Result<()> {
        // SAFETY: the name is NUL-terminated.
        check(unsafe { CredDeleteW(target(service, id).as_ptr(), CRED_TYPE_GENERIC, 0) })
    }
}
