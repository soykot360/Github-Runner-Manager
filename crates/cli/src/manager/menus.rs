//! What the manager's menus offer.
use super::{Change, Item, Manager, NONE, Nav, item, nav};
use crate::runner::{default_name, default_workspace};
use crate::shared::split_list;
use ghrunner_core::files::write_new;
use anyhow::{Context, Result, anyhow, bail};
use ghrunner_core::githubapi::{self, RunnerGroup};
use ghrunner_core::runners::{self, MAX_JOBS, OUTBOUND_SITES, OUTBOUND_WEB, READ_WRITE, RESTRICTED, Request, STANDARD, Status, Target, parse_target};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use std::rc::Rc;

/// An entry's action, with its own copies of the named values.
macro_rules! act {
    ([$($copy:ident),*] $do:expr) => {{
        $(let $copy = $copy.clone();)*
        async move || $do
    }};
}

const PROFILES: [&str; 2] = ["Restricted: no login, SSH or sudo, sandboxed service (recommended)", "Standard: none of these limits"];
const NEEDS_ACCOUNT_FOR_JIT: &str = "a just-in-time runner registers through an account: choose one under Accounts";

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Saved {
    id: String,
    login: String,
    display_name: String,
    method: String,
    #[serde(rename = "default")]
    standard: bool,
}

impl Saved {
    fn name(&self) -> String {
        if self.display_name.is_empty() { self.login.clone() } else { format!("{} ({})", self.display_name, self.login) }
    }
}

/// Text if the condition holds, else nothing.
fn when(condition: bool, text: &str) -> &str {
    if condition { text } else { "" }
}

fn or<'t>(text: &'t str, default: &'t str) -> &'t str {
    if text.is_empty() { default } else { text }
}

/// Only old records name another host; this version does not contact it.
fn legacy(target: &Target) -> bool {
    !["", "github.com"].contains(&target.host.as_str())
}

fn describe(s: &Status) -> String {
    let (r, target) = (&s.record, &s.record.request.target);
    let mut state = vec![format!("{} {}", target.scope, target.name).trim().to_owned()];
    if !r.request.user.is_empty() {
        state.push(format!("as {}", r.request.user));
    }
    state.push(if !r.installed { "setup unfinished" } else if s.service.running { "running" } else { "stopped" }.into());
    state.push(if s.service.start_at_boot { "starts at boot" } else { "not at boot" }.into());
    if let Some(github) = &s.github {
        state.push(format!("GitHub {}{}", github.status, when(github.busy, ", busy")));
    }
    if !s.problem.is_empty() {
        state.push(format!("! {}", s.problem));
    }
    state.retain(|part| !part.is_empty());
    state.join(" · ")
}

/// A percentage of a processor as a number of processors.
fn cpus(percent: i64) -> String {
    (percent as f64 / 100.0).to_string()
}

fn variables(r: &Request) -> Vec<String> {
    r.env.iter().map(|(name, value)| format!("{name}={value}")).collect()
}

/// The settings of a runner to add.
#[derive(Default)]
struct New {
    request: Request,
    url: String,
    /// Registers with a token the person pastes.
    token: bool,
}

impl New {
    fn flags(&self) -> Vec<String> {
        let r = &self.request;
        let labels = r.labels.join(",");
        let user = if r.create_user { "--create-user" } else { "--existing-user" };
        let mut flags = vec![];
        let texts = [
            ("--url", &self.url),
            ("--name", &r.name),
            ("--labels", &labels),
            ("--group", &r.group),
            (user, &r.user),
            ("--profile", &r.profile),
            ("--workspace", &r.workspace),
            ("--outbound", &r.outbound),
        ];
        for (flag, value) in texts.into_iter().filter(|(_, value)| !value.is_empty()) {
            flags.extend([flag.to_owned(), value.clone()]);
        }
        flags.extend(variables(r).into_iter().flat_map(|v| ["--env".to_owned(), v]));
        if r.cpu_percent != 0 {
            flags.extend(["--cpus".into(), cpus(r.cpu_percent)]);
        }
        if r.memory_mb != 0 {
            flags.extend(["--memory".into(), r.memory_mb.to_string()]);
        }
        flags.extend(r.folders.iter().flat_map(|f| [if f.access == READ_WRITE { "--write" } else { "--read" }.to_owned(), f.path.clone()]));
        let switches = [
            ("--jit", r.jit),
            ("--ephemeral", r.ephemeral),
            ("--disable-update", r.disable_update),
            ("--no-start-at-boot", !r.start_at_boot && !r.jit),
            ("--docker", r.docker),
            ("--docker-rootful", r.docker_rootful),
            ("--registration-token-stdin", self.token),
        ];
        flags.extend(switches.into_iter().filter(|(_, on)| *on).map(|(flag, _)| flag.to_owned()));
        flags
    }
}

impl Manager {
    async fn accounts(&self) -> Vec<Saved> {
        self.read("account list", &NONE).await.unwrap_or_else(|e| {
            self.say(&format!("Accounts are unavailable: {e:#}"));
            vec![]
        })
    }

    /// Keeps the chosen account while it exists, else takes the default one.
    fn use_account(&self, saved: &[Saved]) {
        let mut account = self.account.borrow_mut();
        let found = saved.iter().find(|a| a.id == account.0).or_else(|| saved.iter().find(|a| a.standard || saved.len() == 1));
        *account = found.map(|a| (a.id.clone(), a.login.clone())).unwrap_or_default();
    }

