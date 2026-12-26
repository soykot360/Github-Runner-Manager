//! ghrunner manager: menus in the terminal. It runs the same commands in this
//! process, so every change takes their own path: validation, the dry-run
//! review, the operating system's authorization and the audit trail. The
//! manager itself never has administrator rights.
mod menus;
#[cfg(test)]
mod tests;

use crate::io::{Buffer, Io};
use crate::tree::{Args, Call, Cmd, Running, cmd, find};
use crate::{code_of, command, invalid, tree};
use anyhow::{Error, Result, anyhow};
use ghrunner_core::runners;
use ghrunner_core::task::Cancelled;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::io::IsTerminal;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// Where the person goes instead of finishing what they are at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Nav {
    Back,
    /// Out of the current task.
    Cancel,
    /// Out of the manager.
    Quit,
    /// Out of a menu whose subject is gone.
    Leave,
}

impl std::fmt::Display for Nav {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Nav {}

fn nav(error: &Error) -> Option<Nav> {
    error.downcast_ref().copied()
}

/// Runs one ghrunner command line and returns what it printed. Without input,
/// it has the terminal and may ask for authorization or a passphrase.
type Execute = Box<dyn Fn(Vec<String>, Option<Vec<u8>>, CancellationToken) -> Pin<Box<dyn Future<Output = Result<Vec<u8>>>>>>;

async fn execute(args: Vec<String>, input: Option<Vec<u8>>, cancel: CancellationToken) -> Result<Vec<u8>> {
    let out = Buffer::default();
    let io = Arc::new(Io::new(input, out.clone(), std::io::stderr()));
    tree::run(&command(), &args, &io, &cancel).await?;
    Ok(out.take())
}

pub struct Manager {
    io: Arc<Io>,
    execute: Execute,
    /// The account commands use, and its login; empty uses none.
    account: RefCell<(String, String)>,
    /// What Ctrl-C stops; None leaves the manager.
    running: Arc<Mutex<Option<CancellationToken>>>,
}

pub fn manager() -> Cmd {
    cmd("manager", "Manage accounts, runners and operations interactively in this terminal", Args::None, run).long(
        "A menu-driven terminal interface for everyday work: accounts, adding runners,
runners on this computer and on GitHub, and operations. Type a number to choose,
/TEXT to search, b to go back and q to quit. In a question, Enter keeps the
default, :b goes back a step and :c cancels the task. Every change shows its
review first and runs the same command as the CLI; administrator approval is
asked for each change, never for the manager itself.",
    )
}

async fn run(c: &Call) -> Result<()> {
    if !c.io.terminal() || !std::io::stdout().is_terminal() {
        return Err(invalid(anyhow!("ghrunner manager needs an interactive terminal; scripts use the other ghrunner commands")));
    }
    if runners::privileged() {
        return Err(invalid(anyhow!("run ghrunner manager as your regular user: each change asks for administrator approval on its own")));
    }
    let m = Manager::new(c.io.clone(), Box::new(|args, input, cancel| Box::pin(execute(args, input, cancel))));
    let running = m.running.clone();
    let interrupts = tokio::spawn(async move {
        while tokio::signal::ctrl_c().await.is_ok() {
            match &*running.lock().unwrap() {
                Some(work) => work.cancel(),
                None => {
                    println!("\nBye.");
                    std::process::exit(130);
                }
            }
        }
    });
    let left = m.home().await;
    interrupts.abort();
    match left {
        Err(e) if nav(&e) != Some(Nav::Quit) => Err(e),
        _ => c.io.print("Bye.\n"),
    }
}

/// What a menu entry does.
trait Act {
    fn start(&self) -> Running<'_>;
}

impl<F: AsyncFn() -> Result<()>> Act for F {
    fn start(&self) -> Running<'_> {
        Box::pin(self())
    }
}

struct Item<'a> {
    label: String,
    detail: String,
    /// Why it is not available here; empty when it is.
    why: String,
    act: Box<dyn Act + 'a>,
}

