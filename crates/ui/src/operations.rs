//! Health and backup of the chosen computer.

use yew::prelude::*;

use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::overlay::*;
use crate::settings::*;
use crate::shared::*;
use crate::state::*;

fn gib(bytes: f64) -> String {
    format!("{:.1} GiB", bytes / 1024f64.powi(3))
}

fn long(text: impl Into<AttrValue>) -> Html {
    html! { <LongText>{ text.into() }</LongText> }
}

#[derive(Properties, PartialEq)]
struct SimpleTableProps {
    title: AttrValue,
    headers: Vec<&'static str>,
    rows: Vec<Vec<Html>>,
    #[prop_or_default]
    empty: AttrValue,
}

#[component]
fn SimpleTable(props: &SimpleTableProps) -> Html {
    if props.rows.is_empty() {
        return html! { <EmptyState title={props.empty.clone()} /> };
    }
    html! {
        <TableContainer title={props.title.clone()} label={props.title.clone()} size="sm" head={props.headers.iter().map(|text| head(*text)).collect::<Html>()}>
            { for props.rows.iter().enumerate().map(|(index, row)| html! { <tr key={index}>{ for row.iter().map(|cell| html! { <td>{ cell.clone() }</td> }) }</tr> }) }
        </TableContainer>
    }
}

#[derive(Properties, PartialEq)]
struct ProfileProps {
    profile: AttrValue,
}

#[component]
fn HealthPanel(props: &ProfileProps) -> Html {
    let op = use_operation();
    let health = use_d::<Option<Health>>();
    let url = use_d::<String>();
    let workspace = use_d::<String>();
    let checks = use_d::<Option<Vec<Check>>>();
    let checked = use_d::<Option<(String, String)>>(); // what the shown preflight was about
    let load = {
        let profile = props.profile.clone();
        move || {
            let asked = host_health(&profile);
            op.run("Reading health…", async move {
                health.set(asked.await?);
                Ok(())
            });
        }
    };
    {
        let load = load.clone();
        use_effect_with(props.profile.clone(), move |_| load());
    }
    {
        let profile = props.profile.clone();
        use_after_change(Callback::from(move |()| {
            let asked = host_health(&profile);
            go(async move {
                if let Ok(read) = asked.await {
                    health.set(read);
                }
            });
            if let Some((url, workspace)) = checked.get() {
                go(async move {
                    if let Ok(read) = preflight(&url, &workspace).await {
                        checks.set(Some(read));
                    }
                });
            }
        }));
    }
    let run_preflight = move |_| {
        op.run("Checking…", async move {
            let about = (url.get(), workspace.get());
            checks.set(Some(preflight(&about.0, &about.1).await?));
            checked.quiet(Some(about));
            Ok(())
        });
    };
    let facts = |health: Health| {
        let memory = &health.memory;
        let available = if memory.unavailable.is_empty() { format!("{} of {}", gib(memory.available_bytes), gib(memory.total_bytes)) } else { format!("Not available: {}", memory.unavailable) };
        html! {
            <>
                <div class="overview">
                    { part("Memory and processor", html! { <>
                    <dt>{ "Memory available" }</dt><dd>{ available }</dd>
                    <dt>{ "Load (1 minute)" }</dt><dd>{ if health.load_1m < 0.0 { "Not reported on this system".to_owned() } else { format!("{:.2} on {} CPUs", health.load_1m, health.cpus) } }</dd>
                    </> }) }
                    { part("Disk space", html! { <>{ for health.disks.iter().map(|disk| html! { <><dt>{ format!("Free at {}", disk.path) }</dt><dd>{ format!("{} of {}", gib(disk.free_bytes), gib(disk.total_bytes)) }</dd></> }) }</> }) }
                </div>
                if health.alerts.is_empty() {
                    { notice("success", "No alerts", if props.profile.is_empty() { "Choose an account to include GitHub state." } else { "GitHub state included." }) }
                } else {
                    { for health.alerts.iter().map(|alert| notice("warning", alert.name.clone(), alert.detail.clone())) }
                }
                <p class="helper">{ "To change several runners at once, select them in Runners." }</p>
            </>
        }
    };
    let rows = |checks: Vec<Check>| -> Vec<Vec<Html>> {
        checks.iter().map(|check| vec![long(check.name.clone()), tag(if check.ok { "green" } else { "red" }, if check.ok { "OK" } else { "Problem" }), long(check.detail.clone())]).collect()
    };
    html! {
        <section class="ops-panel" aria-labelledby="health-heading">
            <h2 id="health-heading" class="section-heading">{ if is_here() { "This computer".to_owned() } else { here() } }</h2>
            <Button size="sm" kind="tertiary" onclick={move |_| load()} disabled={op.is_busy()}>{ "Refresh" }</Button>
            { op.status() }
            { health.get().map(facts).unwrap_or_default() }
            if is_here() { <WhileClosed /> }
            <h3 class="section-heading">{ "Preflight" }</h3>
            <p>{ "Check disk space, the workspace mount, GitHub connectivity and dependencies before setting up a runner." }</p>
            <TextInput id="preflight-url" label="Repository or organization URL" placeholder="https://github.com/OWNER/REPO" value={url.get()} onchange={move |value| url.set(value)} />
            <TextInput id="preflight-workspace" label="Work folder (optional)" value={workspace.get()} onchange={move |value| workspace.set(value)} />
            <Button size="sm" kind="tertiary" disabled={url.get().is_empty() || op.is_busy()} onclick={run_preflight}>{ "Run preflight" }</Button>
            if let Some(checks) = checks.get() { <SimpleTable title="Preflight" headers={vec!["Check", "Result", "Detail"]} empty="Nothing to report." rows={rows(checks)} /> }
            <RunnerLibraries />
        </section>
    }
}

