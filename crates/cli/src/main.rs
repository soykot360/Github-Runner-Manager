//! ghrunner, the command line.
mod accounts;
mod backup;
mod fleet;
mod github;
mod io;
mod manager;
mod operations;
mod runner;
mod shared;
#[cfg(test)]
mod tests;
mod toolchain;
mod tree;

use anyhow::{Error, Result};
use ghrunner_backend::serve_remote;
use ghrunner_core::platform::VERSION;
use ghrunner_core::runners::Incomplete;
use ghrunner_core::{appupdate, runners as core};
use io::Io;
use std::fmt;
use std::process::ExitCode;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tree::{Args, Call, Cmd, cmd, group};

/// A failure with an exit code of its own, documented in docs/usage.md: 2 the
/// request was invalid and nothing changed, 3 it stopped partway and running
/// it again continues. Any other failure is 1.
#[derive(Debug)]
pub struct Coded {
    pub code: u8,
    error: Error,
}

impl fmt::Display for Coded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#}", self.error)
    }
}

impl std::error::Error for Coded {}

pub fn invalid(error: impl Into<Error>) -> Error {
    Coded { code: 2, error: error.into() }.into()
}

/// Says how to go on after a runner operation that stopped partway.
pub fn incomplete(error: Error) -> Error {
    if !error.is::<Incomplete>() {
        return error;
    }
    stopped(error, "Nothing after the failed step ran. Fix the cause and run the same command again to continue, or remove the runner")
}

pub fn stopped(error: Error, advice: &str) -> Error {
    let error = Error::msg(format!("{error:#}\n{advice}"));
    Coded { code: 3, error }.into()
}

pub fn code_of(error: &Error) -> u8 {
    error.downcast_ref::<Coded>().map_or(1, |c| c.code)
}

/// The whole command tree.
pub fn command() -> Cmd {
    let mut root = group(
        "ghrunner",
        "GitHub Actions Runner Manager",
        vec![
            accounts::account(),
            accounts::setup(),
            backup::backup(),
            backup::database(),
            fleet::fleet(),
            github::groups(),
            github::list_all("orgs", "List organizations the account belongs to", async |client| client.organizations().await),
            github::list_all("repos", "List repositories the account can see", async |client| client.repositories().await),
            github::runners(),
            github::workflow(),
            manager::manager(),
            operations::access(),
            operations::audit(),
            operations::doctor(),
            operations::monitor(),
            operations::preflight(),
            operations::update(),
            runner::runner(),
            toolchain::toolchain(),
            cmd("version", "Print the application version", Args::None, async |c: &Call| c.io.print(&format!("{VERSION}\n"))),
            cmd("helper", "", Args::None, async |c: &Call| core::serve(&c.cancel, &c.text("socket")).await).text("socket", "", "").hidden(true),
            cmd("filter", "", Args::None, async |c: &Call| core::filter(&c.cancel).await).hidden(true),
            cmd("maintain", "", Args::None, async |c: &Call| core::maintain(&c.cancel).await).hidden(true),
            cmd("remote", "", Args::None, async |c: &Call| serve_remote(&c.cancel, "cli", tokio::io::stdin(), std::io::stdout()).await).hidden(true),
            shared::completion(),
            Cmd { args: Args::Group, ..cmd("help [command]", "Help about any command", Args::Group, async |_: &Call| Ok(())) }
                .long("Help provides help for any command in the application.\nSimply type ghrunner help [path to command] for full details."),
        ],
    )
    .shared("account", "Look up GitHub resources using the given account profile ID");
    shared::finish(&mut root, "");
    root
}

async fn run(args: &[String], cancel: &CancellationToken) -> Result<()> {
    if let [flag, channel, version, source, digest] = args
        && flag == "--system-update"
    {
        return appupdate::run_system_update(cancel, VERSION, channel, "cli", version, source, digest).await;
    }
    tree::run(&command(), args, &Arc::new(Io::standard()), cancel).await
}

#[tokio::main]
async fn main() -> ExitCode {
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            stop.cancel();
        }
    });
    let args: Vec<_> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let code = match run(&args, &cancel).await {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e:#}");
            code_of(&e)
        }
    };
    // Not a return: a thread may still wait for a line from the terminal.
    std::process::exit(code.into())
}