fn item<'a>(label: impl Into<String>, act: impl AsyncFn() -> Result<()> + 'a) -> Item<'a> {
    Item { label: label.into(), detail: String::new(), why: String::new(), act: Box::new(act) }
}

impl Item<'_> {
    fn detail(self, detail: impl Into<String>) -> Self {
        Item { detail: detail.into(), ..self }
    }

    fn why(self, why: impl Into<String>) -> Self {
        Item { why: why.into(), ..self }
    }
}

/// How many entries a menu shows at once.
const SHOWN: usize = 40;

/// How a change is asked for and run.
#[derive(Default)]
struct Change {
    /// Shown after the review.
    note: String,
    /// The question; empty asks "Apply this change?".
    ask: String,
    /// Asked for without echo once the person agrees, and passed on standard
    /// input, one per line.
    secrets: Vec<&'static str>,
    /// A running job can be cancelled with --force.
    can_skip: bool,
    /// Added for the run itself, after the review.
    flags: Vec<&'static str>,
    /// Asked after a failure: what --force goes on without.
    anyway: String,
}

const NONE: [&str; 0] = [];

impl Manager {
    fn new(io: Arc<Io>, execute: Execute) -> Manager {
        Manager { io, execute, account: RefCell::default(), running: Arc::default() }
    }

    fn say(&self, line: &str) {
        let _ = self.io.print(&format!("{line}\n"));
    }

    fn has_account(&self) -> bool {
        !self.account.borrow().0.is_empty()
    }

    // ---- questions

    async fn line(&self) -> Result<String> {
        let line = self.io.line(&CancellationToken::new()).await?;
        if line.is_empty() {
            return Err(Nav::Quit.into()); // Ctrl-D
        }
        Ok(line.trim().to_owned())
    }

    /// The answer, or default for an empty line.
    async fn ask(&self, question: &str, default: &str) -> Result<String> {
        self.io.print(&if default.is_empty() { format!("{question}: ") } else { format!("{question} [{default}]: ") })?;
        match self.line().await?.as_str() {
            ":b" => Err(Nav::Back.into()),
            ":c" => Err(Nav::Cancel.into()),
            "" => Ok(default.into()),
            answer => Ok(answer.into()),
        }
    }

    async fn required(&self, question: &str, default: &str) -> Result<String> {
        loop {
            let answer = self.ask(question, default).await?;
            if !answer.is_empty() {
                return Ok(answer);
            }
            self.say("  An answer is needed (:b back, :c cancel).");
        }
    }

    async fn yes(&self, question: &str, default: bool) -> Result<bool> {
        loop {
            match self.ask(&format!("{question} ({})", if default { "Y/n" } else { "y/N" }), "").await?.to_lowercase().as_str() {
                "" => return Ok(default),
                "y" | "yes" => return Ok(true),
                "n" | "no" => return Ok(false),
                _ => self.say("  Answer y or n."),
            }
        }
    }

    /// Reads without echo; an empty answer or Ctrl-C cancels the task.
    async fn secret(&self, prompt: &str) -> Result<Zeroizing<String>> {
        let prompt = format!("{prompt} (hidden; empty cancels): ");
        let value = if self.io.terminal() {
            self.interruptible(async |cancel| self.io.hidden(&cancel, &prompt).await).await.unwrap_or_default()
        } else {
            self.io.print(&prompt)?;
            self.io.line(&CancellationToken::new()).await?
        };
        let value = Zeroizing::new(value.trim().to_owned());
        if value.is_empty() { Err(Nav::Cancel.into()) } else { Ok(value) }
    }

    /// Lets Ctrl-C stop work instead of the manager.
    async fn interruptible<T>(&self, work: impl AsyncFnOnce(CancellationToken) -> T) -> T {
        let cancel = CancellationToken::new();
        *self.running.lock().unwrap() = Some(cancel.clone());
        let done = work(cancel).await;
        *self.running.lock().unwrap() = None;
        done
    }

    // ---- menus

