//! Where problems are reported besides this computer: a webhook and e-mail. Both hold secrets, so all of it is in the
//! operating system's vault, and what is shown leaves the secrets out.
use super::{Native, SERVICE, SecretMissing, Vault, gone};
use crate::errors::join;
use anyhow::{Context, Result, anyhow, bail};
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use reqwest::redirect;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

const CHANNELS: &str = "alert-channels-v1";
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mail {
    pub server: String,
    /// 465 speaks TLS from the start; every other one has to switch to it before anything is sent.
    pub port: u16,
    pub user: String,
    /// Empty when shown, and when saved to keep the one before.
    pub password: String,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Channels {
    webhook: String,
    mail: Option<Mail>,
}

/// The channels without their secrets.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct Shown {
    /// The host of the webhook; its path is the secret.
    pub webhook: String,
    pub mail: Option<Mail>,
}

fn read(vault: &dyn Vault) -> Result<Channels> {
    match vault.get(CHANNELS) {
        Ok(text) => serde_json::from_str(&text).map_err(|_| anyhow!("the saved alert channels cannot be read; set them again")),
        Err(e) if e.is::<SecretMissing>() => Ok(Channels::default()),
        Err(e) => Err(e),
    }
}

fn write(vault: &dyn Vault, channels: &Channels) -> Result<()> {
    if channels.webhook.is_empty() && channels.mail.is_none() {
        return gone(vault.delete(CHANNELS));
    }
    vault.set(CHANNELS, &serde_json::to_string(channels)?)
}

fn webhook_url(text: &str) -> Result<Url> {
    let url = Url::parse(text.trim()).ok().filter(|u| u.scheme() == "https" && u.host_str().is_some() && u.username().is_empty() && u.password().is_none());
    url.context("the webhook must be an https:// address without a user name")
}

fn mailbox(text: &str) -> Result<Mailbox> {
    text.trim().parse().map_err(|_| anyhow!("{text:?} is not an e-mail address"))
}

fn check_mail(mail: &Mail) -> Result<()> {
    let host = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    if mail.server.is_empty() || !mail.server.chars().all(host) || mail.port == 0 {
        bail!("enter the mail server, such as smtp.example.com, and its port");
    }
    if mail.user.is_empty() != mail.password.is_empty() {
        bail!("a mail server that needs a sign-in needs both the user name and the password");
    }
    mailbox(&mail.from)?;
    mailbox(&mail.to).map(drop)
}

fn set_webhook(vault: &dyn Vault, url: &str) -> Result<()> {
    let mut channels = read(vault)?;
    channels.webhook = if url.trim().is_empty() { String::new() } else { webhook_url(url)?.into() };
    write(vault, &channels)
}

fn set_mail(vault: &dyn Vault, mail: Option<Mail>) -> Result<()> {
    let mut channels = read(vault)?;
    let mail = mail.map(|mut mail| {
        // The saved password goes only to the server and user it was given for.
        if let Some(old) = channels.mail.as_ref().filter(|old| mail.password.is_empty() && (&old.server, &old.user) == (&mail.server, &mail.user)) {
            mail.password.clone_from(&old.password);
        }
        mail
    });
    mail.as_ref().map_or(Ok(()), check_mail)?;
    channels.mail = mail;
    write(vault, &channels)
}

fn show(channels: Channels) -> Shown {
    let host = |url: Url| url.host_str().unwrap_or_default().to_owned();
    Shown { webhook: webhook_url(&channels.webhook).map(host).unwrap_or_default(), mail: channels.mail.map(|mail| Mail { password: String::new(), ..mail }) }
}