    fn needs_account(&self) -> &'static str {
        when(!self.has_account(), "needs a saved account: add or choose one under Accounts")
    }

    pub async fn home(&self) -> Result<()> {
        self.use_account(&self.accounts().await);
        self.menu("GitHub Runner Manager", async || {
            Ok(vec![
                item("Runners on this computer", async || self.local_runners().await).detail("status, start, stop, repair, update, remove"),
                item("Runners on GitHub", async || self.github_runners().await).detail("repository and organization runners, labels, groups, delete").why(self.needs_account()),
                item("Add a runner", async || self.add_runner("").await).detail("with a saved account or a registration token"),
                item("Accounts", async || self.account_menu().await).detail("connect, choose, verify, remove"),
                item("Operations", async || self.operations().await).detail("health, libraries, toolchains, fleet, workflows, audit, backups, updates"),
            ])
        })
        .await
    }

    // ---- runners on this computer

    async fn local(&self) -> Result<Vec<Status>> {
        self.read("runner list", if self.has_account() { &["--github"] } else { &[] }).await
    }

    async fn local_runners(&self) -> Result<()> {
        self.menu("Runners on this computer", async || {
            let mut items = vec![
                item("Add a runner", async || self.add_runner("").await),
                item("Adopt a runner folder", async || self.adopt().await).detail("a runner you set up by hand with config.sh or config.cmd"),
            ];
            for s in self.local().await? {
                let name = s.record.request.name.clone();
                items.push(item(name.clone(), act!([name] self.runner_menu(&name).await)).detail(describe(&s)));
            }
            Ok(items)
        })
        .await
    }

    async fn find(&self, name: &str) -> Result<Status> {
        let found = self.local().await?.into_iter().find(|s| s.record.request.name == name);
        found.ok_or_else(|| anyhow!("{name} is no longer set up here"))
    }

    /// Leaves the runner's menu when no runner has that name any more.
    async fn left(&self, name: &str) -> Result<()> {
        if self.find(name).await.is_ok() { Ok(()) } else { Err(Nav::Leave.into()) }
    }

    async fn runner_menu(&self, name: &str) -> Result<()> {
        self.menu(&format!("Runner {name}"), async || {
            let s = Rc::new(self.find(name).await?);
            Ok(self.runner_items(&s))
        })
        .await
    }

    fn runner_items(&self, s: &Rc<Status>) -> Vec<Item<'_>> {
        let (r, req) = (&s.record, &s.record.request);
        let old = legacy(&req.target);
        let elsewhere = if old { format!("it is registered on {}, which this version does not manage", req.target.host) } else { String::new() };
        let on_github = or(&elsewhere, when(s.github.is_none(), "needs a saved account and the runner registered on GitHub")).to_owned();
        let control = |label: &str, path: &'static str| {
            let can_skip = ["runner stop", "runner restart"].contains(&path);
            item(label, act!([s] self.apply(path, &[&s.record.request.name], Change { can_skip, ..Change::default() }).await))
        };
        let mut items = vec![
            item("Status", act!([s] { self.status(&s); Ok(()) })).detail(describe(s)),
            control("Start", "runner start"),
            control("Stop", "runner stop"),
            control("Restart", "runner restart"),
            control("Start at boot", "runner enable"),
            control("Don't start at boot", "runner disable"),
        ];
        if r.registered {
            items.push(item("Repair", act!([s] self.apply("runner repair", &[&s.record.request.name], Change { can_skip: true, ..Change::default() }).await)).detail("reinstall the service, reapply user, folders and access"));
            items.push(item("Register again", act!([s] self.register(&s.record.request).await)).detail("when GitHub no longer has this runner").why(elsewhere.as_str()));
        } else {
            let why = when(old, "its target host is no longer managed; remove it from this computer instead");
            items.push(item("Finish setup", act!([s] self.resume(&s.record.request).await)).detail("continue from the failed step with the same settings").why(why));
        }
        items.extend([
            item("Clean work folder", act!([s] {
                let change = Change { can_skip: true, ask: "Delete these files?".into(), ..Change::default() };
                self.apply("runner clean", &[&s.record.request.name], change).await
            }))
            .detail("delete what jobs left there to free disk space"),
            item("Clean on a schedule", act!([s] {
                let days = self.ask("Every how many days (0: never)", &s.record.clean_days.to_string()).await?;
                self.apply("runner clean-schedule", &[&s.record.request.name, &days], Change::default()).await
            }))
            .detail(if s.record.clean_days == 0 { "now off".into() } else { format!("now every {} days", s.record.clean_days) }),
            item("Logs", act!([s] self.show("runner logs", &[&s.record.request.name]).await)).detail("service and runner diagnostics, secrets removed"),
            item("Usage", act!([s] self.show("runner usage", &[&s.record.request.name]).await)).detail("processor, memory and disk used now"),
            item("Recent jobs", act!([s] self.show("runner jobs", &[&s.record.request.target.name, &s.record.request.name]).await)).why(on_github.clone()),
            item("Edit labels", act!([s] {
                let (target, id) = (&s.record.request.target, s.github.as_ref().map(|g| g.id.to_string()).unwrap_or_default());
                self.edit_labels(&target.scope, &target.name, &id, &s.record.request.labels).await
            }))
            .detail("custom labels on GitHub")
            .why(on_github.as_str()),
            item("Change runner version", act!([s] {
                let version = self.ask("Version (empty: the pinned one, or latest, or e.g. 2.338.2)", "").await?;
                let mut args = vec![s.record.request.name.as_str()];
                if !version.is_empty() {
                    args.extend(["--version", &version]);
                }
                self.apply("runner update", &args, Change { can_skip: true, ..Change::default() }).await
            }))
            .detail("install another official version beside this one")
            .why(when(!r.installed, "the service is not installed")),
            item("Roll back version", act!([s] self.apply("runner rollback", &[&s.record.request.name], Change { can_skip: true, ..Change::default() }).await))
                .detail(format!("to {}", or(&r.previous_version, "the version the last update replaced")))
                .why(when(r.previous_version.is_empty(), "no earlier version is kept")),
            item("Reconfigure", act!([s] self.reconfigure(&s.record.request).await)).detail("repository, labels, how it takes jobs, work folder, profile, Docker, network, folders, variables, limits"),
            item("Change user", act!([s] self.change_user(&s.record.request).await)).detail(format!("now {}; move it to another user", req.user)),
            item("Edit user access", act!([s] self.edit_user(&s.record.request).await)).detail(format!("profile, Docker and outbound limit of every runner of {}", req.user)),
            item("Clone", act!([s] self.clone_runner(&s.record.request).await)).detail("new runner with these settings"),
            item("Rename", act!([s] self.rename(&s).await)).detail("here and on GitHub; it registers again").why(elsewhere.as_str()),
            item("Jobs at the same time", act!([s] self.scale(&s.record.request).await))
                .detail("adds or removes numbered copies of this runner")
                .why(when(req.jit, "a just-in-time runner takes one job at a time")),
        ]);
        if req.jit {
            items.push(
                item("Serve just-in-time jobs", act!([s] {
                    let jobs = self.ask("How many jobs (0: until Ctrl-C)", "1").await?;
                    let note = "It runs here until the jobs are done or you press Ctrl-C.".into();
                    self.apply("runner jit", &[&s.record.request.name, "--jobs", &jobs], Change { can_skip: true, note, ..Change::default() }).await
                }))
                .detail("registers a single-use runner per job; Ctrl-C stops")
                .why(self.needs_account()),
            );
        }
        if !old {
            items.push(
                item("Follow the waiting jobs", act!([s] {
                    let (min, max) = (self.ask("Runners that always stay", "1").await?, self.ask("The most runners", "4").await?);
                    let note = "It runs here until you press Ctrl-C; the copies then stay.".into();
                    self.apply("runner autoscale", &[&s.record.request.name, "--min", &min, "--max", &max], Change { note, ..Change::default() }).await
                }))
                .detail("adds and removes copies with the number of jobs; Ctrl-C stops")
                .why(self.needs_account()),
            );
        }
        items.push(
            item("Remove from this computer", act!([s] {
                self.remove(&s).await?;
                self.left(&s.record.request.name).await
            }))
            .detail("local cleanup; optionally unregister on GitHub"),
        );
        items
    }

    fn status(&self, s: &Status) {
        let r = &s.record;
        self.print(&json!({
            "runner version": r.version, "user": r.request.user, "workspace": r.workspace, "labels": r.request.labels.join(", "),
            "registered": r.registered, "service installed": r.installed, "previous version": r.previous_version,
        }));
        for control in &r.controls {
            self.say(&format!("control {}: enforced={} {}", control.name, control.enforced, control.detail));
        }
    }

    /// Asks for the one-hour tokens a change needs when no account is chosen.
    pub(super) fn with_tokens(&self, target: &Target, registration: bool, removal: bool, change: Change) -> Change {
        if self.has_account() || !registration && !removal {
            return change;
        }
        let new = format!("a registration token from {}", target.settings_url());
        let old = format!("a removal token from {} (Remove on the runner)", target.runners_url());
        let (what, it, secrets) = match (registration, removal) {
            (true, true) => (format!("{new} and {old}"), "them", vec!["Registration token", "Removal token"]),
            (true, false) => (new, "it", vec!["Registration token"]),
            _ => (old, "it", vec!["Removal token"]),
        };
        Change { flags: vec!["--tokens-stdin"], note: format!("Without an account, copy {what}; you'll paste {it} after the review."), secrets, ..change }
    }

    async fn register(&self, r: &Request) -> Result<()> {
        let change = Change { can_skip: true, ask: format!("Register {} again?", r.name), ..Change::default() };
        self.apply("runner register", &[&r.name], self.with_tokens(&r.target, true, false, change)).await
    }

    async fn rename(&self, s: &Status) -> Result<()> {
        let (r, name) = (&s.record.request, &s.record.request.name);
        let to = self.required(&format!("New name (now {name})"), "").await?;
        let anyway = "Rename it anyway? If GitHub keeps the old name, delete it there.".into();
        let change = Change { can_skip: true, ask: format!("Rename {name} to {to}?"), anyway, ..Change::default() };
        self.apply("runner rename", &[name, &to], self.with_tokens(&r.target, !r.jit, s.record.registered, change)).await?;
        self.left(name).await
    }

    async fn scale(&self, r: &Request) -> Result<()> {
        let jobs = self.required(&format!("How many jobs at the same time (1 to {MAX_JOBS})"), "").await?;
        let plan = runners::plan_scale(&r.name, jobs.parse().context("enter a number")?)?;
        let renames = !plan.rename.is_empty();
        let change = self.with_tokens(&r.target, !plan.add.is_empty() || renames, !plan.remove.is_empty() || renames, Change { can_skip: true, ..Change::default() });
        self.apply("runner scale", &[&r.name, &jobs], change).await?;
        self.left(&r.name).await
    }

    async fn edit_labels(&self, scope: &str, target: &str, id: &str, current: &[String]) -> Result<()> {
        let labels = self.ask("Custom labels, comma-separated (replaces them; built-in labels stay; - removes all)", &current.join(",")).await?;
        let labels = if labels == "-" { vec![] } else { split_list(&labels) };
        let args: Vec<_> = [scope, target, id].into_iter().chain(labels.iter().map(String::as_str)).collect();
        self.apply("runner labels", &args, Change::default()).await
    }

    pub(super) async fn remove(&self, s: &Status) -> Result<()> {
        let (r, req, name) = (&s.record, &s.record.request, &s.record.request.name);
        if req.target == Target::default() {
            self.say("Its record is damaged, so only its service and files can be removed.");
            let ask = format!("Remove what is left of {name}?");
            return self.apply("runner remove", &[name, "--force"], Change { ask, ..Change::default() }).await;
        }
        let mut args = vec![name.as_str()];
        let mut change = Change { can_skip: true, ask: format!("Remove {name} from this computer?"), ..Change::default() };
        change.anyway = "Remove it anyway? Steps that fail are skipped and listed, and the runner is no longer managed here.".into();
        if legacy(&req.target) {
            self.say("Its registration is on a host this version doesn't contact; delete it on that host's runner settings page afterwards.");
        } else if r.registered && self.yes("Also remove it from GitHub (unregister)?", true).await? {
            change.ask = format!("Remove {name} from this computer and unregister it on GitHub?");
            args.push("--unregister");
            if !self.has_account() {
                self.say(&format!("Without an account, unregistering needs a removal token from {} (Remove on the runner); you'll paste it after the review.", req.target.runners_url()));
                change.secrets = vec!["Removal token"];
                args.push("--removal-token-stdin");
            }
        }
        if r.workspace_created && self.yes("Also delete the work folder setup created?", false).await? {
            args.push("--delete-workspace");
        }
        if r.user_created && self.yes(&format!("Also delete the user {} setup created (kept if another runner uses it)?", req.user), false).await? {
            args.push("--delete-user");
        }
        self.apply("runner remove", &args, change).await
    }

    // ---- add, finish, clone, reconfigure

    /// Reviews and sets up a runner; a token is asked for after the review.
    async fn submit(&self, new: &New) -> Result<()> {
        let mut change = Change { ask: "Set up this runner?".into(), ..Change::default() };
        if !new.token {
            return self.apply("runner add", &new.flags(), change).await;
        }
        change.note = format!("After you agree, paste a registration token from {} (it lasts one hour).", parse_target(&new.url)?.settings_url());
        change.secrets = vec!["Registration token"];
        let account = self.account.take(); // the token registers it, not an account
        let result = self.apply("runner add", &new.flags(), change).await;
        self.account.replace(account);
        result
    }

    /// Asks for a new runner's settings step by step; :b goes back a step.
    pub(super) async fn add_runner(&self, url: &str) -> Result<()> {
        self.say("\nAdd a runner. Enter keeps the default shown in brackets; :b goes back, :c cancels.");
        let mut new = New { url: url.into(), request: Request { create_user: true, start_at_boot: true, ..Request::default() }, ..New::default() };
        let mut step = 0_usize;
        loop {
            let done = match step {
                0 => self.ask_credential(&mut new).await,
                1 if url.is_empty() => self.ask_target(&mut new).await,
                1 => Ok(()),
                2 => self.ask_name(&mut new).await,
                3 => self.ask_behavior(&mut new).await,
                4 => self.ask_user(&mut new.request).await,
                5 => self.ask_access(&mut new.request).await,
                _ => return self.submit(&new).await,
            };
            match done {
                Ok(()) => step += 1,
                // A step that asks nothing is passed on the way back too.
                Err(e) if nav(&e) == Some(Nav::Back) => {
                    step = match step {
                        2 if !url.is_empty() => 0,
                        1.. => step - 1,
                        0 => return Err(Nav::Cancel.into()),
                    };
                    if step == 0 && !self.has_account() {
                        return Err(Nav::Cancel.into());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn ask_credential(&self, new: &mut New) -> Result<()> {
        let login = self.account.borrow().1.clone();
        if !self.has_account() {
            self.say("No saved account is chosen: you'll paste a registration token from GitHub.");
            new.token = true;
            return Ok(());
        }
        new.token = self.pick("Credential", &[format!("Use the saved account {login}"), "Paste a registration token from GitHub (no account needed)".into()]).await? == 1;
        new.request.jit &= !new.token; // just-in-time registers through an account
        Ok(())
    }

    async fn ask_target(&self, new: &mut New) -> Result<()> {
        if !new.token {
            let kind = self.pick("Target", &["Choose one of my repositories", "Choose one of my organizations", "Enter a URL"]).await?;
            if kind < 2 {
                new.url = format!("https://github.com/{}", self.choose_target(["repos", "orgs"][kind]).await?);
                return Ok(());
            }
        }
        loop {
            new.url = self.required("Repository or organization URL (https://github.com/OWNER[/REPO])", &new.url).await?;
            match parse_target(&new.url) {
                Ok(_) => return Ok(()),
                Err(e) => self.say(&format!("  {e:#}")),
            }
        }
    }

    async fn ask_name(&self, new: &mut New) -> Result<()> {
        let r = &mut new.request;
        r.name = self.ask("Runner name (empty: this computer's name)", &r.name).await?;
        // Its own name as a label lets a workflow ask for exactly this runner.
        let own = or(&r.name, &default_name()).to_owned();
        let labels = self.ask("Extra labels, comma-separated (- for none)", or(&r.labels.join(","), runners::own_label(&own))).await?;
        r.labels = if labels == "-" { vec![] } else { split_list(&labels) };
        r.group = if parse_target(&new.url)?.scope == "org" { self.ask("Runner group (empty: Default)", &r.group).await? } else { String::new() };
        Ok(())
    }

    async fn ask_behavior(&self, new: &mut New) -> Result<()> {
        let r = &mut new.request;
        if !new.token {
            r.jit = self.yes("Just-in-time: register a single-use runner for each job (no start at boot, not ephemeral)?", r.jit).await?;
        }
        if r.jit {
            r.ephemeral = false;
        } else {
            r.start_at_boot = self.yes("Start when the computer starts?", r.start_at_boot).await?;
            r.ephemeral = self.yes("Ephemeral: take one job, then unregister?", r.ephemeral).await?;
        }
        r.disable_update = self.yes("Turn off the runner's automatic updates?", r.disable_update).await?;
        Ok(())
    }

    async fn ask_user(&self, r: &mut Request) -> Result<()> {
        let create = self.pick("Run jobs as", &["A new dedicated non-admin user (recommended)", "An existing non-admin user"]).await? == 0;
        if create != r.create_user {
            r.user.clear();
        }
        r.create_user = create;
        r.user = if create { self.ask("New user name (empty: ghr-RUNNERNAME)", &r.user).await? } else { self.existing_user(&r.user).await? };
        r.profile = [RESTRICTED, STANDARD][self.pick("Profile", &PROFILES).await?].into();
        match default_workspace(create, &r.profile, &r.workspace, or(&r.name, &default_name())) {
            Some(note) => self.say(&format!("  {note}")),
            None => r.workspace = self.ask("Work folder (empty: the default under the manager's folder)", &r.workspace).await?,
        }
        Ok(())
    }

    /// Lists the users that already run runners here, with those runners.
    async fn existing_user(&self, now: &str) -> Result<String> {
        let users = runners::users_of(self.local().await.unwrap_or_default());
        let mut options: Vec<_> = users.iter().map(|(user, runners)| format!("{user} (runs {})", runners.join(", "))).collect();
        options.push("Another existing user".into());
        let picked = if users.is_empty() { 0 } else { self.pick("Existing user", &options).await? };
        match users.into_keys().nth(picked) {
            Some(user) => Ok(user),
            None => self.required("Existing user name", now).await,
        }
    }

    pub(super) async fn change_user(&self, r: &Request) -> Result<()> {
        let create = self.pick(&format!("Run {} (now {}) as", r.name, r.user), &["An existing non-admin user", "A new dedicated non-admin user"]).await? == 1;
        let user = if create { self.required("New user name", "").await? } else { self.existing_user("").await? };
        let mut args = vec![r.name.as_str(), &user];
        if create {
            args.push("--create");
        }
        self.apply("runner change-user", &args, Change { can_skip: true, ask: format!("Move {} to {user}?", r.name), ..Change::default() }).await
    }

    async fn ask_access(&self, r: &mut Request) -> Result<()> {
        r.folders = self.ask_folders("Extra folder the runner can use (empty: done)").await?;
        let options = ["No Docker", "Rootless Docker as the runner user (Linux)", "Rootful: add the user to the docker group (administrator-equivalent)"];
        let docker = self.pick("Docker for jobs", &options[..if r.profile == STANDARD { 3 } else { 2 }]).await?;
        (r.docker, r.docker_rootful) = (docker > 0, docker == 2);
        r.outbound = self.ask_outbound(&r.outbound).await?;
        Ok(())
    }

    async fn ask_outbound(&self, now: &str) -> Result<String> {
        let options = ["Outbound: no limit", "Outbound: only DNS, HTTP and HTTPS ports, to any host", "Outbound: only GitHub and the websites I list (Linux, restricted profile without Docker)"];
        Ok(match self.pick(&format!("Outbound network (now: {})", or(now, "no limit")), &options).await? {
            0 => String::new(),
            1 => OUTBOUND_WEB.into(),
            _ => {
                let sites = self.ask("Websites with commas between, such as registry.npmjs.org,*.example.com", now.strip_prefix(OUTBOUND_SITES).unwrap_or_default()).await?;
                format!("{OUTBOUND_SITES}{}", sites.replace(' ', "").to_lowercase())
            }
        })
    }

    async fn ask_folders(&self, question: &str) -> Result<Vec<runners::FolderGrant>> {
        let mut folders = vec![];
        loop {
            let path = self.ask(question, "").await?;
            if path.is_empty() {
                return Ok(folders);
            }
            let access = if self.yes("  Read and write (no: read only)?", false).await? { READ_WRITE } else { runners::READ_ONLY };
            folders.push(runners::FolderGrant { path, access: access.into() });
        }
    }

    /// Lists the account's repositories or organizations to pick one.
    async fn choose_target(&self, kind: &str) -> Result<String> {
        self.say("Reading from GitHub…");
        let found: Vec<Value> = self.read(kind, &NONE).await?;
        let (field, title) = if kind == "repos" { ("full_name", "Repository") } else { ("login", "Organization") };
        let names: Vec<_> = found.iter().filter_map(|row| row[field].as_str()).collect();
        if names.is_empty() {
            self.say("  GitHub returned none for this account.");
            return Err(Nav::Back.into());
        }
        Ok(names[self.pick(title, &names).await?].into())
    }

    /// Adds the same runner again; setup goes on from the failed step.
    async fn resume(&self, r: &Request) -> Result<()> {
        if r.jit && !self.has_account() {
            bail!(NEEDS_ACCOUNT_FOR_JIT);
        }
        self.submit(&New { request: r.clone(), url: r.target.url(), token: !self.has_account() }).await
    }

    async fn adopt(&self) -> Result<()> {
        let folder = self.required("Folder of the existing runner (it has .runner)", "").await?;
        let user = self.ask("Run it as this existing non-admin user (empty: a new dedicated user)", "").await?;
        let mut args = vec![folder.as_str()];
        if !user.is_empty() {
            args.extend(["--user", &user]);
        }
        args.extend(["--profile", [RESTRICTED, STANDARD][self.pick("Profile", &PROFILES).await?]]);
        if self.yes("Let jobs use rootless Docker (Linux)?", false).await? {
            args.push("--docker");
        }
        if !self.has_account() {
            self.say("No account is chosen: labels and the running-job check come from the folder only (offline).");
            args.push("--offline");
        }
        self.apply("runner adopt", &args, Change { can_skip: true, ask: "Adopt this runner?".into(), ..Change::default() }).await
    }

    async fn clone_runner(&self, r: &Request) -> Result<()> {
        let name = self.required("New runner name", "").await?;
        let user = self.ask("Run the clone as this user (empty: follow the source's choice)", "").await?;
        let mut args = vec![r.name.as_str(), "--name", &name];
        if !user.is_empty() {
            args.extend(["--user", &user]);
        }
        let mut change = Change { ask: "Set up the clone?".into(), ..Change::default() };
        if !self.has_account() {
            if r.jit {
                bail!(NEEDS_ACCOUNT_FOR_JIT);
            }
            change.note = format!("After you agree, paste a registration token from {}.", r.target.settings_url());
            change.secrets = vec!["Registration token"];
            args.push("--registration-token-stdin");
        }
        self.apply("runner clone", &args, change).await
    }

    pub(super) async fn reconfigure(&self, r: &Request) -> Result<()> {
        self.say("Enter keeps each current value; - removes the labels or the group.");
        let mut args = vec![r.name.clone()];
        let keep_or_clear = |answer: String| if answer == "-" { String::new() } else { answer };
        let url = self.ask("Repository or organization URL", &r.target.url()).await?;
        let moves = url != r.target.url();
        if moves {
            args.extend(["--url".into(), url]);
        }
        let labels = keep_or_clear(self.ask("Custom labels, comma-separated", &r.labels.join(",")).await?);
        if labels != r.labels.join(",") {
            args.extend(["--labels".into(), labels]);
        }
        if r.target.scope == "org" {
            let group = keep_or_clear(self.ask("Runner group", &r.group).await?);
            if group != r.group {
                args.extend(["--group".into(), group]);
            }
        }
        let jit = if self.has_account() || r.jit { self.yes("Just-in-time: register a single-use runner for each job?", r.jit).await? } else { false };
        let mut again = !jit && (r.jit || moves);
        if jit != r.jit {
            args.push(format!("--jit={jit}"));
        }
        if !jit {
            let ephemeral = self.yes("Ephemeral: take one job, then unregister?", r.ephemeral).await?;
            if ephemeral != r.ephemeral {
                args.push(format!("--ephemeral={ephemeral}"));
                again = true;
            }
        }
        let quiet = self.yes("Turn off the runner's automatic updates?", r.disable_update).await?;
        if quiet != r.disable_update {
            args.push(format!("--disable-update={quiet}"));
            again |= !jit;
        }
        let workspace = keep_or_clear(self.ask("Work folder (-: the default under the manager's folder)", &r.workspace).await?);
        if workspace != r.workspace {
            args.extend(["--workspace".into(), workspace]);
        }
        if !jit {
            let boot = self.yes("Start when the computer starts?", r.start_at_boot).await?;
            if boot != r.start_at_boot {
                args.push(format!("--start-at-boot={boot}"));
            }
        }
        args.extend(self.ask_policies(r).await?);
        let folders: Vec<_> = r.folders.iter().map(|f| format!("{} {}", f.access, f.path)).collect();
        self.say(&format!("Extra folders now: {}", or(&folders.join("; "), "none")));
        if self.yes("Replace the extra folder list?", false).await? {
            let folders = self.ask_folders("Folder (empty: done)").await?;
            if folders.is_empty() {
                args.push("--no-folders".into());
            }
            args.extend(folders.into_iter().flat_map(|f| [if f.access == READ_WRITE { "--write" } else { "--read" }.into(), f.path]));
        }
        self.say(&format!("Variables for jobs now: {}", or(&variables(r).join("; "), "none")));
        if self.yes("Replace the variables?", false).await? {
            let pairs = self.ask_pairs("NAME=VALUE, such as HTTPS_PROXY=http://proxy:3128 (empty: done)", "--env").await?;
            args.extend(if pairs.is_empty() { vec!["--no-env".into()] } else { pairs });
        }
        if cfg!(target_os = "linux") {
            let limits = [("Most processors, such as 1.5 (0: no limit)", "--cpus", cpus(r.cpu_percent)), ("Most memory in MB (0: no limit)", "--memory", r.memory_mb.to_string())];
            for (question, flag, current) in limits {
                let value = self.ask(question, &current).await?;
                if value != current {
                    args.extend([flag.into(), value]);
                }
            }
        }
        if args.len() == 1 {
            self.say("Nothing to change.");
            return Ok(());
        }
        let mut change = Change { can_skip: true, ..Change::default() };
        if again && !self.has_account() {
            change.note = "After you agree, paste a registration token from the runner settings page.".into();
            change.secrets = vec!["Registration token"];
            args.push("--registration-token-stdin".into());
        }
        self.apply("runner reconfigure", &args, change).await
    }

    /// Asks for what runners of one user share; the flags of what changes.
    async fn ask_policies(&self, r: &Request) -> Result<Vec<String>> {
        let mut args = vec![];
        let restricted = r.profile != STANDARD;
        let standard = self.yes("Standard profile (no SSH denial or sandbox; no: Restricted)?", !restricted).await?;
        if standard == restricted {
            args.extend(["--profile".into(), if standard { STANDARD } else { RESTRICTED }.into()]);
        }
        let options = ["No Docker", "Rootless Docker as the runner user (Linux)", "Rootful: the computer's own Docker (administrator-equivalent)"];
        let now = usize::from(r.docker) + usize::from(r.docker && r.docker_rootful);
        let docker = self.pick(&format!("Docker for jobs (now: {})", options[now]), &options[..if standard { 3 } else { 2 }]).await?;
        if docker != now {
            args.extend([["--docker=false"].as_slice(), &["--docker", "--docker-rootful=false"], &["--docker-rootful"]][docker].iter().map(|flag| (*flag).to_owned()));
        }
        let outbound = self.ask_outbound(&r.outbound).await?;
        if outbound != r.outbound {
            args.extend(["--outbound".into(), or(&outbound, "any").to_owned()]);
        }
        Ok(args)
    }

    pub(super) async fn edit_user(&self, r: &Request) -> Result<()> {
        let mut args = self.ask_policies(r).await?;
        if args.is_empty() {
            self.say("Nothing to change.");
            return Ok(());
        }
        args.insert(0, r.user.clone());
        self.apply("runner edit-user", &args, Change { can_skip: true, ask: format!("Change every runner of {}?", r.user), ..Change::default() }).await
    }

    /// Asks for values until an empty one, each with its flag.
    async fn ask_pairs(&self, question: &str, flag: &str) -> Result<Vec<String>> {
        let mut pairs = vec![];
        loop {
            let pair = self.ask(question, "").await?;
            if pair.is_empty() {
                return Ok(pairs);
            }
            pairs.extend([flag.to_owned(), pair]);
        }
    }

    // ---- runners on GitHub

    async fn github_runners(&self) -> Result<()> {
        let org = self.pick("Runners on GitHub: scope", &["Repository", "Organization"]).await? == 1;
        let (scope, kind, plural, form) = if org { ("org", "orgs", "organizations", "Organization login") } else { ("repo", "repos", "repositories", "OWNER/REPO") };
        let mine = self.pick("Target", &[format!("Choose from my {plural}"), "Enter it".into()]).await? == 0;
        let target = if mine { self.choose_target(kind).await? } else { self.required(form, "").await? };
        let target = Rc::new(target);
        self.menu(&format!("Runners on GitHub: {target}"), async || {
            let found: Vec<githubapi::Runner> = self.read("runners", &[scope, &target]).await?;
            let mut items = vec![item("Add a runner here", act!([target] self.add_runner(&format!("https://github.com/{target}")).await))];
            if org {
                items.push(item("Runner groups and repository access", act!([target] self.group_access(&target).await)).detail("which repositories may use a group"));
            }
            for r in found.into_iter().map(Rc::new) {
                let state = format!("{} · {}{}", r.os, r.status, when(r.busy, ", busy"));
                items.push(item(r.name.clone(), act!([r, target] self.remote_runner(scope, &target, &r).await)).detail(state));
            }
            Ok(items)
        })
        .await
    }

    pub(super) async fn remote_runner(&self, scope: &str, target: &str, r: &githubapi::Runner) -> Result<()> {
        let id = &r.id.to_string();
        let not_org = when(scope != "org", "runner groups belong to organizations");
        self.menu(&format!("GitHub runner {} (ID {id})", r.name), async || {
            Ok(vec![
                item("Details", async || self.show("runner inspect", &[scope, target, id]).await),
                item("Recent jobs", async || self.show("runner jobs", &[target, &r.name]).await),
                item("Edit labels", async || {
                    // Read again: they may have changed since the list was shown.
                    let now: githubapi::Runner = self.read("runner inspect", &[scope, target, id]).await?;
                    let labels: Vec<_> = now.labels.into_iter().filter(|l| l.kind == "custom").map(|l| l.name).collect();
                    self.edit_labels(scope, target, id, &labels).await
                }),
                item("Move to a runner group", async || self.move_group(scope, target, id, true).await).why(not_org),
                item("Return to the default group", async || self.move_group(scope, target, id, false).await).why(not_org),
                item("Delete on GitHub", async || {
                    let note = format!(
                        "Deletes {} (runner ID {id}) from {} {target} on GitHub. GitHub stops sending it jobs; its service, user and files stay where it runs. For a runner on this computer, use Remove under Runners on this computer instead.",
                        r.name,
                        if scope == "repo" { "repository" } else { "organization" }
                    );
                    if self.confirmed("runner delete-remote", &[scope, target, id], Change { note, ask: format!("Delete {} on GitHub?", r.name), ..Change::default() }).await? {
                        return Err(Nav::Leave.into());
                    }
                    Ok(())
                })
                .detail("unregister only; nothing changes on the computer that runs it"),
            ])
        })
        .await
    }

    async fn groups(&self, scope: &str, target: &str) -> Result<Vec<RunnerGroup>> {
        let groups: Vec<RunnerGroup> = self.read("groups list", &[scope, target]).await?;
        if groups.is_empty() {
            bail!("this organization has no runner groups");
        }
        Ok(groups)
    }

    async fn group_access(&self, org: &str) -> Result<()> {
        let groups = self.groups("org", org).await?;
        let names: Vec<_> = groups.iter().map(|g| format!("{} (ID {}, {} access)", g.name, g.id, g.visibility)).collect();
        let group = &groups[self.pick("Runner group", &names).await?];
        let deny = self.pick("Change", &["Let a repository use this group", "Stop a repository from using this group"]).await? == 1;
        let repo = self.required("OWNER/REPO", "").await?;
        if group.visibility != "selected" {
            self.say("Note: GitHub applies a repository list only to groups with selected-repository access.");
        }
        self.apply(if deny { "groups deny-repo" } else { "groups allow-repo" }, &[org, &group.id.to_string(), &repo], Change::default()).await
    }

    async fn move_group(&self, scope: &str, target: &str, id: &str, into: bool) -> Result<()> {
        let groups = self.groups(scope, target).await?;
        let names: Vec<_> = groups.iter().map(|g| &g.name).collect();
        let group = groups[self.pick(if into { "Move into group" } else { "Remove from group" }, &names).await?].id.to_string();
        self.apply(if into { "groups add-runner" } else { "groups remove-runner" }, &[scope, target, &group, id], Change::default()).await
    }

    // ---- accounts

    async fn account_menu(&self) -> Result<()> {
        self.menu("Accounts", async || {
            let saved = self.accounts().await;
            self.use_account(&saved);
            let mut items = vec![];
            for a in saved.into_iter().map(Rc::new) {
                let used = when(a.id == self.account.borrow().0, ", in use");
                let state = format!("{}{used}{}", a.method, when(a.standard, ", default"));
                items.push(item(a.name(), act!([a] self.one_account(&a).await)).detail(state));
            }
            items.extend([
                item("Add a personal access token", async || {
                    let note = "You'll paste the token next; it is hidden and kept in the OS vault.".into();
                    self.apply("account add", &NONE, Change { note, ask: "Continue?".into(), ..Change::default() }).await
                }),
                item("Connect a GitHub CLI session", async || self.connect_gh().await),
                item("Add a GitHub App installation", async || self.add_app().await),
                item("Back up or restore account settings", async || self.profile_backup().await),
            ]);
            Ok(items)
        })
        .await
    }

    async fn one_account(&self, a: &Saved) -> Result<()> {
        let id = a.id.as_str();
        self.menu(&format!("Account {}", a.name()), async || {
            Ok(vec![
                item("Use for this session", async || {
                    self.account.replace((a.id.clone(), a.login.clone()));
                    self.say(&format!("Using {}.", a.name()));
                    Err(Nav::Leave.into())
                }),
                item("Make it the default", async || self.apply("account default", &[id], Change::default()).await),
                item("Verify", async || self.show_as(a, "account verify", &[]).await).detail("who it acts as"),
                item("Check access to a repository or organization", async || {
                    let target = self.required("OWNER/REPO or organization", "").await?;
                    match target.split_once('/') {
                        Some((owner, repo)) => self.show_as(a, "account check-access", &["repo", owner, repo]).await,
                        None => self.show_as(a, "account check-access", &["org", &target]).await,
                    }
                }),
                item("Rename", async || {
                    let name = self.required("Display name", &a.display_name).await?;
                    self.confirmed("account rename", &[id, &name], Change::default()).await?;
                    Err(Nav::Leave.into()) // back to the list, which shows the new name
                }),
                item("Replace its token", async || self.apply("account rotate", &[id], Change { ask: "Paste the new token next?".into(), ..Change::default() }).await)
                    .why(when(a.method != "pat", "only for token accounts")),
                item("Replace its App private key", async || {
                    let key = self.required("Path to the new private key (.pem)", "").await?;
                    self.apply("account rotate-app-key", &[id, "--key-file", &key], Change::default()).await
                })
                .why(when(a.method != "app", "only for GitHub App accounts")),
                item("Remove", async || {
                    if self.confirmed("account remove", &[id], Change { ask: format!("Remove {}?", a.name()), ..Change::default() }).await? {
                        return Err(Nav::Leave.into());
                    }
                    Ok(())
                })
                .detail("and its vault credential"),
            ])
        })
        .await
    }

    /// Shows a command's result for another account than the chosen one.
    async fn show_as(&self, account: &Saved, path: &str, rest: &[&str]) -> Result<()> {
        let chosen = self.account.replace((account.id.clone(), account.login.clone()));
        let result = self.show(path, rest).await;
        self.account.replace(chosen);
        result
    }

    async fn connect_gh(&self) -> Result<()> {
        let sessions: Vec<Value> = self.read("account gh-sessions", &NONE).await?;
        let here = sessions.iter().filter(|s| ["", "github.com"].contains(&s["host"].as_str().unwrap_or_default()));
        let logins: Vec<_> = here.filter_map(|s| s["login"].as_str()).collect();
        if logins.is_empty() {
            bail!("GitHub CLI has no github.com session here; run gh auth login first");
        }
        self.apply("account connect-gh", &[logins[self.pick("GitHub CLI session", &logins).await?]], Change::default()).await
    }

    async fn add_app(&self) -> Result<()> {
        let app = self.required("GitHub App ID", "").await?;
        let key = self.required("Path to the App's private key (.pem); it moves to the OS vault", "").await?;
        let mut args = vec!["--app-id", &app, "--key-file", &key];
        self.show("account app-installations", &args).await?;
        let installation = self.ask("Installation ID (empty: the only one)", "").await?;
        if !installation.is_empty() {
            args.extend(["--installation", &installation]);
        }
        self.apply("account add-app", &args, Change::default()).await
    }

    async fn profile_backup(&self) -> Result<()> {
        let choice = self.pick("Account settings", &["Back up account settings (encrypted)", "Restore account settings", "Re-encrypt the account database with a new key"]).await?;
        if choice == 2 {
            return self.apply("backup rotate-key", &NONE, Change::default()).await;
        }
        self.with_file(["backup create", "backup restore"][choice], "You'll be asked for the backup passphrase.").await
    }

    async fn with_file(&self, path: &str, note: &str) -> Result<()> {
        let file = self.required("File", "").await?;
        self.apply(path, &[file], Change { note: note.into(), ..Change::default() }).await
    }

    // ---- operations

    async fn operations(&self) -> Result<()> {
        self.menu("Operations", async || {
            Ok(vec![
                item("Health", async || self.show("monitor", if self.has_account() { &["--github"] } else { &[] }).await).detail("memory, load, disks, services, alerts"),
                item("Preflight", async || {
                    let url = self.required("Repository or organization URL", "").await?;
                    let folder = self.ask("Planned work folder (optional)", "").await?;
                    let args = ["--url", &url, "--workspace", &folder];
                    self.show("preflight", &args[..if folder.is_empty() { 2 } else { 4 }]).await
                })
                .detail("check before adding a runner"),
                item("Runner libraries", async || self.libraries().await).detail("list missing runtime packages, then install"),
                item("Change several runners", async || self.bulk().await).detail("start, stop, restart, boot, repair, update, clean or remove together"),
                item("Toolchains", async || self.toolchains().await).detail("Node.js, Python, Go, Java, .NET for runners"),
                item("Fleet file", async || self.fleet().await).detail("export, plan and apply"),
                item("Workflow runs", async || self.workflows().await).detail("list, dispatch, cancel, re-run").why(self.needs_account()),
                item("Audit trail and roles", async || self.audit().await),
                item("Runner state backup", async || {
                    let choice = self.pick("Runner state", &["Back up", "Restore missing journals", "Back up on a schedule", "Show the schedule", "End the schedule"]).await?;
                    match choice {
                        2 => {
                            let (folder, days) = (self.required("Folder", "").await?, self.ask("Every how many days", "1").await?);
                            let keep = self.ask("How many backups to keep", "14").await?;
                            let note = "You'll be asked for the backup passphrase.".into();
                            return self.apply("backup schedule", &[&folder, "--every", &days, "--keep", &keep], Change { note, ..Change::default() }).await;
                        }
                        3 => return self.show("backup schedule", &[""; 0]).await,
                        4 => return self.apply("backup schedule", &["--off"], Change::default()).await,
                        _ => {}
                    }
                    self.with_file(["backup runners", "backup restore-runners"][choice], "You'll be asked for the backup passphrase.").await
                })
                .detail("journals, roles and saved permissions (administrator)"),
                item("Runner packages", async || {
                    let choice = self.pick("Runner package", &["Download and verify", "Stage into a private folder"]).await?;
                    self.show(["runner package download", "runner package stage"][choice], &[self.required("Folder", "").await?]).await
                })
                .detail("download or stage the verified official runner"),
                item("Application updates", async || self.updates().await),
                item("Check this installation", async || {
                    self.show("version", &NONE).await?;
                    self.show("database check", &NONE).await?;
                    self.show("doctor", &NONE).await
                })
                .detail("local storage, vault and versions"),
            ])
        })
        .await
    }

    async fn libraries(&self) -> Result<()> {
        let check: Value = self.read("runner deps", &["--dry-run"]).await?;
        let missing: Vec<_> = check["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if missing.is_empty() {
            self.say("All runner libraries are present.");
            return Ok(());
        }
        let note = format!("Installs the packages that provide: {} (from this computer's package sources).", missing.join(", "));
        self.apply("runner deps", &NONE, Change { note, ask: "Install them?".into(), ..Change::default() }).await
    }

    async fn pick_runners(&self) -> Result<Vec<String>> {
        let names: Vec<_> = self.local().await?.into_iter().map(|s| s.record.request.name).collect();
        if names.is_empty() {
            bail!("no runners are set up on this computer");
        }
        for (i, name) in names.iter().enumerate() {
            self.say(&format!("{:>3}  {name}", i + 1));
        }
        let answer = self.required("Runner numbers, comma-separated, or all", "all").await?;
        if answer == "all" {
            return Ok(names);
        }
        let picked = split_list(&answer).into_iter().map(|part| {
            let name = part.parse::<usize>().ok().and_then(|n| names.get(n.wrapping_sub(1)));
            name.cloned().ok_or_else(|| anyhow!("{part:?} is not one of the numbers"))
        });
        let mut picked = picked.collect::<Result<Vec<_>>>()?;
        let mut seen = std::collections::HashSet::new();
        picked.retain(|name| seen.insert(name.clone()));
        if picked.is_empty() { Err(Nav::Cancel.into()) } else { Ok(picked) }
    }

    async fn bulk(&self) -> Result<()> {
        let actions = ["start", "stop", "restart", "enable", "disable", "repair", "update", "clean", "remove"];
        let action = actions[self.pick("Action for several runners", &actions).await?];
        let names = self.pick_runners().await?;
        let mut args: Vec<_> = std::iter::once(action).chain(names.iter().map(String::as_str)).collect();
        if ["start", "enable", "disable"].contains(&action) {
            // These leave a running job alone.
        } else if self.yes("Go ahead while a job is running (it is cancelled)?", false).await? {
            args.push("--force");
        }
        if action == "remove" {
            let choices = [
                ("Also remove them from GitHub (needs an account)?", "--unregister"),
                ("Also delete the work folders setup created?", "--delete-workspace"),
                ("Also delete the users setup created?", "--delete-user"),
            ];
            for (question, flag) in &choices[usize::from(!self.has_account())..] {
                if self.yes(question, false).await? {
                    args.push(flag);
                }
            }
        }
        let note = "One authorization; each runner is checked and recorded on its own.".into();
        self.apply("runner bulk", &args, Change { note, ..Change::default() }).await
    }

    async fn toolchains(&self) -> Result<()> {
        self.menu("Toolchains", async || {
            Ok(vec![
                item("What is installed", async || self.show("toolchain list", &NONE).await),
                item("Versions a publisher offers", async || self.show("toolchain versions", &[self.pick_tool().await?]).await),
                item("Install a version", async || self.change_tool("toolchain install", true).await),
                item("Update to the newest allowed version", async || self.change_tool("toolchain update", false).await),
                item("Pin a version or prefix", async || self.change_tool("toolchain pin", true).await),
                item("Roll back the last update", async || self.change_tool("toolchain rollback", false).await),
                item("Repair a version", async || self.change_tool("toolchain repair", true).await),
                item("Remove a version", async || self.change_tool("toolchain remove", true).await),
            ])
        })
        .await
    }

    async fn pick_tool(&self) -> Result<&'static str> {
        let tools = ["node", "python", "go", "java", "dotnet"];
        Ok(tools[self.pick("Tool", &tools).await?])
    }

    async fn change_tool(&self, path: &str, version: bool) -> Result<()> {
        let mut args = vec![self.pick_tool().await?.to_owned()];
        if version {
            args.push(self.required("Version or prefix (e.g. 22, lts, latest)", "").await?);
        }
        args.extend(self.pick_runners().await?.into_iter().flat_map(|name| ["--runner".into(), name]));
        self.apply(path, &args, Change::default()).await
    }

    async fn fleet(&self) -> Result<()> {
        let choice = self.pick("Fleet file", &["Export this computer's runners to a file", "Plan: what applying a file would change", "Apply a file"]).await?;
        let file = self.required("File", "").await?;
        if choice == 0 {
            let data = self.act(self.args("fleet export", &NONE), None).await?;
            if !Path::new(&file).exists() {
                write_new(&file, &data)?;
            } else if self.yes(&format!("{file} exists. Replace it?"), false).await? {
                std::fs::write(&file, &data).with_context(|| format!("write {file}"))?;
            } else {
                self.say("Nothing was changed.");
                return Ok(());
            }
            self.say(&format!("Saved {file}."));
            return Ok(());
        }
        self.show("fleet plan", &[&file]).await?;
        if choice == 1 {
            return Ok(());
        }
        self.apply("fleet apply", &[&file], Change { can_skip: true, ask: "Apply this plan?".into(), ..Change::default() }).await
    }

    async fn workflows(&self) -> Result<()> {
        let repo = self.required("OWNER/REPO", "").await?;
        let repo = repo.as_str();
        let on_run = async |path: &str, flags: &[&str]| {
            let id = self.required("Run ID", "").await?;
            self.apply(path, &[&[repo, &id], flags].concat(), Change::default()).await
        };
        self.menu(&format!("Workflow runs: {repo}"), async || {
            Ok(vec![
                item("Recent runs", async || self.show("workflow runs", &[repo]).await),
                item("Runs in progress", async || self.show("workflow runs", &[repo, "--status", "in_progress"]).await),
                item("Queued runs", async || self.show("workflow runs", &[repo, "--status", "queued"]).await),
                item("Start a workflow (workflow_dispatch)", async || {
                    let workflow = self.required("Workflow file or ID", "").await?;
                    let branch = self.ask("Branch or tag", "main").await?;
                    let mut args = vec![repo.to_owned(), workflow, "--ref".into(), branch];
                    args.extend(self.ask_pairs("Input NAME=VALUE (empty: done)", "--input").await?);
                    self.apply("workflow dispatch", &args, Change::default()).await
                }),
                item("Cancel a run", async || on_run("workflow cancel", &[]).await),
                item("Re-run a run", async || on_run("workflow rerun", &[]).await),
                item("Re-run only failed jobs", async || on_run("workflow rerun", &["--failed"]).await),
            ])
        })
        .await
    }

    async fn audit(&self) -> Result<()> {
        let role = async |path: &str| {
            let roles = ["admin", "operator", "auditor", "viewer"];
            let role = roles[self.pick("Role", &roles).await?];
            let group = self.pick("For", &["A user", "A group"]).await? == 1;
            let (question, flag) = if group { ("OS group name", "--group") } else { ("OS user name", "--user") };
            self.apply(path, &[role, flag, &self.required(question, "").await?], Change::default()).await
        };
        self.menu("Audit trail and roles", async || {
            Ok(vec![
                item("Newest audit entries", async || self.show("audit list", &["--limit", "50"]).await),
                item("Verify the audit trail", async || self.show("audit verify", &NONE).await),
                item("Export the audit trail", async || self.show("audit export", &[self.required("File", "").await?]).await),
                item("Roles granted", async || self.show("access list", &NONE).await),
                item("Grant a role", async || role("access grant").await),
                item("Revoke a role", async || role("access revoke").await),
            ])
        })
        .await
    }

    async fn updates(&self) -> Result<()> {
        self.menu("Application updates", async || {
            Ok(vec![
                item("Check for a newer release", async || self.show("update check", &NONE).await),
                item("Preferences", async || self.show("update preferences", &NONE).await),
                item("Set the release channel and check interval", async || {
                    let now: Value = self.read("update preferences", &NONE).await?;
                    let channels = ["stable", "beta"];
                    let channel = channels[self.pick(&format!("Channel (now {})", now["channel"].as_str().unwrap_or_default()), &channels).await?];
                    let hours = self.required("Desktop check interval in hours", &now["hours"].to_string()).await?;
                    self.apply("update preferences set", &[channel, &hours], Change::default()).await
                }),
                item("Download and verify the CLI package", async || self.show("update download", &[self.required("Folder", "").await?]).await),
                item("Verify a downloaded file", async || self.show("update verify", &[self.required("File", "").await?]).await),
                item("Install the newest release", async || {
                    let note = "Downloads, verifies the signed release and installs it over this version.".into();
                    self.apply("update install", &NONE, Change { note, ask: "Install it?".into(), ..Change::default() }).await
                }),
            ])
        })
        .await
    }
}
