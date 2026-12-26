//! Setting up a runner: new, like another one, or one set up by hand.
use super::names::registration_page;
use super::{apply_job_settings, default_name, job_settings, outbound};
use crate::shared::{blocking, split_list};
use crate::tree::{Args, Call, Cmd, cmd};
use crate::{incomplete, invalid};
use anyhow::{Result, anyhow, bail};
use ghrunner_core::githubapi::required_permission;
use ghrunner_core::runners::{self, FolderGrant, READ_ONLY, READ_WRITE, RESTRICTED, Request, account_token, default_user, find_remote, parse_target, token_source};

const FROM_STDIN: &str = "Read the registration token from standard input instead of using an account";
const DRY_RUN: &str = "Show every change without requesting a token or changing anything";

pub fn add() -> Cmd {
    let command = cmd("add", "Set up a runner on this computer: dedicated user, workspace, service and GitHub registration", Args::None, run_add)
        .long(
            r#"Set up a self-hosted runner on this computer.

Credentials: pass --registration-token-stdin with the token from the target's
"New self-hosted runner" settings page (no account needed), or let the
selected or default saved account request a token (--account ID).
Without --url in a terminal, add asks for each setting.

Exit codes: 0 done, 1 failed, 2 invalid request (nothing changed),
3 stopped partway (run the same command again to continue)."#,
        )
        .example(
            r#"ghrunner runner add --url https://github.com/OWNER/REPO --labels gpu --yes
echo "$TOKEN" | ghrunner runner add --url https://github.com/ORG --registration-token-stdin --read /srv/data --yes
ghrunner runner add --url https://github.com/OWNER/REPO --dry-run"#,
        )
        .text("url", "", "Repository or organization URL on github.com, e.g. https://github.com/OWNER/REPO")
        .flag("registration-token-stdin", FROM_STDIN)
        .text("name", "", "Runner name (default: this computer's name)")
        .text("labels", "", "Extra labels, comma separated; built-in labels are always kept")
        .text("group", "", "Runner group (organization runners only)")
        .text("workspace", "", format!("Work folder outside any home folder (default: under {}/work)", runners::base()))
        .text("create-user", "", "Name of the new non-admin user that runs jobs (default: ghr-NAME)")
        .text("existing-user", "", "Run jobs as this existing non-admin user instead")
        .list("read", "Give the runner read access to this folder (repeatable)")
        .list("write", "Give the runner read and write access to this folder (repeatable)")
        .text("profile", RESTRICTED, "restricted: no login, SSH or sudo, sandboxed service, rootless Docker only; standard: none of these limits")
        .flag("docker", "Let jobs use Docker: rootless Docker running as the runner user (Linux)")
        .flag("docker-rootful", "Add the user to the docker group instead (administrator-equivalent; needs --profile standard)")
        .text("outbound", "any", "any, or web: only DNS, HTTP and HTTPS ports leave this computer as the runner user, to any host (Linux, Windows)")
        .flag("replace", "Take over the name if GitHub already has a runner called that, e.g. from a computer that is gone")
        .flag("ephemeral", "Take one job, then unregister")
        .flag("jit", "Set up without registering; ghrunner runner jit NAME registers a single-use runner for each job")
        .flag("disable-update", "Turn off the runner's automatic updates")
        .flag("no-start-at-boot", "Do not start the service when the computer starts")
        .flag("dry-run", DRY_RUN)
        .yes("Apply without asking");
    job_settings(command, "")
}

fn or(text: String, default: String) -> String {
    if text.is_empty() { default } else { text }
}

async fn run_add(c: &Call) -> Result<()> {
    let mut url = c.text("url");
    let mut name = or(c.text("name"), default_name());
    let mut labels = c.text("labels");
    let mut credential = if c.on("registration-token-stdin") { Credential::Stdin } else { Credential::Account };
    let mut user = UserSettings {
        create: c.text("create-user"),
        existing: c.text("existing-user"),
        workspace: c.text("workspace"),
        folders: c.folders(),
        docker: c.on("docker") || c.on("docker-rootful"),
        outbound: outbound(c),
    };
    let guided = c.io.terminal() && url.is_empty() && credential == Credential::Account;
    if guided {
        let ask = async |question, default: &str| c.io.ask(&c.cancel, question, default).await;
        url = ask("GitHub repository or organization URL", "").await?;
        if ask("Credential: 1 = registration token from GitHub settings, 2 = saved account", "1").await? != "2" {
            credential = Credential::Terminal;
        }
        name = ask("Runner name", &name).await?;
        labels = ask("Extra labels, comma separated", &labels).await?;
        user.ask(c, &c.text("profile"), &name).await?;
    }
    let (create_user, user_name) = match (user.create.is_empty(), user.existing.is_empty()) {
        (false, false) => return Err(invalid(anyhow!("choose --create-user or --existing-user, not both"))),
        (_, false) => (false, user.existing),
        _ => (true, or(user.create, default_user(&name))),
    };
    let mut request = Request {
        target: parse_target(&url).map_err(invalid)?,
        name,
        labels: split_list(&labels),
        group: c.text("group"),
        ephemeral: c.on("ephemeral"),
        disable_update: c.on("disable-update"),
        user: user_name,
        create_user,
        workspace: user.workspace,
        folders: user.folders,
        docker: user.docker,
        docker_rootful: c.on("docker-rootful"),
        start_at_boot: !c.on("no-start-at-boot") && !c.on("jit"),
        profile: c.text("profile"),
        outbound: user.outbound,
        jit: c.on("jit"),
        replace: c.on("replace"),
        ..Request::default()
    };
    apply_job_settings(c, &mut request)?;
    submit(c, request, credential, guided).await
}

