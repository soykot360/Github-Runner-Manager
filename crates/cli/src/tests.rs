//! What holds for the whole command tree.
use crate::io::{Buffer, Io};
use crate::tree::{self, Cmd, Place, flag_lines};
use crate::{code_of, command};
use anyhow::Result;
use ghrunner_core::runners::base;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Runs a command line with input; returns what it printed and told.
pub async fn run(line: &str, input: &str) -> (Result<()>, String, String) {
    let (out, err) = (Buffer::default(), Buffer::default());
    let io = Arc::new(Io::new(Some(input.into()), out.clone(), err.clone()));
    let args: Vec<_> = line.split(' ').map(str::to_owned).collect();
    let result = tree::run(&command(), &args, &io, &CancellationToken::new()).await;
    let text = |b: Buffer| String::from_utf8(b.take()).unwrap();
    (result, text(out), text(err))
}

#[tokio::test]
async fn a_dry_run_sends_nothing_and_shows_the_request() {
    let (result, out, _) = run("workflow dispatch acme/app build.yml --input target=prod --dry-run", "").await;
    result.unwrap();
    assert!(out.contains("nothing was changed or sent") && out.contains("target=prod"), "{out}");
}

#[tokio::test]
async fn exit_codes() {
    for (line, code) in [("runner add --nope", 2), ("runner add --memory x", 2), ("nope", 1), ("runner remove", 1), ("runner clone r1", 1), ("runner stop r1 --wait --force", 1), ("runner bulk start", 2)] {
        assert_eq!(code_of(&run(line, "").await.0.unwrap_err()), code, "{line}");
    }
    let (result, out, _) = run("runner", "").await;
    assert!(result.is_ok() && out.contains("Available Commands:"));
}

/// It has no GitHub address to ask, which is no Enterprise host either.
#[tokio::test]
async fn a_damaged_record_keeps_its_own_message() {
    let io = Io::new(Some(Vec::new()), Buffer::default(), Buffer::default());
    let call = tree::Call::for_test(command(), &[], Arc::new(io));
    let mut found = [ghrunner_core::runners::Status { problem: "it can't be read".into(), ..Default::default() }];
    crate::runner::with_github(&call, &mut found, 1).await;
    assert_eq!(found[0].problem, "it can't be read");
}

const HEADER: &str = "# CLI reference

<!-- Generated from the command tree by the test in crates/cli/src/tests.rs.
     Do not edit by hand: change the command, then run
     UPDATE_CLI_REFERENCE=1 cargo test -p ghrunner reference -->

Every `ghrunner` command with its arguments, flags and examples, exactly as
`ghrunner COMMAND --help` prints them. For step-by-step tasks, start with the
[user guide](README.md).

- Every command accepts `--account ID` to choose the saved account it uses on
  GitHub; without it the default account is used (`ghrunner account list`
  shows the IDs).
- Results are JSON on standard output. Errors go to standard error. Exit codes:
  0 done, 1 failed, 2 refused before anything changed, 3 stopped partway (run
  the same command again to continue).
- Flags that end in `-stdin` read a secret (token or passphrase) from a pipe;
  never put secrets on the command line.
- `/opt/github-runner-manager` is the runner data folder on Linux and macOS; on
  Windows it is `C:\\ProgramData\\github-runner-manager`.
- SCOPE is `repo` (TARGET `OWNER/REPO`) or `org` (TARGET `ORGANIZATION`).

";

fn describe<'t>(place: &Place<'t>, index: &mut String, body: &mut String) {
    for cmd in place.cmd().commands.iter().filter(|c| !c.hidden && c.name() != "help") {
        let place = Place([&place.0[..], &[cmd]].concat());
        let (path, depth) = (place.path(), place.0.len() - 2);
        assert!(!cmd.short.is_empty(), "{path} says nothing about itself");
        *index += &format!("{}- [`{path}`](#{}): {}\n", "  ".repeat(depth), path.replace(' ', "-"), cmd.short);
        *body += &format!("## {path}\n\n{}\n\n", cmd.short);
        if !cmd.long.is_empty() && cmd.long.trim() != cmd.short {
            *body += &format!("```text\n{}\n```\n\n", cmd.long.trim());
        }
        let flags = place.local(false);
        if cmd.action.is_some() {
            let usage = place.usage_line();
            *body += &format!("```text\n{}\n```\n\n", if flags.is_empty() { usage.trim_end_matches(" [flags]") } else { &usage });
        }
        if !cmd.example.is_empty() {
            *body += &format!("Examples:\n\n```sh\n{}\n```\n\n", cmd.example.trim());
        }
        if !flags.is_empty() {
            *body += &format!("Flags:\n\n```text\n{}\n```\n\n", flag_lines(&flags));
        }
        describe(&place, index, body);
    }
}

/// Keeps docs/guide/cli-reference.md equal to the command tree.
#[test]
fn reference() {
    let root: Cmd = command();
    let (mut index, mut body) = (String::new(), String::new());
    describe(&Place(vec![&root]), &mut index, &mut body);
    // Only Windows keeps runner data elsewhere.
    let now = HEADER.to_owned() + &format!("{index}\n{}\n", body.trim_end()).replace(&base(), "/opt/github-runner-manager");
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/guide/cli-reference.md");
    if std::env::var_os("UPDATE_CLI_REFERENCE").is_some() {
        return std::fs::write(path, now).unwrap();
    }
    let page = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let differs = page.lines().zip(now.lines()).enumerate().find(|(_, (page, now))| page != now);
    assert!(page == now, "docs/guide/cli-reference.md is out of date, first at {differs:?}: run UPDATE_CLI_REFERENCE=1 cargo test -p ghrunner reference");
}