    /// Shows items until one is picked, and returns its place.
    async fn choose(&self, title: &str, items: &[Item<'_>], filter: &mut String) -> Result<usize> {
        loop {
            let login = self.account.borrow().1.clone();
            self.say(&format!("\n== {title} · {} ==", if login.is_empty() { "no account".into() } else { format!("account {login}") }));
            let needle = filter.to_lowercase();
            let visible: Vec<_> = (0..items.len()).filter(|i| format!("{} {}", items[*i].label, items[*i].detail).to_lowercase().contains(&needle)).collect();
            if !filter.is_empty() {
                self.say(&format!("  search: {filter:?} (/ clears)"));
            }
            if visible.is_empty() {
                self.say("  Nothing to show.");
            }
            for (n, i) in visible.iter().take(SHOWN).enumerate() {
                let Item { label, detail, why, .. } = &items[*i];
                let detail = if detail.is_empty() { String::new() } else { format!(" — {detail}") };
                self.say(&format!("{:>3}  {label}{detail}{}", n + 1, if why.is_empty() { "" } else { " (unavailable)" }));
            }
            if visible.len() > SHOWN {
                self.say(&format!("   … {} more: type part of a name to narrow the list", visible.len() - SHOWN));
            }
            self.io.print("Number, /search, b back, q quit: ")?;
            match self.line().await?.as_str() {
                "" => {}
                "b" | ":b" => return Err(Nav::Back.into()),
                "q" | ":q" => return Err(Nav::Quit.into()),
                answer => match (answer.strip_prefix('/'), answer.parse::<usize>()) {
                    (Some(text), _) => *filter = text.trim().into(),
                    (None, Err(_)) => *filter = answer.into(),
                    (None, Ok(n)) => match visible.iter().take(SHOWN).nth(n.wrapping_sub(1)) {
                        None => self.say("  No such number."),
                        Some(i) if items[*i].why.is_empty() => return Ok(*i),
                        Some(i) => self.say(&format!("  Unavailable: {}", items[*i].why)),
                    },
                },
            }
        }
    }

    /// Shows what load returns, does what is picked and shows the menu again,
    /// loaded again, until the person goes back.
    async fn menu<'a>(&self, title: &str, load: impl AsyncFn() -> Result<Vec<Item<'a>>>) -> Result<()> {
        let mut filter = String::new();
        loop {
            let items = load().await.unwrap_or_else(|e| {
                self.problem(&e);
                vec![]
            });
            let picked = match self.choose(title, &items, &mut filter).await {
                Ok(picked) => picked,
                Err(e) if nav(&e) == Some(Nav::Back) => return Ok(()),
                Err(e) => return Err(e),
            };
            if let Err(e) = items[picked].act.start().await {
                match nav(&e) {
                    Some(Nav::Leave) => return Ok(()),
                    Some(Nav::Quit) => return Err(e),
                    Some(Nav::Back | Nav::Cancel) => {}
                    None => self.problem(&e),
                }
            }
        }
    }

    /// Chooses one of options by number or search.
    async fn pick(&self, title: &str, options: &[impl AsRef<str>]) -> Result<usize> {
        let items: Vec<_> = options.iter().map(|o| item(o.as_ref(), async || Ok(()))).collect();
        self.choose(title, &items, &mut String::new()).await.map_err(|e| match nav(&e) {
            Some(Nav::Quit) => Nav::Cancel.into(), // leaves the task, not the manager
            _ => e,
        })
    }

    // ---- commands

    fn args(&self, path: &str, rest: &[impl AsRef<str>]) -> Vec<String> {
        let account = &self.account.borrow().0;
        let account = if account.is_empty() { vec![] } else { vec!["--account", account] };
        path.split(' ').chain(account).chain(rest.iter().map(AsRef::as_ref)).map(str::to_owned).collect()
    }

    /// What a command that changes nothing reports.
    async fn read<T: DeserializeOwned>(&self, path: &str, rest: &[impl AsRef<str>]) -> Result<T> {
        let out = (self.execute)(self.args(path, rest), Some(vec![]), CancellationToken::new()).await?;
        Ok(serde_json::from_slice(&out)?)
    }