/// The app keeps watching this computer's runners from the menu bar or notification area.
#[component]
fn WhileClosed() -> Html {
    let op = use_operation();
    let value = use_d::<Option<Background>>();
    use_effect_with((), move |()| {
        op.run("Reading settings…", async move {
            value.set(Some(background().await?));
            Ok(())
        });
    });
    let save = move |next: Background| {
        op.run("Saving…", async move {
            set_background(&next).await?;
            value.set(Some(next));
            Ok(())
        });
    };
    html! {
        <>
            <h3 class="section-heading">{ "While the window is closed" }</h3>
            <p>{ "The app checks this computer’s runners every minute and shows their state in the menu bar or notification area. Other computers are not checked." }</p>
            if let Some(Background { notify, at_login }) = value.get() {
                <fieldset class="stack-tight">
                    <legend class="cds--label">{ "Background" }</legend>
                    <Checkbox id="background-notify" label="Notify me when a runner stops, or disk space or memory runs low" checked={notify} onchange={move |notify| save(Background { notify, at_login })} />
                    <Checkbox id="background-login" label="Start the app when I sign in" checked={at_login} helper="So that it can notify you. Runners start with the computer either way." onchange={move |at_login| save(Background { notify, at_login })} />
                </fieldset>
            }
            { op.status() }
        </>
    }
}

/// Lists the libraries runners still need, then installs them after consent.
#[component]
fn RunnerLibraries() -> Html {
    let op = use_operation();
    let missing = use_d::<Option<Vec<String>>>();
    let confirming = use_d::<bool>();
    let done = use_d::<String>();
    let check = move |_| {
        op.run("Checking runner libraries…", async move {
            done.quiet(String::new());
            missing.set(Some(runner_dependencies().await?));
            Ok(())
        });
    };
    let install = move |()| {
        confirming.set(false);
        op.run("Installing runner libraries…", async move {
            let said = install_runner_dependencies().await?;
            done.set(if said.is_empty() { "All runner libraries are present.".into() } else { said });
            missing.set(Some(runner_dependencies().await?));
            Ok(())
        });
    };
    let list = missing.get();
    let some_missing = list.as_ref().is_some_and(|list| !list.is_empty());
    html! {
        <>
            <h3 class="section-heading">{ "Runner libraries" }</h3>
            <p>{ format!("Setup installs the libraries a runner needs. Check {}, then install the missing ones from the system’s package sources without setting up a runner.", here()) }</p>
            <div class="button-row">
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={check}>{ "Check runner libraries" }</Button>
                <Button size="sm" disabled={!some_missing || op.is_busy()} onclick={move |_| confirming.set(true)}>{ "Install missing libraries…" }</Button>
            </div>
            if let Some(list) = &list {
                if some_missing {
                    <SimpleTable title="Missing runner libraries" headers={vec!["Package"]} rows={list.iter().map(|item| vec![long(item.clone())]).collect::<Vec<_>>()} />
                } else {
                    { notice("success", "All runner libraries are present", "macOS and Windows need none.") }
                }
            }
            if !done.get().is_empty() { <p role="status" class="feedback">{ done.get() }</p> }
            if let Some(list) = list.filter(|_| confirming.get()) {
                <Dialog size="sm" heading="Install runner libraries?" primary="Install" onclose={move |()| confirming.set(false)} onsubmit={install}>
                    <p>{ format!("Installs the packages that provide {} with apt-get from the package sources configured on {}. {} No runner changes.", list.join(", "), here(), authorizes()) }</p>
                </Dialog>
            }
            { op.status() }
        </>
    }
}

/// The rules of an encrypted backup: 14 to 1,024 bytes.
pub fn passphrase_valid(text: &str) -> bool {
    (14..=1024).contains(&text.len())
}