/// Where the registration token comes from.
#[derive(Clone, Copy, PartialEq)]
enum Credential {
    Account,
    Stdin,
    /// Pasted from the settings page on GitHub.
    Terminal,
}

/// The guided part of add for the runner user and its access.
struct UserSettings {
    create: String,
    existing: String,
    workspace: String,
    folders: Vec<FolderGrant>,
    docker: bool,
    outbound: String,
}

impl UserSettings {
    async fn ask(&mut self, c: &Call, profile: &str, name: &str) -> Result<()> {
        let ask = async |question: &str, default: &str| c.io.ask(&c.cancel, question, default).await;
        let new = ask("Runner user: 1 = create a dedicated restricted user, 2 = reuse an existing restricted user", "1").await? != "2";
        if new {
            self.create = ask("New user name", &or(self.create.clone(), default_user(name))).await?;
        } else {
            for (user, runners) in blocking(|| Ok(runners::users_of(runners::inventory()))).await? {
                c.io.say(&format!("  {user} runs {}", runners.join(", ")));
            }
            self.existing = ask("Existing user name", &self.existing).await?;
        }
        if let Some(note) = default_workspace(new, profile, &self.workspace, name) {
            c.io.say(&note);
        } else {
            self.workspace = ask(&format!("Work folder (empty for the default under {}/work)", runners::base()), &self.workspace).await?;
        }
        let mut folders = vec![];
        for (question, access) in [("Folders the runner may read, comma separated", READ_ONLY), ("Folders the runner may read and change, comma separated", READ_WRITE)] {
            let current: Vec<_> = self.folders.iter().filter(|f| f.access == access).map(|f| f.path.as_str()).collect();
            let paths = split_list(&ask(question, &current.join(",")).await?);
            folders.extend(paths.into_iter().map(|path| FolderGrant { path, access: access.into() }));
        }
        self.folders = folders;
        self.docker = ask("Docker for jobs: no, or rootless", if self.docker { "rootless" } else { "no" }).await?.to_lowercase().starts_with('r');
        let limit = ask("Outbound network: any, or web (DNS, HTTP and HTTPS only; Linux)", &or(self.outbound.clone(), "any".into())).await?;
        self.outbound = limit.strip_prefix("any").unwrap_or(&limit).to_owned();
        Ok(())
    }
}

/// Whether a new runner simply gets the default work folder, and what to tell
/// the person: it is for a new dedicated user with the restricted profile when
/// no folder was given.
pub fn default_workspace(new_user: bool, profile: &str, workspace: &str, name: &str) -> Option<String> {
    let default = new_user && workspace.is_empty() && ["", RESTRICTED].contains(&profile);
    let folder = runners::default_workspace(name);
    default.then(|| format!("Work folder: {folder} (the default for a new dedicated user with the restricted profile); pass --workspace to choose another"))
}

/// Reviews a new runner's plan, asks for consent and sets it up.
async fn submit(c: &Call, request: Request, credential: Credential, guided: bool) -> Result<()> {
    let target = request.target.clone();
    let described = match credential {
        Credential::Account => format!("Saved account; it requests a registration token just before registering ({})", required_permission(&target.scope)),
        _ => format!("Registration token from {}", target.settings_url()),
    };
    let previewed = request.clone();
    let plan = blocking(move || runners::preview(&previewed, &described)).await.map_err(invalid)?;
    if !plan.supported {
        return Err(invalid(anyhow!(plan.reason)));
    }
    if c.on("dry-run") {
        return c.io.output(&plan);
    }
    if guided || c.io.terminal() && !c.on("yes") {
        for item in &plan.review {
            c.io.say(&format!("{:<24} {}", item.title, item.detail));
            if !item.risk.is_empty() {
                c.io.say(&format!("{:<24} ! {}", "", item.risk));
            }
        }
        if !c.io.confirm(&c.cancel, "Apply these changes?").await {
            bail!("nothing was changed");
        }
    } else if !c.on("yes") {
        return Err(invalid(anyhow!("pass --yes to apply without a terminal, or --dry-run to review")));
    }
    // Asked for only when registration is still pending, so resuming a
    // registered runner needs no credential at all.
    let source = token_source(|| async move {
        if credential == Credential::Account {
            return account_token(c.client(&target.host).await?, target, false)().await;
        }
        if credential == Credential::Terminal {
            registration_page(c, &target);
        }
        Ok(c.secret("Registration token", credential == Credential::Stdin).await?.to_string())
    });
    c.io.output(&runners::add(&c.cancel, &request, source, &c.steps()).await.map_err(incomplete)?)
}