    /// Runs a command that may ask for authorization or a passphrase.
    async fn act(&self, args: Vec<String>, input: Option<Vec<u8>>) -> Result<Vec<u8>> {
        let input = if self.io.terminal() { input } else { Some(input.unwrap_or_default()) };
        self.interruptible(async |cancel| (self.execute)(args, input, cancel).await).await
    }

    /// Runs a command that only reports, and shows what it says.
    async fn show(&self, path: &str, rest: &[impl AsRef<str>]) -> Result<()> {
        let out = self.act(self.args(path, rest), None).await?;
        self.render(&out);
        Ok(())
    }

    /// Reviews a change, asks, and then makes it.
    async fn apply(&self, path: &str, rest: &[impl AsRef<str>], change: Change) -> Result<()> {
        self.confirmed(path, rest, change).await.map(drop)
    }

    /// As apply; whether the change was made.
    async fn confirmed(&self, path: &str, rest: &[impl AsRef<str>], change: Change) -> Result<bool> {
        let result = self.review_and_apply(path, rest, change).await;
        if result.as_ref().map_or_else(|e| nav(e).is_some(), |applied| !applied) {
            self.say("Nothing was changed.");
        }
        result
    }

    /// Whether the change was made; false when the person said no.
    async fn review_and_apply(&self, path: &str, rest: &[impl AsRef<str>], change: Change) -> Result<bool> {
        let root = command();
        let (place, _) = find(&root, &path.split(' ').map(str::to_owned).collect::<Vec<_>>())?;
        let has = |flag| place.cmd().has_flag(flag);
        let mut args = self.args(path, rest);
        let mut forced = false;
        if has("dry-run") {
            let review = [&args[..], &["--dry-run".into()]].concat();
            let out = (self.execute)(review, Some(vec![]), CancellationToken::new()).await?;
            self.say("Review:");
            forced = self.render(&out) && change.can_skip;
        } else {
            self.say(&format!("This runs: ghrunner {}", redacted(&args)));
        }
        if !change.note.is_empty() {
            self.say(&change.note);
        }
        if forced {
            match self.about_job("A job is running, or may be.", has("wait")).await? {
                Some(flag) => args.push(flag),
                None => return Ok(false),
            }
        }
        if !self.yes(if change.ask.is_empty() { "Apply this change?" } else { &change.ask }, false).await? {
            return Ok(false);
        }
        if has("yes") {
            args.push("--yes".into());
        }
        args.extend(change.flags.iter().map(|f| (*f).to_owned()));
        loop {
            let mut input = Zeroizing::new(String::new());
            for prompt in &change.secrets {
                input.push_str(&self.secret(prompt).await?);
                input.push('\n');
            }
            let input = (!change.secrets.is_empty()).then(|| input.as_bytes().to_vec());
            self.say("Working… (Ctrl-C stops after the current step)");
            let error = match self.act(args.clone(), input).await {
                Ok(out) => {
                    self.render(&out);
                    self.say("Done.");
                    return Ok(true);
                }
                Err(e) if forced || !change.can_skip => return Err(e),
                Err(e) => e,
            };
            // Some reviews cannot see a running job; then the command refuses.
            let flag = if format!("{error:#}").contains("force") {
                self.say(&format!("Refused: {error:#}"));
                match self.about_job("A job is in the way.", has("wait")).await? {
                    Some(flag) => flag,
                    None => return Ok(false),
                }
            } else if change.anyway.is_empty() {
                return Err(error);
            } else {
                self.problem(&error);
                match self.yes(&change.anyway, false).await {
                    Ok(true) => "--force".into(),
                    Ok(false) => return Ok(true), // the failure was shown, and what it did stays
                    Err(e) if nav(&e) == Some(Nav::Quit) => return Err(e),
                    Err(_) => return Ok(true),
                }
            };
            args.push(flag);
            forced = true;
        }
    }

