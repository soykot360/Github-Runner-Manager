//! Saved GitHub accounts.
use crate::shared::read_token;
use crate::tree::{Args, Call, Cmd, cmd, group};
use anyhow::{Context, Result, anyhow, bail};
use ghrunner_core::accounts::{self, Profiles};
use serde_json::json;
use std::io::Read;
use zeroize::Zeroizing;

pub fn account() -> Cmd {
    group(
        "account",
        "Manage local GitHub account profiles",
        vec![
            cmd("connect-browser", "Authorize using the project GitHub OAuth App", Args::None, connect_browser)
                .example("ghrunner account connect-browser")
                .hidden(!accounts::device_configured())
                .flag("private-repos", "Request GitHub's broad repo scope for private repository access"),
            cmd("add", "Save a personal access token for github.com", Args::None, async |c: &Call| {
                let token = token(c, c.on("token-stdin")).await?;
                c.io.output(&c.until(Profiles::open().await?.add(&token)).await?)
            })
            .flag("token-stdin", TOKEN_STDIN),
            cmd("add-app", "Save a GitHub App installation as an account; it requests short-lived tokens itself", Args::None, add_app)
                .example("ghrunner account add-app --app-id 123456 --key-file ~/Downloads/app.private-key.pem --installation 7890")
                .int("app-id", 0, APP_ID)
                .required()
                .text("key-file", "", KEY_FILE)
                .required()
                .int("installation", 0, "Installation ID; optional when the App is installed in one place"),
            cmd("app-installations", "List where a GitHub App is installed, to choose one for add-app", Args::None, async |c: &Call| {
                let key = read_key(&c.text("key-file"))?;
                let (app, installations) = c.until(accounts::app_installations(c.int("app-id"), &key)).await?;
                c.io.output(&json!({"app": app, "installations": installations}))
            })
            .int("app-id", 0, APP_ID)
            .required()
            .text("key-file", "", KEY_FILE)
            .required(),
            cmd("rotate-app-key ID", "Replace a GitHub App account's private key after GitHub accepts the new one", Args::Exactly(1), async |c: &Call| {
                let key = read_key(&c.text("key-file"))?;
                c.until(Profiles::open().await?.rotate_app_key(&c.args[0], &key)).await
            })
            .text("key-file", "", "Path to the new private key (.pem)")
            .required(),
            cmd("rotate ID", "Replace an account's token with a new one for the same GitHub identity", Args::Exactly(1), async |c: &Call| {
                let token = token(c, c.on("token-stdin")).await?;
                c.until(Profiles::open().await?.rotate(&c.args[0], &token)).await
            })
            .flag("token-stdin", TOKEN_STDIN),
            cmd("gh-sessions", "List accounts already signed in to GitHub CLI", Args::None, async |c: &Call| {
                c.io.output(&c.until(accounts::cli_sessions()).await?)
            }),
            cmd("connect-gh LOGIN", "Connect a github.com GitHub CLI session without saving a token copy", Args::Exactly(1), async |c: &Call| {
                c.io.output(&c.within(45, async { Profiles::open().await?.add_cli(&c.args[0]).await }).await?)
            })
            .example("ghrunner account connect-gh octocat"),
            cmd("rename ID NAME", "Set the local display name for an account", Args::Exactly(2), async |c: &Call| {
                Profiles::open().await?.rename(&c.args[0], &c.args[1])
            }),
            cmd("default [ID]", "Set the default account, or clear it when no ID is supplied", Args::AtMost(1), async |c: &Call| {
                Profiles::open().await?.set_default(c.args.first().map_or("", |id| id))
            }),
            cmd("list", "List saved accounts", Args::None, async |c: &Call| c.io.output(&Profiles::open().await?.list()?)),
            cmd("remove ID", "Remove a saved account and its vault credential", Args::Exactly(1), async |c: &Call| {
                Profiles::open().await?.remove(&c.args[0])
            }),
            cmd("check-access SCOPE [OWNER [REPOSITORY]]", "Probe identity and read-only GitHub access without changing any runner", Args::Between(1, 3), async |c: &Call| {
                let args: Vec<_> = c.args.iter().map(String::as_str).collect();
                let (scope, owner, repository) = match args[..] {
                    ["identity"] => ("identity", "", ""),
                    ["repo", owner, repository] => ("repo", owner, repository),
                    ["org", organization] => ("org", organization, ""),
                    _ => bail!("use identity, repo OWNER REPOSITORY, or org ORGANIZATION"),
                };
                c.io.output(&c.within(45, async { c.client("github.com").await?.validate_access(scope, owner, repository).await }).await?)
            }),
            cmd("verify", "Check that the selected account still works and show who it acts as", Args::None, async |c: &Call| {
                c.io.output(&c.within(30, async { c.client("github.com").await?.self_user().await }).await?)
            }),
        ],
    )
}

