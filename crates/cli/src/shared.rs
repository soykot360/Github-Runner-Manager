//! What many commands do the same way.
use crate::tree::{Action, Args, Call, Cmd, Directive, Kind, Running, cmd, group, no_files};
use crate::{invalid, tree};
use anyhow::{Context, Result, anyhow, bail};
use ghrunner_core::accounts::Profiles;
use ghrunner_core::githubapi::{Client, removed_host};
use ghrunner_core::runners::{self, FolderGrant, READ_ONLY, READ_WRITE, ReviewItem, Step, when_idle};
use ghrunner_core::{task, toolchain::Tool};
use serde_json::json;
use std::time::Duration;
use zeroize::Zeroizing;

impl Call {
    /// Finishes work, or stops waiting for it when the person cancels.
    pub async fn until<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        task::until(&self.cancel, work).await
    }

    pub async fn within<T>(&self, seconds: u64, work: impl Future<Output = Result<T>>) -> Result<T> {
        let limited = tokio::time::timeout(Duration::from_secs(seconds), self.until(work)).await;
        limited.unwrap_or_else(|_| Err(anyhow!("no answer within {seconds} seconds")))
    }

    /// Prints the steps of a change as they finish.
    pub fn steps(&self) -> impl Fn(Step) + Send + Sync + use<> {
        let io = self.io.clone();
        move |step| {
            if step.status != runners::RUNNING {
                io.say(&format!("[{}] {} {}", step.status, step.name, step.detail));
            }
        }
    }

    /// Prints a dry run's plan.
    pub fn review(&self, plan: Result<Vec<ReviewItem>>) -> Result<()> {
        self.io.output(&json!({"dry_run": true, "review": plan.map_err(invalid)?}))
    }

    pub async fn agreed(&self, question: &str) -> Result<()> {
        if self.on("yes") || self.io.terminal() && self.io.confirm(&self.cancel, question).await {
            return Ok(());
        }
        Err(invalid(anyhow!("pass --yes to apply without a terminal; nothing was changed")))
    }

    /// Reads one GitHub token without showing it.
    pub async fn secret(&self, prompt: &str, from_stdin: bool) -> Result<Zeroizing<String>> {
        if from_stdin {
            return read_token(&self.io.everything(MAX_TOKEN + 2).map_err(|_| anyhow!(ONE_TOKEN))?);
        }
        if !self.io.terminal() {
            return Err(invalid(anyhow!("pipe the token with the matching --…-token-stdin flag or use a terminal")));
        }
        read_token(self.io.hidden(&self.cancel, &format!("{prompt} (hidden): ")).await?.as_bytes())
    }

    /// The folders that --read and --write name.
    pub fn folders(&self) -> Vec<FolderGrant> {
        let grants = |flag, access: &str| self.list(flag).into_iter().map(|path| FolderGrant { path, access: access.into() }).collect::<Vec<_>>();
        [grants("read", READ_ONLY), grants("write", READ_WRITE)].concat()
    }

    /// A client for the chosen account, the default one, or GHRUNNER_TOKEN.
    /// host comes from a runner's record; an Enterprise host saved by an older
    /// version is refused, never contacted.
    pub async fn client(&self, host: &str) -> Result<Client> {
        if host != "github.com" {
            return Err(removed_host(host));
        }
        let account = self.text("account");
        if let Some(token) = environment_token().filter(|_| account.is_empty()) {
            return Client::new(&token);
        }
        let profiles = Profiles::open().await?;
        let id = if account.is_empty() { profiles.default_id()? } else { account };
        if id.is_empty() {
            bail!("select an account with --account ID, set a default with ghrunner account default ID, or use a registration token");
        }
        self.until(profiles.client(&id)).await
    }

    /// Whether a change can use an account without asking for tokens.
    pub async fn has_account(&self) -> bool {
        let default = async || Profiles::open().await.ok()?.default_id().ok().filter(|id| !id.is_empty());
        environment_token().is_some() || self.given("account") || default().await.is_some()
    }
}

fn environment_token() -> Option<Zeroizing<String>> {
    std::env::var("GHRUNNER_TOKEN").ok().filter(|t| !t.is_empty()).map(Zeroizing::new)
}

