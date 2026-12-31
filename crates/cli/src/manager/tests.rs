use super::*;
use crate::runner::default_workspace;
use ghrunner_core::githubapi;
use ghrunner_core::runners::{RESTRICTED, Request, STANDARD, Status, Target};

const REVIEW: &str = r#"{"supported":true,"review":[{"title":"Runner","detail":"r1"}]}"#;
const BUSY: &str = r#"{"supported":true,"review":[{"title":"Running job","detail":"A job is running now","risk":"Applying cancels the job unless you wait; applying now needs --force"}]}"#;
const LISTED: &str = r#"[{"record":{"request":{"name":"r1","user":"ghr-r1"}}},{"record":{"request":{"name":"r2","user":"ghr-r1"}}}]"#;
const SETTINGS: &str = r#"{"current":{},"new":{}}"#;

type Calls = Arc<Mutex<Vec<(String, String)>>>;

/// A manager that reads answers and whose commands reply runs; it records them.
fn fake(answers: &[&str], reply: impl Fn(&str) -> Result<String> + 'static) -> (Manager, Calls, Buffer) {
    let input = answers.iter().map(|a| format!("{a}\n")).collect::<String>().into_bytes();
    let (out, calls) = (Buffer::default(), Calls::default());
    let ran = calls.clone();
    let execute: Execute = Box::new(move |args, input, _| {
        let line = args.join(" ");
        ran.lock().unwrap().push((line.clone(), String::from_utf8(input.expect("a test has no terminal")).unwrap()));
        let answer = reply(&line).map(String::into_bytes);
        Box::pin(async move { answer })
    });
    (Manager::new(Arc::new(Io::new(Some(input), out.clone(), std::io::sink())), execute), calls, out)
}

fn always(command: &'static str, reply: &'static str) -> impl Fn(&str) -> Result<String> {
    move |line| if line.starts_with(command) { Ok(reply.into()) } else { Err(anyhow!("unexpected command: {line}")) }
}

fn ran(calls: &Calls) -> Vec<String> {
    calls.lock().unwrap().iter().map(|(line, _)| line.clone()).collect()
}

fn text(out: &Buffer) -> String {
    String::from_utf8(out.take()).unwrap()
}

fn with_account(m: Manager) -> Manager {
    m.account.replace(("acc1".into(), "octo".into()));
    m
}

fn target(scope: &str, name: &str) -> Target {
    Target { host: "github.com".into(), scope: scope.into(), name: name.into() }
}

fn registered(scope: &str, name: &str) -> Status {
    let request = Request { name: "r1".into(), target: target(scope, name), ..Request::default() };
    let mut status = Status::default();
    (status.record.request, status.record.registered) = (request, true);
    status
}

#[tokio::test]
async fn a_token_is_asked_for_after_the_review() {
    let answers = ["https://github.com/acme/app", "r1", "", "", "", "", "1", "", "1", "", "1", "3", "npmjs.org, *.a.b", "y", "TOKEN123"];
    let (m, calls, out) = fake(&answers, always("runner add", REVIEW));
    m.add_runner("").await.unwrap();
    let command = "runner add --url https://github.com/acme/app --name r1 --labels r1 --profile restricted --outbound sites:npmjs.org,*.a.b --registration-token-stdin";
    let want = [(format!("{command} --dry-run"), String::new()), (format!("{command} --yes"), "TOKEN123\n".into())];
    assert_eq!(*calls.lock().unwrap(), want);
    let said = text(&out);
    assert!(!said.contains("TOKEN123"));
    assert!(said.contains(&format!("Work folder: {}", runners::default_workspace("r1"))) && !said.contains("Work folder (empty"), "{said}");
}

#[tokio::test]
async fn the_work_folder_is_asked_for_outside_the_defaults() {
    let answers = ["https://github.com/acme/app", "r1", "", "", "", "", "2", "2", "ci", "2", "/srv/ci-work", "", "1", "1", "n"];
    let (m, calls, out) = fake(&answers, |line| Ok(if line == "runner list" { LISTED } else { REVIEW }.into()));
    m.add_runner("").await.unwrap();
    let ran = ran(&calls);
    assert!(ran.len() == 2 && ran[1].contains("--existing-user ci --profile standard --workspace /srv/ci-work"), "{ran:?}");
    let said = text(&out);
    assert!(said.contains("Work folder (empty") && said.contains("ghr-r1 (runs r1, r2)"), "{said}");
}