pub fn clone() -> Cmd {
    cmd("clone SOURCE", "Set up a new runner with the settings of a managed one", Args::Exactly(1), async |c: &Call| {
        let (source, name, user) = (&c.args[0], c.text("name"), c.text("user"));
        let mut request = runners::clone_request(source, &name).map_err(invalid)?;
        if !user.is_empty() && user != request.user {
            request.create_user = runners::load_record(source)?.request.create_user;
            request.user = user;
        }
        let credential = if c.on("registration-token-stdin") { Credential::Stdin } else { Credential::Account };
        submit(c, request, credential, false).await
    })
    .long(
        "Copies target, labels, group, profile, folders, Docker, outbound and service
settings. A user created for SOURCE alone is replaced by a new one for the
clone (--user picks another); a shared user stays shared. The clone gets its
own workspace and its own registration.",
    )
    .text("name", "", "Name of the new runner (required)")
    .required()
    .text("user", "", "Run the clone as this user instead")
    .flag("registration-token-stdin", FROM_STDIN)
    .flag("dry-run", DRY_RUN)
    .yes("Apply without asking")
}

pub fn adopt() -> Cmd {
    cmd("adopt FOLDER", "Take over a runner set up by hand with config.sh", Args::Exactly(1), async |c: &Call| {
        let folder = std::path::absolute(&c.args[0]).map_err(invalid)?;
        let mut request = runners::adopt_request(&folder.to_string_lossy(), vec![]).map_err(invalid)?;
        if !c.text("user").is_empty() {
            (request.user, request.create_user) = (c.text("user"), false);
        }
        (request.profile, request.docker) = (c.text("profile"), c.on("docker"));
        if !c.on("offline") && !c.on("dry-run") {
            let client = c.client(&request.target.host).await;
            let client = client.map_err(|e| anyhow!("{e:#} (or pass --offline to skip the label and busy check)"))?;
            let remote = c.until(find_remote(&client, &request.target, &request.name)).await?;
            if remote.busy && !c.on("force") {
                bail!("{} is running a job; adopt it when it is idle, or pass --force to cancel the job", request.name);
            }
            request.labels.extend(remote.labels.into_iter().filter(|l| l.kind == "custom").map(|l| l.name));
        }
        submit(c, request, Credential::Terminal, false).await
    })
    .long(
        "The runner keeps its GitHub registration, labels, group and history. The
manager installs its own copy for a dedicated restricted user (or --user),
moves the registration files from FOLDER into it, removes the service svc.sh
or config.cmd set up for FOLDER, and deletes the old registration files so
FOLDER cannot run again. Delete FOLDER afterwards. With an account, labels and
the busy state are read from GitHub first (--offline skips this).",
    )
    .text("user", "", "Run it as this existing non-admin user instead of a new dedicated one")
    .text("profile", RESTRICTED, "restricted or standard, as for runner add")
    .flag("docker", "Let jobs use rootless Docker (Linux)")
    .flag("offline", "Do not read labels and busy state from GitHub")
    .flag("force", "Adopt even if GitHub reports a running job; the job is cancelled")
    .flag("dry-run", "Show every change without changing anything")
    .yes("Apply without asking")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::{Buffer, Io};
    use std::sync::Arc;

    #[tokio::test]
    async fn the_work_folder_question() {
        for (input, profile, given, want, asked) in [
            ("1\nghr-r1\n\n\nno\n\n", RESTRICTED, "", "", false),
            ("2\nci\n/srv/ci\n\n\nno\n\n", RESTRICTED, "", "/srv/ci", true),
            ("1\nghr-r1\n/srv/std\n\n\nno\n\n", "standard", "", "/srv/std", true),
            ("1\nghr-r1\n\n\n\nno\n\n", RESTRICTED, "/srv/flag", "/srv/flag", true),
        ] {
            let said = Buffer::default();
            let call = Call::for_test(add(), &[], Arc::new(Io::new(Some(input.into()), std::io::sink(), said.clone())));
            let mut user = UserSettings { create: String::new(), existing: String::new(), workspace: given.into(), folders: vec![], docker: false, outbound: String::new() };
            user.ask(&call, profile, "r1").await.unwrap();
            let said = String::from_utf8(said.take()).unwrap();
            assert_eq!((user.workspace.as_str(), said.contains("Work folder (empty")), (want, asked), "{input:?} {said}");
        }
    }
}