const MAX_TOKEN: u64 = 2560;
const ONE_TOKEN: &str = "expected one nonempty GitHub token";

/// One token, with or without the end of its line.
pub fn read_token(data: &[u8]) -> Result<Zeroizing<String>> {
    let token = data.strip_suffix(b"\n").unwrap_or(data);
    let token = token.strip_suffix(b"\r").unwrap_or(token);
    if token.is_empty() || token.len() as u64 > MAX_TOKEN || !token.iter().all(u8::is_ascii_graphic) {
        bail!(ONE_TOKEN);
    }
    Ok(Zeroizing::new(String::from_utf8(token.to_vec())?))
}

/// Text separated by commas.
pub fn split_list(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned).collect()
}

/// Work that may take long and must not hold up the rest.
pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    task::blocking(move |_| work()).await
}

/// A number argument, or an error that says what is one.
pub fn number(text: &str, what: &'static str) -> Result<i64> {
    text.parse().map_err(|_| invalid(anyhow!(what)))
}

/// Reads a file that must not be larger than limit.
pub fn read_limited(path: &str, limit: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut data = vec![];
    let file = std::fs::File::open(path).with_context(|| format!("open {path}"))?;
    file.take(limit as u64 + 1).read_to_end(&mut data).with_context(|| format!("read {path}"))?;
    if data.len() > limit {
        bail!("file is too large");
    }
    Ok(data)
}

/// Creates a file only the person can read, never replacing one.
pub fn write_new(path: &str, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).with_context(|| format!("create {path}"))?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    drop(file);
    written.with_context(|| format!("write {path}")).inspect_err(|_| drop(std::fs::remove_file(path)))
}

/// Adds --wait to a command that would otherwise refuse, or cancel, a running
/// job.
pub fn can_wait(command: Cmd) -> Cmd {
    struct Waits(Option<Box<dyn Action>>);
    impl Action for Waits {
        fn start<'a>(&'a self, call: &'a Call) -> Running<'a> {
            let work = self.0.as_ref().expect("the command does something").start(call);
            if call.on("wait") { Box::pin(when_idle(|_| {}, work)) } else { work }
        }
    }
    let mut command = command.flag("wait", "If a job is running, wait until it finishes and then go ahead; Ctrl-C stops waiting").exclusive("wait", "force");
    command.action = Some(Box::new(Waits(command.action.take())));
    command
}

/// Commands that carry out exactly the request they are given. Their dry run
/// shows that request and sends nothing; commands that work out a plan
/// (runner add, remove, update, toolchain, fleet plan) have their own.
const PLAIN_DRY_RUN: [&str; 13] = [
    "access grant",
    "access revoke",
    "backup restore-runners",
    "backup rotate-key",
    "groups add-runner",
    "groups allow-repo",
    "groups deny-repo",
    "groups remove-runner",
    "runner delete-remote",
    "runner labels",
    "workflow cancel",
    "workflow dispatch",
    "workflow rerun",
];

struct DryRun(Box<dyn Action>);

impl Action for DryRun {
    fn start<'a>(&'a self, call: &'a Call) -> Running<'a> {
        if !call.on("dry-run") {
            return self.0.start(call);
        }
        let hidden = |name: &str| name == "dry-run" || name.contains("token") || name.contains("passphrase");
        let options: serde_json::Map<_, _> = call.all_given().filter(|(name, _)| !hidden(name)).map(|(name, value)| (name.clone(), value.to_string().into())).collect();
        let request = json!({"arguments": call.args, "command": call.path, "options": options, "result": "dry run: nothing was changed or sent"});
        Box::pin(async move { call.io.output(&request) })
    }
}

/// Adds the shared dry run and the completion of arguments to every command.
pub fn finish(command: &mut Cmd, path: &str) {
    for sub in &mut command.commands {
        let path = format!("{path} {}", sub.name()).trim_start().to_owned();
        if PLAIN_DRY_RUN.contains(&path.as_str())
            && let Some(action) = sub.action.take()
        {
            sub.flags.push(tree::Flag::new("dry-run", Kind::Bool, "", "Show the change this would make, without making or sending it"));
            sub.action = Some(Box::new(DryRun(action)));
        }
        match sub.usage.split(' ').nth(1) {
            Some("NAME" | "SOURCE") if path.starts_with("runner ") => sub.complete = Some(runner_names),
            Some("TOOL") => sub.complete = Some(tools),
            _ => {}
        }
        finish(sub, &path);
    }
}

