//! Health and backup of the chosen computer.

use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::computers::{Names, name_of_stored, stored_computers};
use crate::overlay::*;
use crate::settings::*;
use crate::shared::*;
use crate::state::*;

pub fn long(text: impl Into<AttrValue>) -> Html {
    html! { <LongText>{ text.into() }</LongText> }
}

#[derive(Properties, PartialEq)]
pub struct SimpleTableProps {
    pub title: AttrValue,
    pub headers: Vec<&'static str>,
    pub rows: Vec<Vec<Html>>,
    #[prop_or_default]
    pub empty: AttrValue,
}

#[component]
pub fn SimpleTable(props: &SimpleTableProps) -> Html {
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
            op.run(t("Reading health…"), async move {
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
        op.run(t("Checking…"), async move {
            let about = (url.get(), workspace.get());
            checks.set(Some(preflight(&about.0, &about.1).await?));
            checked.quiet(Some(about));
            Ok(())
        });
    };
    let facts = |health: Health| {
        let memory = &health.memory;
        let available = if memory.unavailable.is_empty() { tr!("{0} of {1}", gib(memory.available_bytes), gib(memory.total_bytes)) } else { tr!("Not available: {0}", memory.unavailable) };
        html! {
            <>
                <div class="overview">
                    { part(t("Memory and processor"), html! { <>
                    <dt>{ t("Memory available") }</dt><dd>{ available }</dd>
                    <dt>{ t("Load (1 minute)") }</dt><dd>{ if health.load_1m < 0.0 { t("Not reported on this system").to_owned() } else { tr!("{0} on {1} CPUs", format!("{:.2}", health.load_1m), health.cpus) } }</dd>
                    </> }) }
                    { part(t("Disk space"), html! { <>{ for health.disks.iter().map(|disk| html! { <><dt>{ tr!("Free at {0}", disk.path) }</dt><dd>{ tr!("{0} of {1}", gib(disk.free_bytes), gib(disk.total_bytes)) }</dd></> }) }</> }) }
                </div>
                if health.alerts.is_empty() {
                    { notice("success", t("No alerts"), if props.profile.is_empty() { t("Choose an account to include GitHub state.") } else { t("GitHub state included.") }) }
                } else {
                    { for health.alerts.iter().map(|alert| notice("warning", alert.name.clone(), alert.detail.clone())) }
                }
                <p class="helper">{ t("To change several runners at once, select them in Runners.") }</p>
            </>
        }
    };
    let rows = |checks: Vec<Check>| -> Vec<Vec<Html>> {
        checks.iter().map(|check| vec![long(check.name.clone()), tag(if check.ok { "green" } else { "red" }, if check.ok { "OK" } else { t("Problem") }), long(check.detail.clone())]).collect()
    };
    html! {
        <section class="ops-panel" aria-labelledby="health-heading">
            <h2 id="health-heading" class="section-heading">{ if is_here() { t("This computer").to_owned() } else { here() } }</h2>
            <Button size="sm" kind="tertiary" onclick={move |_| load()} disabled={op.is_busy()}>{ t("Refresh") }</Button>
            { op.status() }
            { health.get().map(facts).unwrap_or_default() }
            if is_here() { <WhileClosed /><AlertsElsewhere /> }
            <h3 class="section-heading">{ t("Preflight") }</h3>
            <p>{ t("Check disk space, the workspace mount, GitHub connectivity and dependencies before setting up a runner.") }</p>
            <TextInput id="preflight-url" label={t("Repository or organization URL")} placeholder="https://github.com/OWNER/REPO" value={url.get()} onchange={move |value| url.set(value)} />
            <FolderInput id="preflight-workspace" label={t("Work folder (optional)")} value={workspace.get()} onchange={move |value| workspace.set(value)} />
            <Button size="sm" kind="tertiary" disabled={url.get().is_empty() || op.is_busy()} onclick={run_preflight}>{ t("Run preflight") }</Button>
            if let Some(checks) = checks.get() { <SimpleTable title={t("Preflight")} headers={vec![t("Check"), t("Result"), t("Detail")]} empty={t("Nothing to report.")} rows={rows(checks)} /> }
            <RunnerLibraries />
        </section>
    }
}

/// The app keeps watching this computer's runners from the menu bar or notification area.
#[component]
fn WhileClosed() -> Html {
    let op = use_operation();
    let value = use_d::<Option<Background>>();
    let watched = use_d::<Names>();
    let computers = stored_computers();
    use_effect_with((), move |()| {
        op.run(t("Reading settings…"), async move {
            watched.set(watched_computers().await?);
            value.set(Some(background().await?));
            Ok(())
        });
    });
    let watch = move |address: String, on: bool| {
        op.run(t("Saving…"), async move {
            let mut next = watched.get();
            if on { next.insert(address.clone(), name_of_stored(&address)) } else { next.remove(&address) };
            watch_computers(&next).await?;
            watched.set(next);
            Ok(())
        });
    };
    let save = move |next: Background| {
        op.run(t("Saving…"), async move {
            set_background(&next).await?;
            value.set(Some(next));
            Ok(())
        });
    };
    html! {
        <>
            <h3 class="section-heading">{ t("While the window is closed") }</h3>
            <p>{ t("The app checks this computer’s runners every minute and shows their state in the menu bar or notification area. Other computers you choose below are asked over SSH every five minutes.") }</p>
            if let Some(Background { notify, at_login }) = value.get() {
                <fieldset class="stack-tight">
                    <legend class="cds--label">{ t("Background") }</legend>
                    <Checkbox id="background-notify" label={t("Notify me when a runner stops, or disk space or memory runs low")} checked={notify} onchange={move |notify| save(Background { notify, at_login })} />
                    { for computers.into_iter().enumerate().map(|(index, address)| {
                        let label = tr!("Also watch {0}", name_of_stored(&address));
                        let on = watched.get().contains_key(&address);
                        html! { <Checkbox key={index} id={format!("watch-{index}")} {label} checked={on} onchange={move |on| watch(address.clone(), on)} /> }
                    }) }
                    <Checkbox id="background-login" label={t("Start the app when I sign in")} checked={at_login} helper={t("So that it can notify you. Runners start with the computer either way.")} onchange={move |at_login| save(Background { notify, at_login })} />
                </fieldset>
            }
            { op.status() }
        </>
    }
}

/// The channels problems go to besides this computer's notifications.
#[component]
fn AlertsElsewhere() -> Html {
    let op = use_operation();
    let saved = use_d::<Option<AlertChannels>>();
    let url = use_d::<String>();
    let mail = use_d::<Mail>();
    let port = use_s(|| "587".to_owned());
    let told = use_d::<String>();
    let show = move |channels: AlertChannels| {
        if let Some(now) = &channels.mail {
            port.quiet(now.port.to_string());
            mail.quiet(now.clone());
        }
        url.quiet(String::new());
        saved.set(Some(channels));
    };
    use_effect_with((), move |()| {
        op.run(t("Reading settings…"), async move {
            show(alert_channels().await?);
            Ok(())
        });
    });
    let save = move |done: &'static str, work: Call<AlertChannels>| {
        told.quiet(String::new());
        op.run(t("Saving…"), async move {
            show(work.await?);
            told.set(done.into());
            Ok(())
        });
    };
    let test = move |_| {
        told.quiet(String::new());
        op.run(t("Sending a test message…"), async move {
            test_alerts().await?;
            told.set(t("Test message sent.").into());
            Ok(())
        });
    };
    let set = move |change: fn(&mut Mail, String)| move |text: String| mail.change(|mail| change(mail, text));
    let now = mail.get();
    let number = port.get().parse::<u16>().ok().filter(|port| *port > 0);
    let (webhook, has_mail) = saved.get().map(|channels| (channels.webhook, channels.mail.is_some())).unwrap_or_default();
    let ready = !now.server.is_empty() && !now.from.is_empty() && !now.to.is_empty() && number.is_some() && !op.is_busy();
    let submit = move |_| save(t("Mail settings saved."), save_mail(Some(&Mail { port: number.unwrap_or_default(), ..mail.get() })));
    html! {
        <>
            <h3 class="section-heading">{ t("Alerts elsewhere") }</h3>
            <p>{ t("The same problems, sent to a chat or a mailbox while this app runs, also with its window closed. Messages name the computer, the runner and the problem. The settings stay in the operating system vault.") }</p>
            <Accordion title={if webhook.is_empty() { t("Webhook: off").into() } else { tr!("Webhook: {0}", webhook) }}>
                <div class="stack-tight">
                    <PasswordInput id="alert-webhook" label={t("Webhook address")} value={url.get()} helper={t("From Slack, Microsoft Teams, Discord or any service that takes a JSON message. It is not shown again.")} onchange={move |text| url.set(text)} />
                    <div class="toolbar">
                        <Button size="sm" kind="tertiary" disabled={url.get().trim().is_empty() || op.is_busy()} onclick={move |_| save(t("Webhook saved."), save_webhook(&url.get()))}>{ t("Save webhook") }</Button>
                        if !webhook.is_empty() { <Button size="sm" kind="danger--ghost" disabled={op.is_busy()} onclick={move |_| save(t("Webhook removed."), save_webhook(""))}>{ t("Remove webhook") }</Button> }
                    </div>
                </div>
            </Accordion>
            <Accordion title={if has_mail { format!("E-mail: {}", saved.get().and_then(|channels| channels.mail).unwrap_or_default().to) } else { "E-mail: off".into() }}>
                <div class="stack-tight">
                    <div class="fields">
                        <div class="field"><TextInput id="mail-server" label={t("Mail server")} placeholder="smtp.example.com" value={now.server.clone()} onchange={set(|mail, text| mail.server = text)} /></div>
                        <div class="field"><TextInput id="mail-port" label={t("Port")} mode="numeric" value={port.get()} helper={t("465, or 587 with STARTTLS. Always encrypted.")} invalid={if number.is_none() { t("Enter a port from 1 to 65535.") } else { "" }} onchange={move |text| port.set(text)} /></div>
                        <div class="field"><TextInput id="mail-user" label={t("User name (optional)")} value={now.user.clone()} onchange={set(|mail, text| mail.user = text)} /></div>
                        <div class="field"><PasswordInput id="mail-password" label={t("Password (optional)")} value={now.password.clone()} helper={if has_mail { t("Leave empty to keep the saved one.") } else { t("Use an app password where your provider has them.") }} onchange={set(|mail, text| mail.password = text)} /></div>
                        <div class="field"><TextInput id="mail-from" label={t("From")} placeholder="runners@example.com" value={now.from.clone()} onchange={set(|mail, text| mail.from = text)} /></div>
                        <div class="field"><TextInput id="mail-to" label={t("To")} placeholder="me@example.com" value={now.to.clone()} onchange={set(|mail, text| mail.to = text)} /></div>
                    </div>
                    <div class="toolbar">
                        <Button size="sm" kind="tertiary" disabled={!ready} onclick={submit}>{ t("Save mail settings") }</Button>
                        if has_mail { <Button size="sm" kind="danger--ghost" disabled={op.is_busy()} onclick={move |_| { mail.quiet(Mail::default()); save(t("Mail settings removed."), save_mail(None)); }}>{ t("Remove mail settings") }</Button> }
                    </div>
                </div>
            </Accordion>
            if !webhook.is_empty() || has_mail { <div><Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={test}>{ t("Send a test message") }</Button></div> }
            <span role="status">{ told.get() }</span>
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
        op.run(t("Checking runner libraries…"), async move {
            done.quiet(String::new());
            missing.set(Some(runner_dependencies().await?));
            Ok(())
        });
    };
    let install = move |()| {
        confirming.set(false);
        op.run(t("Installing runner libraries…"), async move {
            let said = install_runner_dependencies().await?;
            done.set(if said.is_empty() { t("All runner libraries are present.").into() } else { said });
            missing.set(Some(runner_dependencies().await?));
            Ok(())
        });
    };
    let list = missing.get();
    let some_missing = list.as_ref().is_some_and(|list| !list.is_empty());
    html! {
        <>
            <h3 class="section-heading">{ t("Runner libraries") }</h3>
            <p>{ tr!("Setup installs the libraries a runner needs. Check {0}, then install the missing ones from the system’s package sources without setting up a runner.", here()) }</p>
            <div class="button-row">
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={check}>{ t("Check runner libraries") }</Button>
                <Button size="sm" disabled={!some_missing || op.is_busy()} onclick={move |_| confirming.set(true)}>{ t("Install missing libraries…") }</Button>
            </div>
            if let Some(list) = &list {
                if some_missing {
                    <SimpleTable title={t("Missing runner libraries")} headers={vec![t("Package")]} rows={list.iter().map(|item| vec![long(item.clone())]).collect::<Vec<_>>()} />
                } else {
                    { notice("success", t("All runner libraries are present"), t("macOS and Windows need none.")) }
                }
            }
            if !done.get().is_empty() { <p role="status" class="feedback">{ done.get() }</p> }
            if let Some(list) = list.filter(|_| confirming.get()) {
                <Dialog size="sm" heading={t("Install runner libraries?")} primary={t("Install")} onclose={move |()| confirming.set(false)} onsubmit={install}>
                    <p>{ tr!("Installs the packages that provide {0} with apt-get from the package sources configured on {1}. {2} No runner changes.", list.join(", "), here(), authorizes()) }</p>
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
        op.run(if restore { t("Restoring runner state…") } else { t("Saving runner state…") }, async move {
            let result = runner_state(&secret, restore).await?;
            if result.path.is_empty() {
                return Ok(());
            }
            if restore {
                report.set(result.report);
            } else {
                saved.set(tr!("Saved an encrypted backup of {0} runners to {1}.", result.runners, result.path));
            }
            Ok(())
        });
    };
    let dialog = |restore: bool| {
        let (secret, again) = (passphrase.get(), confirm.get());
        let ready = if restore { secret.is_empty() || passphrase_valid(&secret) } else { passphrase_valid(&secret) && secret == again };
        html! {
            <Dialog size="sm" heading={format!("{}{}", if restore { t("Restore runner state") } else { t("Back up runner state") }, on_computer())} primary={t("Choose file")} disabled={!ready} onclose={move |()| close()} onsubmit={move |()| submit(restore)}>
                <div class="stack">
                    <PasswordInput id="state-passphrase" label={t("Backup passphrase")} first=true value={secret.clone()} onchange={move |value| passphrase.set(value)} autocomplete={if restore { "current-password" } else { "new-password" }}
                        helper={if restore { t("Leave empty only for a version 1 backup, which was not encrypted.") } else { t("Use 14 to 1,024 UTF-8 bytes.") }} />
                    if !restore {
                        <PasswordInput id="state-confirm" label={t("Confirm passphrase")} autocomplete="new-password" value={again.clone()} onchange={move |value| confirm.set(value)}
                            invalid={if !again.is_empty() && again != secret { t("Passphrases don’t match.") } else { "" }} />
                    }
                </div>
            </Dialog>
        }
    };
    html! {
        <section class="ops-panel" aria-labelledby="backup-heading">
            <h2 id="backup-heading" class="section-heading">{ t("Runner state backup") }</h2>
            <p>{ t("Saves the runner journals, roles, the folder permissions setup replaced and the rights it added, encrypted with a passphrase. No registration credentials are included. Restoring brings back only journals that are missing here, for runners still installed, so removal can undo exactly what setup changed.") }</p>
            <div class="button-row">
                <Button size="sm" kind="secondary" disabled={op.is_busy()} onclick={move |_| mode.set(Some(false))}>{ t("Back up runner state") }</Button>
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={move |_| mode.set(Some(true))}>{ t("Restore runner state") }</Button>
            </div>
            if !saved.get().is_empty() { <p role="status" class="feedback">{ saved.get() }</p> }
            if let Some(report) = report.get() {
                <SimpleTable title={t("Restore result")} headers={vec![t("Runner"), t("Result")]} empty={t("The backup holds no runners.")}
                    rows={report.restored.iter().map(|name| vec![long(name.clone()), long(t("Restored"))])
                        .chain(report.skipped.iter().map(|(name, why)| vec![long(name.clone()), long(tr!("Skipped: {0}", plain(why)))])).collect::<Vec<_>>()} />
                <p role="status" class="feedback">{ tr!("Roles: {0}.{1}", report.access_policy, if report.format == "ghrunner-state/1" { t(" This was a version 1 backup; make a new one.") } else { "" }) }</p>
            }
            { mode.get().map(dialog).unwrap_or_default() }
            { op.status() }
            <ScheduledBackup />
        </section>
    }
}

#[component]
fn ScheduledBackup() -> Html {
    let op = use_operation();
    let now = use_d::<BackupSchedule>();
    let folder = use_d::<String>();
    let days = use_s(|| "1".to_owned());
    let keep = use_s(|| "14".to_owned());
    let passphrase = use_d::<String>();
    let show = move |found: BackupSchedule| {
        if found.days > 0 {
            folder.quiet(found.folder.clone());
            days.quiet(found.days.to_string());
            keep.quiet(found.keep.to_string());
        }
        passphrase.quiet(String::new());
        now.set(found);
    };
    use_live((), move |(), live| {
        go(async move {
            // An older version on another computer has no schedule.
            if let Ok(found) = backup_schedule().await
                && live.on()
            {
                show(found);
            }
        });
    });
    let on = now.get().days > 0;
    let number = |text: String, most: i64| text.trim().parse::<i64>().ok().filter(|n| (1..=most).contains(n));
    let (every, kept, secret) = (number(days.get(), 365), number(keep.get(), 100), passphrase.get());
    let ready = every.is_some() && kept.is_some() && !folder.get().trim().is_empty() && if secret.is_empty() { on } else { passphrase_valid(&secret) };
    let save = move |end: bool| {
        let want = if end { BackupSchedule::default() } else { BackupSchedule { folder: folder.get().trim().into(), days: every.unwrap_or(1), keep: kept.unwrap_or(1), ..BackupSchedule::default() } };
        let asked = schedule_backup(&want, &passphrase.get());
        op.run(if end { t("Ending the schedule…") } else { t("Making the first backup…") }, async move {
            show(asked.await?);
            Ok(())
        });
    };
    html! {
        <section class="overview-part" aria-label={t("Scheduled backup")}>
            <h3 class="section-heading">{ t("Scheduled backup") }</h3>
            <p>{ t("Backs up by itself, also when nobody is signed in. The passphrase stays on this computer in a file only administrators can read: keep a copy of it elsewhere, because nobody can open the backups without it.") }</p>
            if on {
                <p role="status">{ tr!("Every {0} to {1}, keeping {2}. {3}", if now.get().days == 1 { t("day").into() } else { tr!("{0} days", now.get().days) }, now.get().folder, now.get().keep, if now.get().last.is_empty() { String::new() } else { tr!("Last tried {0}.", date_time(&now.get().last)) }) }</p>
                <ErrorNotice error={now.get().error} />
            }
            <FolderInput id="backup-folder" label={t("Folder")} value={folder.get()} onchange={move |value| folder.set(value)} helper={t("An existing folder, for example on another disk.")} />
            <NumberInput id="backup-days" label={t("Days between backups")} min={1} max={365} value={days.get()} onchange={move |value| days.set(value)} />
            <NumberInput id="backup-keep" label={t("Backups to keep")} min={1} max={100} value={keep.get()} onchange={move |value| keep.set(value)} />
            <PasswordInput id="backup-passphrase" label={t("Passphrase")} value={secret} onchange={move |value| passphrase.set(value)} autocomplete="new-password"
                helper={if on { t("Leave empty to keep the present one.") } else { t("Use 14 to 1,024 UTF-8 bytes.") }} />
            <div class="button-row">
                <Button size="sm" kind="secondary" disabled={op.is_busy() || !ready} onclick={move |_| save(false)}>{ if on { t("Change schedule") } else { t("Start scheduled backups") } }</Button>
                if on { <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={move |_| save(true)}>{ t("End schedule") }</Button> }
            </div>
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
                Some(account) => tr!("GitHub state and registration tokens use {0}. Change it in the bar at the top.", account.label()),
                None => t("No GitHub account is chosen: local operations work, and GitHub state is unavailable.").into(),
            } }</p>
            <Tabs label={t("Operations")} titles={vec![t("Health").into(), t("Adopt a runner").into(), t("Backup").into()]} selected={tab.get()} onchange={move |index| tab.set(index)}
                panels={vec![html! { <HealthPanel profile={profile.clone()} /> }, html! { <AdoptRunner profile={profile.clone()} /> }, html! { <RunnerStateBackup /> }]} />
        </>
    }
}