#[tokio::test]
async fn a_runner_moves_to_a_user_that_runs_others() {
    let (m, calls, _) = fake(&["1", "1", "y"], |line| Ok(if line == "runner list" { LISTED } else { REVIEW }.into()));
    m.change_user(&Request { name: "web".into(), user: "ghr-web".into(), ..Request::default() }).await.unwrap();
    assert_eq!(ran(&calls), ["runner list", "runner change-user web ghr-r1 --dry-run", "runner change-user web ghr-r1 --yes"]);
}

#[tokio::test]
async fn the_settings_of_a_runner_and_of_a_user_change_later() {
    let web = Request { name: "web".into(), user: "ci".into(), target: runners::parse_target("https://github.com/acme/app").unwrap(), ..Request::default() };
    // Labels, URL, ephemeral, updates, work folder, boot, profile, Docker, outbound, folders, variables, limits.
    let limits: &[&str] = if cfg!(target_os = "linux") { &["", ""] } else { &[] };
    let answers = [&["https://github.com/acme/other", "", "y", "", "/srv/w", "", "y", "3", "1", "", ""], limits, &["y", "TOKEN123"]].concat();
    let (m, calls, _) = fake(&answers, always("", REVIEW));
    m.reconfigure(&web).await.unwrap();
    let flags = "runner reconfigure web --url https://github.com/acme/other --ephemeral=true --workspace /srv/w --profile standard --docker-rootful --registration-token-stdin";
    assert_eq!(ran(&calls), [format!("{flags} --dry-run"), flags.into()]);
    assert_eq!(calls.lock().unwrap()[1].1, "TOKEN123\n");

    let (m, calls, _) = fake(&["n", "2", "1", "y"], always("", REVIEW));
    m.edit_user(&Request { profile: STANDARD.into(), docker: true, docker_rootful: true, ..web }).await.unwrap();
    let flags = "runner edit-user ci --profile restricted --docker --docker-rootful=false";
    assert_eq!(ran(&calls), [format!("{flags} --dry-run"), format!("{flags} --yes")]);
}

#[test]
fn who_gets_the_default_work_folder() {
    let cases = [(true, RESTRICTED, "", true), (true, "", "", true), (false, RESTRICTED, "", false), (true, STANDARD, "", false), (true, "sandbox", "", false), (true, RESTRICTED, "../etc", false)];
    for (new, profile, folder, default) in cases {
        let note = default_workspace(new, profile, folder, "r1");
        assert_eq!(note.is_some_and(|n| n.contains(&runners::default_workspace("r1"))), default, "{new} {profile} {folder}");
    }
}

#[tokio::test]
async fn declining_changes_nothing() {
    let (m, calls, out) = fake(&["n"], always("runner stop", REVIEW));
    m.apply("runner stop", &["r1"], Change { can_skip: true, ..Change::default() }).await.unwrap();
    assert_eq!(ran(&calls), ["runner stop r1 --dry-run"]);
    assert!(text(&out).contains("Nothing was changed"));
}

#[tokio::test]
async fn a_running_job_is_cancelled_only_with_consent() {
    let (m, calls, _) = fake(&["", "y", "y"], always("runner remove", BUSY));
    with_account(m).remove(&registered("repo", "acme/app")).await.unwrap();
    assert_eq!(ran(&calls).last().unwrap(), "runner remove --account acc1 r1 --unregister --force --yes");

    let (m, calls, _) = fake(&["n", "n"], always("runner remove", BUSY));
    with_account(m).remove(&registered("repo", "acme/app")).await.unwrap();
    assert_eq!(ran(&calls).len(), 1);
}

#[tokio::test]
async fn unregistering_without_an_account_takes_a_removal_token() {
    let (m, calls, out) = fake(&["y", "y", "RM-TOKEN"], always("runner remove", REVIEW));
    m.remove(&registered("org", "acme")).await.unwrap();
    assert_eq!(*calls.lock().unwrap().last().unwrap(), ("runner remove r1 --unregister --removal-token-stdin --yes".into(), "RM-TOKEN\n".into()));
    let said = text(&out);
    assert!(!said.contains("RM-TOKEN") && said.contains("https://github.com/organizations/acme/settings/actions/runners (Remove"), "{said}");
}