/// What a service expects in the body; every other one gets the text and its parts.
fn body(host: &str, computer: &str, title: &str, detail: &str) -> Value {
    let text = format!("{title} on {computer}: {detail}");
    let at = |domain: &str| host == domain || host.strip_suffix(domain).is_some_and(|rest| rest.ends_with('.'));
    if at("slack.com") {
        json!({"text": text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")})
    } else if at("discord.com") || at("discordapp.com") {
        json!({"content": text, "allowed_mentions": {"parse": []}})
    } else if at("webhook.office.com") || at("logic.azure.com") || at("powerplatform.com") {
        let card = json!({"type": "AdaptiveCard", "version": "1.4", "body": [{"type": "TextBlock", "text": text, "wrap": true}]});
        json!({"type": "message", "attachments": [{"contentType": "application/vnd.microsoft.card.adaptive", "content": card}]})
    } else {
        json!({"text": text, "computer": computer, "problem": title, "detail": detail})
    }
}

async fn post(url: &Url, body: &Value) -> Result<()> {
    let http = reqwest::Client::builder().timeout(TIMEOUT).redirect(redirect::Policy::none()).build()?;
    // The address is a secret, so no error may show it.
    let request = http.post(url.clone()).header("Content-Type", "application/json").body(body.to_string());
    let answer = request.send().await.map_err(|e| anyhow!("the webhook could not be reached: {}", e.without_url()))?;
    if !answer.status().is_success() {
        bail!("the webhook answered {}", answer.status());
    }
    Ok(())
}

fn message(mail: &Mail, computer: &str, title: &str, detail: &str) -> Result<Message> {
    let subject = format!("[{computer}] {title}").replace(['\r', '\n'], " ");
    let text = format!("{title} on {computer}\n\n{detail}\n\nSent by GitHub Runner Manager.\n");
    Ok(Message::builder().from(mailbox(&mail.from)?).to(mailbox(&mail.to)?).subject(subject).body(text)?)
}

async fn email(mail: &Mail, message: Message) -> Result<()> {
    type Smtp = AsyncSmtpTransport<Tokio1Executor>;
    let builder = if mail.port == 465 { Smtp::relay(&mail.server) } else { Smtp::starttls_relay(&mail.server) }?;
    let mut builder = builder.port(mail.port).timeout(Some(TIMEOUT));
    if !mail.user.is_empty() {
        builder = builder.credentials(Credentials::new(mail.user.clone(), mail.password.clone()));
    }
    builder.build().send(message).await.map(drop).map_err(|e| anyhow!("the mail server {} did not take the message: {e}", mail.server))
}

async fn blocking<T: Send + 'static>(work: impl FnOnce(&dyn Vault) -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(move || work(&Native::new(SERVICE))).await?
}

/// The channels without their secrets.
pub async fn shown() -> Result<Shown> {
    blocking(|vault| read(vault).map(show)).await
}

/// An empty address removes the webhook.
pub async fn save_webhook(url: String) -> Result<()> {
    blocking(move |vault| set_webhook(vault, &url)).await
}

pub async fn save_mail(mail: Option<Mail>) -> Result<()> {
    blocking(move |vault| set_mail(vault, mail)).await
}

/// Sends one message over every channel. Without a channel it does nothing.
pub async fn send(computer: &str, title: &str, detail: &str) -> Result<()> {
    let channels = blocking(read).await?;
    let webhook = async {
        if channels.webhook.is_empty() {
            return Ok(());
        }
        let url = webhook_url(&channels.webhook)?;
        post(&url, &body(url.host_str().unwrap_or_default(), computer, title, detail)).await
    };
    let mail = async {
        let Some(mail) = &channels.mail else { return Ok(()) };
        email(mail, message(mail, computer, title, detail)?).await
    };
    let (webhook, mail) = tokio::join!(webhook, mail);
    join([webhook, mail])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{Server, reply};
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Memory(Mutex<HashMap<String, String>>);

    impl Vault for Memory {
        fn get(&self, id: &str) -> Result<String> {
            self.0.lock().unwrap().get(id).cloned().ok_or_else(|| SecretMissing.into())
        }
        fn set(&self, id: &str, secret: &str) -> Result<()> {
            self.0.lock().unwrap().insert(id.into(), secret.into());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<()> {
            self.0.lock().unwrap().remove(id).map(drop).ok_or_else(|| SecretMissing.into())
        }
    }

    fn mail() -> Mail {
        Mail { server: "smtp.example.com".into(), port: 587, user: "me".into(), password: "secret".into(), from: "a@example.com".into(), to: "Ops <b@example.com>".into() }
    }

    #[test]
    fn channels_are_checked_and_shown_without_secrets() {
        let vault = Memory::default();
        for bad in ["http://hooks.example.com/x", "https://me:pw@example.com/", "hooks", "file:///etc/passwd"] {
            assert!(set_webhook(&vault, bad).is_err(), "{bad}");
        }
        set_webhook(&vault, " https://hooks.slack.com/services/T0/B0/hidden ").unwrap();
        for bad in [
            Mail { server: "smtp.example.com/x".into(), ..mail() },
            Mail { port: 0, ..mail() },
            Mail { to: "nobody".into(), ..mail() },
            Mail { password: String::new(), ..mail() },
        ] {
            assert!(set_mail(&vault, Some(bad)).is_err());
        }
        set_mail(&vault, Some(mail())).unwrap();
        let now = show(read(&vault).unwrap());
        assert!(now.webhook == "hooks.slack.com" && now.mail == Some(Mail { password: String::new(), ..mail() }));
        // An unchanged password stays, but is never sent to another server.
        set_mail(&vault, Some(Mail { password: String::new(), port: 465, ..mail() })).unwrap();
        assert_eq!(read(&vault).unwrap().mail.unwrap().password, "secret");
        assert!(set_mail(&vault, Some(Mail { password: String::new(), server: "other.example.com".into(), ..mail() })).is_err());
        set_mail(&vault, None).unwrap();
        set_webhook(&vault, "").unwrap();
        assert!(vault.0.lock().unwrap().is_empty());
    }

    #[test]
    fn each_service_gets_the_body_it_reads() {
        let of = |host: &str| body(host, "sun", "Low disk", "<1 GiB");
        assert_eq!(of("hooks.slack.com")["text"], "Low disk on sun: &lt;1 GiB");
        assert_eq!(of("discord.com")["content"], "Low disk on sun: <1 GiB");
        assert_eq!(of("x.webhook.office.com")["attachments"][0]["content"]["body"][0]["text"], "Low disk on sun: <1 GiB");
        assert_eq!(of("notslack.com")["problem"], "Low disk");
        let sent = String::from_utf8(message(&mail(), "sun", "Low\r\nBcc: x@example.com", "text").unwrap().formatted()).unwrap();
        let (headers, _) = sent.split_once("\r\n\r\n").unwrap();
        assert!(!headers.contains("\nBcc:"), "{headers}");
    }

    #[tokio::test]
    async fn a_webhook_that_fails_does_not_show_its_address() {
        let server = Server::start(|request| reply(if request.path == "/ok" { 200 } else { 404 }, "")).await;
        let url = |path: &str| Url::parse(&format!("{}{path}", server.url)).unwrap();
        post(&url("/ok"), &json!({"text": "x"})).await.unwrap();
        assert_eq!(server.requests()[0].body, r#"{"text":"x"}"#);
        assert_eq!(server.requests()[0].header("content-type"), "application/json");
        for bad in [url("/hidden"), Url::parse("http://127.0.0.1:1/hidden").unwrap()] {
            let error = format!("{:#}", post(&bad, &json!({})).await.unwrap_err());
            assert!(!error.contains("hidden"), "{error}");
        }
    }
}