/// Saves or restores the runner journals, roles and saved folder permissions as an encrypted file; restoring fills in
/// only journals missing here.
#[component]
fn RunnerStateBackup() -> Html {
    let op = use_operation();
    let mode = use_d::<Option<bool>>(); // whether the open dialog restores
    let passphrase = use_d::<String>();
    let confirm = use_d::<String>();
    let saved = use_d::<String>();
    let report = use_d::<Option<RestoreReport>>();
    let close = move || {
        passphrase.quiet(String::new());
        confirm.quiet(String::new());
        mode.set(None);
    };
    let submit = move |restore: bool| {
        let secret = passphrase.get();
        close();
        saved.quiet(String::new());
        report.quiet(None);
        op.run(if restore { "Restoring runner state…" } else { "Saving runner state…" }, async move {
            let result = runner_state(&secret, restore).await?;
            if result.path.is_empty() {
                return Ok(());
            }
            if restore {
                report.set(result.report);
            } else {
                saved.set(format!("Saved an encrypted backup of {} runners to {}.", result.runners, result.path));
            }
            Ok(())
        });
    };
    let dialog = |restore: bool| {
        let (secret, again) = (passphrase.get(), confirm.get());
        let ready = if restore { secret.is_empty() || passphrase_valid(&secret) } else { passphrase_valid(&secret) && secret == again };
        html! {
            <Dialog size="sm" heading={format!("{}{}", if restore { "Restore runner state" } else { "Back up runner state" }, on_computer())} primary="Choose file" disabled={!ready} onclose={move |()| close()} onsubmit={move |()| submit(restore)}>
                <div class="stack">
                    <PasswordInput id="state-passphrase" label="Backup passphrase" first=true value={secret.clone()} onchange={move |value| passphrase.set(value)} autocomplete={if restore { "current-password" } else { "new-password" }}
                        helper={if restore { "Leave empty only for a version 1 backup, which was not encrypted." } else { "Use 14 to 1,024 UTF-8 bytes." }} />
                    if !restore {
                        <PasswordInput id="state-confirm" label="Confirm passphrase" autocomplete="new-password" value={again.clone()} onchange={move |value| confirm.set(value)}
                            invalid={if !again.is_empty() && again != secret { "Passphrases don’t match." } else { "" }} />
                    }
                </div>
            </Dialog>
        }
    };
    html! {
        <section class="ops-panel" aria-labelledby="backup-heading">
            <h2 id="backup-heading" class="section-heading">{ "Runner state backup" }</h2>
            <p>{ "Saves the runner journals, roles, the folder permissions setup replaced and the rights it added, encrypted with a passphrase. No registration credentials are included. Restoring brings back only journals that are missing here, for runners still installed, so removal can undo exactly what setup changed." }</p>
            <div class="button-row">
                <Button size="sm" kind="secondary" disabled={op.is_busy()} onclick={move |_| mode.set(Some(false))}>{ "Back up runner state" }</Button>
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={move |_| mode.set(Some(true))}>{ "Restore runner state" }</Button>
            </div>
            if !saved.get().is_empty() { <p role="status" class="feedback">{ saved.get() }</p> }
            if let Some(report) = report.get() {
                <SimpleTable title="Restore result" headers={vec!["Runner", "Result"]} empty="The backup holds no runners."
                    rows={report.restored.iter().map(|name| vec![long(name.clone()), long("Restored")])
                        .chain(report.skipped.iter().map(|(name, why)| vec![long(name.clone()), long(format!("Skipped: {}", plain(why)))])).collect::<Vec<_>>()} />
                <p role="status" class="feedback">{ format!("Roles: {}.{}", report.access_policy, if report.format == "ghrunner-state/1" { " This was a version 1 backup; make a new one." } else { "" }) }</p>
            }
            { mode.get().map(dialog).unwrap_or_default() }
            { op.status() }
        </section>
    }
}

#[derive(Properties, PartialEq)]
pub struct OperationsProps {
    pub profiles: Vec<Account>,
    pub profile: AttrValue,
}

#[component]
pub fn Operations(props: &OperationsProps) -> Html {
    let tab = use_d::<usize>();
    let account = props.profiles.iter().find(|item| props.profile == item.id);
    let profile = &props.profile;
    html! {
        <>
            <p class="helper">{ match account {
                Some(account) => format!("GitHub state and registration tokens use {}. Change it in the bar at the top.", account.label()),
                None => "No GitHub account is chosen: local operations work, and GitHub state is unavailable.".into(),
            } }</p>
            <Tabs label="Operations" titles={vec!["Health".into(), "Adopt a runner".into(), "Backup".into()]} selected={tab.get()} onchange={move |index| tab.set(index)}
                panels={vec![html! { <HealthPanel profile={profile.clone()} /> }, html! { <AdoptRunner profile={profile.clone()} /> }, html! { <RunnerStateBackup /> }]} />
        </>
    }
}