const TOKEN_STDIN: &str = "Read one token from a pipe or redirected standard input";
const APP_ID: &str = "GitHub App ID, from the App's settings page";
const KEY_FILE: &str = "Path to the App's private key (.pem); its contents go to the OS vault, the file is not kept";

async fn token(c: &Call, from_stdin: bool) -> Result<Zeroizing<String>> {
    if c.io.terminal() {
        return read_token(c.io.hidden(&c.cancel, "GitHub token: ").await?.as_bytes());
    }
    if !from_stdin {
        bail!("use a terminal or pass --token-stdin with redirected input");
    }
    c.secret("GitHub token", true).await
}

/// Reads a private key file without following it into huge or special files.
fn read_key(path: &str) -> Result<Zeroizing<Vec<u8>>> {
    const LIMIT: u64 = 16 << 10;
    let info = std::fs::metadata(path).with_context(|| format!("read {path}"))?;
    if !info.is_file() || info.len() > LIMIT {
        bail!("--key-file must be the App's .pem file");
    }
    let mut key = Zeroizing::new(Vec::with_capacity(LIMIT as usize));
    std::fs::File::open(path).and_then(|f| f.take(LIMIT).read_to_end(&mut key)).with_context(|| format!("read {path}"))?;
    Ok(key)
}

async fn add_app(c: &Call) -> Result<()> {
    let key = read_key(&c.text("key-file"))?;
    let (id, mut installation) = (c.int("app-id"), c.int("installation"));
    if installation == 0 {
        let (_, installed) = c.until(accounts::app_installations(id, &key)).await?;
        let [only] = &installed[..] else {
            let places: Vec<_> = installed.iter().map(|i| format!("{} ({})", i.id, i.account.login)).collect();
            bail!("the App is installed in {} places; pass --installation: {}", installed.len(), places.join(", "));
        };
        installation = only.id;
    }
    c.io.output(&c.until(Profiles::open().await?.add_app(id, &key, installation)).await?)
}

async fn connect_browser(c: &Call) -> Result<()> {
    let session = c.until(accounts::start_device(c.on("private-repos"))).await?;
    c.io.say(&format!("Open https://github.com/login/device and enter {}. Press Ctrl+C to cancel.", session.prompt.user_code));
    let token = Zeroizing::new(c.until(session.wait()).await?);
    c.io.output(&c.until(Profiles::open().await?.add(&token)).await?)
}

pub fn setup() -> Cmd {
    cmd("setup", "Check encrypted local storage and guide the first account connection", Args::None, async |c: &Call| {
        if !c.io.terminal() {
            bail!("setup requires an interactive terminal. Use account connect-gh or account add --token-stdin for automation");
        }
        Profiles::open().await?.check_state()?;
        c.io.say("Encrypted local storage is ready.");
        let sessions = c.until(accounts::cli_sessions()).await.unwrap_or_default();
        if let Some(session) = sessions.iter().find(|s| s.active && s.state == "success" && s.host == "github.com") {
            c.io.prompt(&format!("Use your active GitHub CLI session, {} on {}? [Y/n] ", session.login, session.host));
            let answer = c.io.line(&c.cancel).await.ok().filter(|l| l.ends_with('\n'));
            let answer = answer.ok_or_else(|| anyhow!("setup canceled before account authorization"))?;
            if ["", "y", "yes"].contains(&answer.trim().to_lowercase().as_str()) {
                return c.io.output(&c.until(Profiles::open().await?.add_cli(&session.login)).await?);
            }
        }
        c.io.say("Enter a personal access token, or press Ctrl+C to leave setup. Run account gh-sessions to see more hosts.");
        let token = token(c, false).await?;
        c.io.output(&c.within(30, async { Profiles::open().await?.add(&token).await }).await?)
    })
    .example("ghrunner setup\nghrunner account connect-gh octocat")
}
