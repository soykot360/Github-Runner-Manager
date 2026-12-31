//! The application's own updates.

use gloo::timers::callback::Interval;
use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::shared::*;
use crate::state::*;

const INSTALL: &str = "https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/installation.md";

#[derive(Properties, PartialEq)]
pub struct UpdatesProps {
    pub current: AttrValue,
    /// Goes up each time a check is asked for elsewhere.
    pub request: usize,
    /// Whether an update can be installed; shown by the page.
    pub available: S<bool>,
}

#[component]
pub fn Updates(props: &UpdatesProps) -> Html {
    let prefs = use_d::<Option<UpdatePreferences>>();
    let result = use_d::<Option<UpdateResult>>();
    let failed = use_d::<&'static str>();
    let work = use_operation();
    let available = props.available;

    let load = move || {
        work.run(t("Loading preferences…"), async move {
            prefs.quiet(Some(update_preferences().await?));
            Ok(())
        });
    };
    use_effect_with((), move |()| load());

    let run = move |action: &'static str| {
        if work.is_busy() {
            return;
        }
        failed.quiet("");
        let reviewed = result.get().unwrap_or_default();
        let label = match action {
            "install" => t("Downloading, verifying and installing. The app restarts when it finishes…"),
            "download" => t("Downloading and verifying package…"),
            "verify" => t("Verifying selected package…"),
            _ => t("Checking and authenticating releases…"),
        };
        work.run(label, async move {
            let digest = reviewed.artifact.map(|artifact| artifact.sha256).unwrap_or_default();
            let answer = match action {
                "check" => check_update().await,
                "install" => install_update(&reviewed.version, &reviewed.source_commit, &digest).await,
                _ => update_package(action == "download").await,
            };
            let reply = answer.inspect_err(|_| {
                failed.quiet(action);
                if action == "check" || action == "install" {
                    result.quiet(None);
                    available.set(false);
                }
            })?;
            if !reply.status.is_empty() {
                let installed = reply.status == "installed";
                if action != "verify" {
                    available.set(reply.status == "available" && !reply.artifact_verified);
                }
                result.quiet(Some(reply));
                if installed {
                    quit().await?;
                }
            }
            Ok(())
        });
    };
    use_effect_with(props.request, move |request| {
        if *request > 0 {
            run("check");
        }
    });
    let hours = prefs.get().map_or(0, |prefs| prefs.hours);
    let channel = prefs.get().map(|prefs| prefs.channel).unwrap_or_default();
    use_effect_with((hours, channel.clone(), props.current.clone()), move |(hours, _, current)| {
        let every = (*hours > 0 && !current.is_empty()).then(|| {
            run("check");
            Interval::new(*hours as u32 * 60 * 60 * 1000, move || run("check"))
        });
        move || drop(every)
    });
    let save = move |next: UpdatePreferences| {
        failed.quiet("");
        work.run(t("Saving preferences…"), async move {
            save_update_preferences(&next.channel, next.hours).await?;
            result.quiet(None);
            available.set(false);
            prefs.quiet(Some(next));
            Ok(())
        });
    };

    let busy = work.is_busy();
    let shown = result.get();
    let found = shown.as_ref().filter(|result| result.artifact.is_some());
    let installable = found.is_some_and(|result| result.status == "available" && !result.artifact_verified);
    let loaded = prefs.get().is_some();
    let retry = failed.get();
    let release = found.map(|result| if result.release_url.is_empty() { INSTALL.to_owned() } else { result.release_url.clone() });
    html! {
        <section class="stack" aria-label={t("Application update settings")}>
            <p class="description">{ tr!("Installed application version {0}. Update checks query public GitHub Releases and Sigstore without using your GitHub account.", if props.current.is_empty() { "unknown" } else { &props.current }) }</p>
            if let Some(prefs) = prefs.get() {
                <div class="form-row">
                    <div class="field"><Select id="update-channel" label={t("Release channel")} value={prefs.channel.clone()} disabled={busy} items={vec![choice("stable", t("Stable only")), choice("beta", t("Beta and other prereleases"))]}
                        onchange={move |channel| save(UpdatePreferences { channel, hours: prefs.hours })} /></div>
                    <div class="field"><Select id="update-interval" label={t("Automatic checks while Desktop is open")} value={prefs.hours.to_string()} disabled={busy}
                        items={vec![choice("0", t("Manual only")), choice("6", t("Every 6 hours")), choice("24", t("Every day"))]}
                        onchange={let channel = prefs.channel.clone(); move |hours: String| save(UpdatePreferences { channel: channel.clone(), hours: hours.parse().unwrap_or_default() })} /></div>
                </div>
            }
            <div class="toolbar">
                if installable { <Button size="md" disabled={busy} onclick={move |_| run("install")}>{ t("Install update") }</Button> }
                <Button size="md" kind={if installable { "secondary" } else { "primary" }} disabled={props.current.is_empty() || busy} onclick={move |_| if loaded { run("check") } else { load() }}>{ if loaded { t("Check now") } else { t("Retry loading preferences") } }</Button>
                if loaded { <Button size="md" kind="ghost" disabled={busy} onclick={move |_| run("verify")}>{ t("Verify downloaded package") }</Button> }
                if !retry.is_empty() && retry != "install" { <Button size="md" kind="tertiary" disabled={busy} onclick={move |_| run(retry)}>{ tr!("Retry {0}", retry) }</Button> }
                if let Some(release) = release {
                    if installable && retry.is_empty() { <Button size="md" kind="ghost" disabled={busy} onclick={move |_| run("download")}>{ t("Download only") }</Button> }
                    <Button size="md" kind="ghost" onclick={move |_| open(&release)}>{ t("View release notes") }</Button>
                }
                if busy { { loading(work.busy.get()) } }
            </div>
            if !work.error.get().is_empty() { { notice("error", t("Update operation failed"), work.error.get()) } }
            if let Some(result) = shown {
                <section class="stack" aria-label={t("Update result")} aria-live="polite">
                    <p>{ tr!("Last successful check {0}", date_time(&result.checked)) }</p>
                    { match result.status.as_str() {
                        "up_to_date" => html! { <p>{ t("No newer version is available on this channel.") }if channel == "stable" && props.current.contains('-') { { t(" You have a prerelease: choose Beta and other prereleases to get the next one.") } }</p> },
                        "unsupported_platform" => html! { <p>{ t("Package selection is unavailable for this operating system or architecture.") }</p> },
                        "no_compatible_package" => html! { <p>{ t("The selected channel has newer releases without a compatible package.") }</p> },
                        _ => Html::default(),
                    } }
                    if let Some(artifact) = &result.artifact {
                        <h2>{ format!("{} · {}", if result.status == "installed" { t("Update installed") } else if result.artifact_verified { t("Verified package") } else { t("Update available") }, result.version) }</h2>
                        <p>{ tr!("{0} · {1} MiB", artifact.platform, format!("{:.1}", artifact.size / 1024.0 / 1024.0)) }if milliseconds(&result.published) > 0.0 { { tr!(" · Published {0}", date(&result.published)) } }</p>
                        <p>{ t("Release signatures and build provenance verified. ") }if !result.native_signing.is_empty() { { format!(" {}.", result.native_signing) } }</p>
                        if !result.path.is_empty() { <p>{ t("Verified file ") }<code>{ result.path.clone() }</code>{ "." }</p> }
                        <div><Button size="sm" kind="ghost" onclick={|_| open(INSTALL)}>{ t("Installation instructions") }</Button></div>
                        if !result.notes.is_empty() { <Accordion title={t("Release notes")}><p class="release-notes">{ result.notes.clone() }</p></Accordion> }
                    }
                </section>
            }
        </section>
    }
}