#[tokio::test]
async fn deleting_on_github_names_what_goes() {
    let runner = githubapi::Runner { id: 42, name: "r1".into(), status: "online".into(), ..Default::default() };
    let (m, calls, out) = fake(&["6", "y"], always("runner delete-remote", r#"{"command":"ghrunner runner delete-remote","arguments":[],"options":{},"result":"dry run"}"#));
    with_account(m).remote_runner("repo", "acme/app", &runner).await.unwrap();
    assert!(text(&out).contains("Deletes r1 (runner ID 42) from repository acme/app on GitHub"));
    assert_eq!(ran(&calls).last().unwrap(), "runner delete-remote --account acc1 repo acme/app 42");

    // Saying no stays in the runner's menu.
    let (m, calls, out) = fake(&["6", "n", "b"], always("runner delete-remote", REVIEW));
    m.remote_runner("repo", "acme/app", &runner).await.unwrap();
    assert!(ran(&calls).len() == 1 && text(&out).matches("== GitHub runner").count() == 2);
}

#[tokio::test]
async fn menus_search_go_back_and_end() {
    let items = || [item("Runners on this computer", async || Ok(())), item("Accounts", async || Ok(())), item("Operations", async || Ok(())).why("not here")];
    let (m, _, _) = fake(&["/acc", "1"], always("", ""));
    assert_eq!(m.choose("Home", &items(), &mut String::new()).await.unwrap(), 1);
    let (m, _, out) = fake(&["3", "9", "0", "b"], always("", ""));
    let left = m.choose("Home", &items(), &mut String::new()).await.unwrap_err();
    let said = text(&out);
    assert!(nav(&left) == Some(Nav::Back) && said.contains("Unavailable: not here") && said.matches("No such number").count() == 2, "{said}");
    let (m, _, _) = fake(&[], always("", ""));
    assert_eq!(nav(&m.choose("Home", &items(), &mut String::new()).await.unwrap_err()), Some(Nav::Quit));

    // :b goes back one step, :c leaves the task.
    let (m, _, _) = fake(&["https://github.com/acme/app", ":b", "https://github.com/acme/other", ":c"], always("", ""));
    assert_eq!(nav(&m.add_runner("").await.unwrap_err()), Some(Nav::Cancel));
    // Back from the first question leaves too, also when a target was given.
    for url in ["", "https://github.com/acme/app"] {
        let (m, _, _) = fake(&[":b"], always("", ""));
        assert_eq!(nav(&m.add_runner(url).await.unwrap_err()), Some(Nav::Cancel));
    }
}

#[tokio::test]
async fn a_terminal_is_needed() {
    let io = Arc::new(Io::new(Some(vec![]), std::io::sink(), std::io::sink()));
    let error = tree::run(&command(), &["manager".into()], &io, &CancellationToken::new()).await.unwrap_err();
    assert!(code_of(&error) == 2 && error.to_string().contains("interactive terminal"), "{error}");
}

/// Every command can be reached from the manager or is left out on purpose;
/// docs/runner-capabilities.md has the same table for people.
#[test]
fn every_command_is_in_the_manager() {
    const LEFT_OUT: [&str; 7] = ["completion bash", "completion fish", "completion powershell", "completion zsh", "help", "manager", "setup"];
    fn walk(cmd: &Cmd, path: &str, menus: &str) {
        for sub in cmd.commands.iter().filter(|c| !c.hidden) {
            let path = format!("{path} {}", sub.name()).trim_start().to_owned();
            assert!(sub.action.is_none() || LEFT_OUT.contains(&path.as_str()) || menus.contains(&format!("\"{path}\"")), "{path} is not in the manager");
            walk(sub, &path, menus);
        }
    }
    let targets = r#""repos" "orgs""#; // named by choose_target's callers
    walk(&command(), "", &format!("{}{targets}", include_str!("menus.rs")));
}

/// Refuses while a job runs, unless line has one of the flags.
fn refuses(but: &'static [&str]) -> impl Fn(&str) -> Result<String> {
    move |line| if but.iter().any(|flag| line.contains(flag)) { Ok(SETTINGS.into()) } else { Err(anyhow!("r1 is running a job; wait for it, or force it")) }
}

#[tokio::test]
async fn a_refusal_for_a_running_job_offers_what_helps() {
    for (answers, but, last) in [
        (&["y", "n", "y"][..], &["--dry-run", "--force"][..], "runner reconfigure r1 --labels x --force"),
        (&["y", "y"], &["--dry-run", "--wait"], "runner reconfigure r1 --labels x --wait"),
        (&["y", "n", "n"], &["--dry-run"], "runner reconfigure r1 --labels x"),
    ] {
        let (m, calls, _) = fake(answers, refuses(but));
        m.apply("runner reconfigure", &["r1", "--labels", "x"], Change { can_skip: true, ..Change::default() }).await.unwrap();
        assert_eq!(ran(&calls).last().unwrap(), last);
    }
}

#[tokio::test]
async fn a_failed_removal_offers_to_go_on() {
    let reply = |line: &str| {
        let fine = line.ends_with("--dry-run") || line.ends_with("--force");
        if fine { Ok(REVIEW.into()) } else { Err(crate::stopped(anyhow!("folder access: setfacl failed"), "")) }
    };
    let (m, calls, _) = fake(&["n", "y", "y"], reply);
    m.remove(&registered("repo", "acme/app")).await.unwrap();
    assert_eq!(ran(&calls), ["runner remove r1 --dry-run", "runner remove r1 --yes", "runner remove r1 --yes --force"]);
}

#[tokio::test]
async fn a_runner_with_a_damaged_record_can_be_removed() {
    let (m, calls, _) = fake(&["y"], always("runner remove", REVIEW));
    let mut damaged = Status { problem: "damaged".into(), ..Status::default() };
    damaged.record.request.name = "r1".into();
    m.remove(&damaged).await.unwrap();
    assert_eq!(ran(&calls).last().unwrap(), "runner remove r1 --force --yes");
}

#[tokio::test]
async fn a_rename_takes_both_tokens() {
    let (m, calls, out) = fake(&["y", "REG-TOKEN", "RM-TOKEN"], always("runner rename", REVIEW));
    let change = m.with_tokens(&target("org", "acme"), true, true, Change { can_skip: true, ..Change::default() });
    m.apply("runner rename", &["r1", "web"], change).await.unwrap();
    assert_eq!(*calls.lock().unwrap().last().unwrap(), ("runner rename r1 web --yes --tokens-stdin".into(), "REG-TOKEN\nRM-TOKEN\n".into()));
    assert!(!text(&out).contains("-TOKEN"));
}

/// Go left the old line out here when a list became empty.
#[test]
fn a_review_shows_settings_that_go() {
    let (m, _, out) = fake(&[], always("", ""));
    m.render(br#"{"current":{"labels":["gpu"],"user":"ci"},"new":{"user":"ci"}}"#);
    assert_eq!(text(&out), "  labels: [\"gpu\"] → null\n");
}

/// Opens every menu and entry that asks nothing, so none is wired wrongly.
#[tokio::test]
async fn the_menus_open() {
    let reply = |line: &str| {
        Ok(match line {
            _ if line.starts_with("account list") => r#"[{"id":"a1","login":"octo","method":"pat","default":true}]"#.into(),
            _ if line.starts_with("runner list") => serde_json::to_string(&[registered("repo", "acme/app")]).unwrap(),
            _ => "{}".into(),
        })
    };
    let (m, calls, out) = fake(&["1", "3", "1", "b", "b", "4", "1", "3", "b", "b", "5", "1", "10", "1", "/tmp", "b", "q"], reply);
    assert_eq!(nav(&m.home().await.unwrap_err()), Some(Nav::Quit));
    let said = text(&out);
    for title in ["== Runner r1 · account octo ==", "== Account octo", "== Operations", "repo acme/app · setup unfinished · not at boot"] {
        assert!(said.contains(title), "{title}\n{said}");
    }
    for command in ["runner list --account a1 --github", "account verify --account a1", "monitor --account a1 --github", "runner package download --account a1 /tmp"] {
        assert!(ran(&calls).iter().any(|c| c == command), "{command}: {:?}", ran(&calls));
    }
}