fn runner_names(typed: &[String]) -> (Vec<String>, Directive) {
    if !typed.is_empty() {
        return no_files(typed);
    }
    (runners::list().into_iter().map(|r| r.request.name).collect(), Directive::NoFiles)
}

fn tools(typed: &[String]) -> (Vec<String>, Directive) {
    let tools = Tool::ALL.iter().filter(|_| typed.is_empty());
    (tools.map(|t| t.name().to_owned()).collect(), Directive::NoFiles)
}

/// Scripts that make a shell ask this program for suggestions.
pub fn completion() -> Cmd {
    let shell = |name: &str, script: &'static str, long: &str| {
        let print = async move |c: &Call| c.io.print(&if c.on("no-descriptions") { script.replacen("__complete ", "__completeNoDesc ", 1) } else { script.to_owned() });
        let command = cmd(name, &format!("Generate the autocompletion script for {name}"), Args::None, print);
        Cmd { complete: Some(no_files), bare: name == "bash", ..command.long(long).flag("no-descriptions", "disable completion descriptions") }
    };
    let shells = vec![
        shell(
            "bash",
            include_str!("completion/bash"),
            "Generate the autocompletion script for the bash shell.

This script depends on the 'bash-completion' package.
If it is not installed already, you can install it via your OS's package manager.

To load completions in your current shell session:

\tsource <(ghrunner completion bash)

To load completions for every new session, execute once:

#### Linux:

\tghrunner completion bash > /etc/bash_completion.d/ghrunner

#### macOS:

\tghrunner completion bash > $(brew --prefix)/etc/bash_completion.d/ghrunner

You will need to start a new shell for this setup to take effect.
",
        ),
        shell(
            "zsh",
            include_str!("completion/zsh"),
            "Generate the autocompletion script for the zsh shell.

If shell completion is not already enabled in your environment you will need
to enable it.  You can execute the following once:

\techo \"autoload -U compinit; compinit\" >> ~/.zshrc

To load completions in your current shell session:

\tsource <(ghrunner completion zsh)

To load completions for every new session, execute once:

#### Linux:

\tghrunner completion zsh > \"${fpath[1]}/_ghrunner\"

#### macOS:

\tghrunner completion zsh > $(brew --prefix)/share/zsh/site-functions/_ghrunner

You will need to start a new shell for this setup to take effect.
",
        ),
        shell(
            "fish",
            include_str!("completion/fish"),
            "Generate the autocompletion script for the fish shell.

To load completions in your current shell session:

\tghrunner completion fish | source

To load completions for every new session, execute once:

\tghrunner completion fish > ~/.config/fish/completions/ghrunner.fish

You will need to start a new shell for this setup to take effect.
",
        ),
        shell(
            "powershell",
            include_str!("completion/powershell"),
            "Generate the autocompletion script for powershell.

To load completions in your current shell session:

\tghrunner completion powershell | Out-String | Invoke-Expression

To load completions for every new session, add the output of the above command
to your powershell profile.
",
        ),
    ];
    let long = "Generate the autocompletion script for ghrunner for the specified shell.\nSee each sub-command's help for details on how to use the generated script.\n";
    Cmd { args: Args::None, complete: Some(no_files), ..group("completion", "Generate the autocompletion script for the specified shell", shells).long(long) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_one_line_of_visible_characters() {
        for (input, token) in [("ghp_example\r\n", "ghp_example"), ("ghp_example", "ghp_example"), ("\n", ""), ("ghp_example\nmore", ""), ("ghp_example secret", ""), (&"a".repeat(2561), "")] {
            assert_eq!(read_token(input.as_bytes()).map(|t| t.to_string()).unwrap_or_default(), token, "{input:?}");
        }
    }
}