    /// What to do about a running job: a flag, or None to leave all as it is.
    async fn about_job(&self, what: &str, wait: bool) -> Result<Option<String>> {
        if wait && self.yes(&format!("{what} Wait until it finishes, then go ahead?"), true).await? {
            return Ok(Some("--wait".into()));
        }
        Ok(self.yes(&format!("{what} Cancel the job and go ahead?"), false).await?.then(|| "--force".into()))
    }

    fn problem(&self, error: &Error) {
        let text = if code_of(error) == 3 {
            format!("Stopped partway: {error:#}\n  Steps already done are kept. Choose the same action again to continue, or remove the runner to undo them.")
        } else if code_of(error) == 2 {
            format!("Nothing was changed: {error:#}")
        } else if error.is::<Cancelled>() {
            "Stopped. Steps already done are kept; choose the same action again to continue.".into()
        } else {
            format!("Failed: {error:#}")
        };
        self.say(&text);
    }

    // ---- results

    /// Shows a command's JSON for people. Returns whether a review says a job
    /// is running, or may be.
    fn render(&self, data: &[u8]) -> bool {
        let text = String::from_utf8_lossy(data);
        if text.trim().is_empty() {
            return false;
        }
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            self.say(text.trim()); // logs and other text
            return false;
        };
        if let Some(review) = value["review"].as_array() {
            let mut busy = false;
            for entry in review {
                let (title, risk) = (plain(&entry["title"]), entry["risk"].as_str().unwrap_or_default());
                self.say(&format!("  {title}: {}", plain(&entry["detail"])));
                if !risk.is_empty() {
                    self.say(&format!("    ! {risk}"));
                }
                busy |= title == "Running job" && risk.contains("--force");
            }
            if value["supported"] == false {
                self.say(&format!("  Not supported here: {}", plain(&value["reason"])));
            }
            return busy;
        }
        if let (Some(current), Some(new)) = (value["current"].as_object(), value["new"].as_object()) {
            let empty = Value::Null;
            let mut names: Vec<_> = current.keys().chain(new.keys()).collect();
            names.sort();
            names.dedup();
            let changed = names.into_iter().map(|n| (n, current.get(n).unwrap_or(&empty), new.get(n).unwrap_or(&empty))).filter(|(_, a, b)| a != b);
            let lines: Vec<_> = changed.map(|(name, a, b)| format!("  {name}: {a} → {b}")).collect();
            self.say(&if lines.is_empty() { "  No change.".into() } else { lines.join("\n") });
        } else if value["command"].is_string() && !value["result"].is_null() {
            self.say(&format!("  Sends {} {} {}", plain(&value["command"]), value["arguments"], value["options"]));
        } else {
            self.print(&value);
        }
        false
    }

    fn print(&self, value: &Value) {
        match value {
            Value::Object(fields) => {
                for (name, value) in sorted(fields) {
                    self.say(&format!("{name}: {}", clip(&plain(value))));
                }
            }
            Value::Array(rows) => {
                if rows.is_empty() {
                    self.say("(none)");
                }
                for row in rows {
                    let text = row.as_object().map(|fields| {
                        let simple = sorted(fields).into_iter().filter(|(_, v)| !(v.is_null() || v.is_object() || v.is_array()));
                        simple.map(|(name, value)| format!("{name}={}", plain(value))).collect::<Vec<_>>().join(", ")
                    });
                    self.say(&format!("- {}", text.unwrap_or_else(|| plain(row))));
                }
            }
            other => self.say(&plain(other)),
        }
    }
}

fn sorted(fields: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let mut fields: Vec<_> = fields.iter().collect();
    fields.sort_by_key(|(name, _)| *name);
    fields
}

/// A value as text, without the quotes JSON puts around it.
fn plain(value: &Value) -> String {
    match value {
        Value::Null => "none".into(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn clip(text: &str) -> String {
    match text.char_indices().nth(300) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.into(),
    }
}

fn redacted(args: &[String]) -> String {
    let secret = |arg: &str| ["token=", "passphrase="].iter().any(|s| arg.to_lowercase().contains(s));
    args.iter().map(|a| if secret(a) { "…" } else { a }).collect::<Vec<_>>().join(" ")
}
