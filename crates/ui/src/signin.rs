//! The three ways to connect an account: a token, the browser and a GitHub App.

use std::future::Future;
use std::pin::Pin;

use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::shared::*;
use crate::state::*;

/// What the page does with a connected account; its error is shown where the account was connected.
pub type Connected = Callback<Option<Account>, Pin<Box<dyn Future<Output = Answer<()>>>>>;

const DOCS: &str = "https://docs.github.com/en/rest/actions/";
const GUIDE: &str = "https://github.com/soykot360/Github-Runner-Manager/blob/production/docs/authentication.md";

fn capability_text(status: &str) -> &str {
    match status {
        "available" => t("Available"),
        "missing_permission" => t("Access denied"),
        "missing_or_hidden" => t("Missing or hidden"),
        "unverified" => t("Unverified"),
        "unsupported" => t("Unsupported"),
        "organization_approval_required" => t("Organization approval required"),
        "sso_required" => t("SAML SSO authorization required"),
        "rate_limited" => t("Rate limited"),
        "invalid_credential" => t("Invalid or expired credential"),
        other => other,
    }
}

struct Permission {
    name: &'static str,
    level: &'static str,
    classification: &'static str,
    feature: String,
    endpoint: String,
}

fn permissions(fine: bool, repository: bool, capability: &str) -> Vec<Permission> {
    let base = if repository { "/repos/{owner}/{repo}" } else { "/orgs/{org}" };
    let inventory = if repository { t("Administration") } else { t("Self-hosted runners") };
    let classic = if repository { "repo" } else { "admin:org" };
    let level = |access: &'static str| if fine { access } else { t("Scope") };
    let mut list = Vec::new();
    if fine && repository {
        list.push(Permission {
            name: t("Metadata"),
            level: t("Read"),
            classification: t("Required · included by GitHub"),
            feature: t("Identify selected repositories. Discovery is limited by your resource owner and repository selection.").into(),
            endpoint: "GET /repos/{owner}/{repo}".into(),
        });
    }
    list.push(Permission {
        name: if fine { inventory } else { classic },
        level: level(t("Read")),
        classification: t("Required for selected inventory"),
        feature: tr!(
            "List and inspect runners. Without this access, GitHub can deny or conceal the resource.{0}",
            if fine { "" } else { t(" This scope can grant broader access than runner inventory.") }
        ),
        endpoint: format!("GET {}/actions/runners", base),
    });
    if capability == "groups" && !repository {
        list.push(Permission {
            name: if fine { t("Self-hosted runners") } else { classic },
            level: level(t("Read")),
            classification: t("Required for group inventory"),
            feature: t("List runner groups on the selected resource. Editing group membership or access is outside the preview.").into(),
            endpoint: format!("GET {}/actions/runner-groups", base),
        });
    }
    if capability == "lifecycle" {
        list.push(Permission {
            name: if fine { inventory } else { classic },
            level: level(t("Write")),
            classification: t("Required to add, remove or relabel runners with this account"),
            feature: t("GitHub needs this to issue registration and removal tokens and to change runners. Without it, add runners with a registration token copied from GitHub instead.").into(),
            endpoint: format!("POST {}/actions/runners/registration-token", base),
        });
    }
    if (capability == "monitor" || capability == "workflow") && repository {
        let monitor = capability == "monitor";
        list.push(Permission {
            name: if fine { t("Actions") } else if monitor { t("Endpoint-specific classic scope") } else { "repo" },
            level: if monitor { t("Read") } else { t("Write") },
            classification: t("Unnecessary for this preview"),
            feature: t("Actions permissions control workflow runs and jobs. The classic workflow scope applies to changing workflow files.").into(),
            endpoint: if monitor { "GET /repos/{owner}/{repo}/actions/runs/{run_id}/jobs" } else { "POST /repos/{owner}/{repo}/actions/workflows/{workflow_id}/dispatches" }.into(),
        });
    }
    list
}

fn is_name(value: &str) -> bool {
    let part = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    matches!(value.as_bytes(), [first, rest @ ..] if part(*first) && rest.len() < 100 && rest.iter().all(|byte| part(*byte) || matches!(byte, b'.' | b'-')))
}

#[derive(Properties, PartialEq)]
pub struct TokenWizardProps {
    #[prop_or_default]
    pub token: AttrValue,
    #[prop_or_default]
    pub ontoken: Callback<String>,
    /// Checks a saved account instead of a token.
    #[prop_or_default]
    pub account: AttrValue,
    #[prop_or_default]
    pub onvalidated: Callback<bool>,
}

#[component]
pub fn TokenWizard(props: &TokenWizardProps) -> Html {
    let fine = use_s(|| true);
    let scope = use_s(|| "identity".to_owned());
    let guide = use_s(|| "repo".to_owned());
    let copied = use_d::<&'static str>();
    let owner = use_d::<String>();
    let repo = use_d::<String>();
    let capability = use_s(|| "inventory".to_owned());
    let result = use_d::<Option<AccessReport>>();
    let error = use_d::<String>();
    let checking = use_d::<bool>();
    let clears = use_d::<usize>();
    let here = use_s(|| true);

    let account = props.account.clone();
    let saved = !account.is_empty();
    let at = scope.get();
    let repository = at == "repo" || at == "org-repo";
    let guided = guide.get() == "repo";
    let busy = checking.get();
    let can_probe = (saved || !props.token.trim().is_empty()) && (at == "identity" || is_name(&owner.get()) && (!repository || is_name(&repo.get())));
    let list = permissions(fine.get(), guided, &capability.get());

    let reset = {
        let onvalidated = props.onvalidated.clone();
        move || {
            onvalidated.emit(false);
            error.quiet(String::new());
            result.set(None);
        }
    };
    let changed = |to: S<String>| {
        let reset = reset.clone();
        move |value: String| {
            to.quiet(value);
            reset();
        }
    };
    let probe = {
        let (reset, onvalidated, token) = (reset.clone(), props.onvalidated.clone(), props.token.clone());
        move |_| {
            reset();
            checking.set(true);
            let (at, owner, repo) = (if repository { "repo".to_owned() } else { scope.get() }, owner.get(), repo.get());
            let asked = if saved { probe_account(&account, &at, &owner, &repo) } else { probe_credential(&token, &at, &owner, &repo) };
            let onvalidated = onvalidated.clone();
            go(async move {
                let answer = asked.await;
                if !here.get() {
                    return;
                }
                checking.quiet(false);
                match answer {
                    Ok(report) => {
                        onvalidated.emit(!report.user.login.is_empty());
                        result.set(Some(report));
                    }
                    Err(failure) => error.set(failure),
                }
            });
        }
    };
    let set_method = {
        let reset = reset.clone();
        move |value: String| {
            fine.quiet(value != "classic");
            reset();
        }
    };
    let set_scope = {
        let reset = reset.clone();
        move |value: String| {
            scope.quiet(value);
            capability.quiet("inventory".into());
            reset();
        }
    };
    let set_token = {
        let (reset, ontoken) = (reset.clone(), props.ontoken.clone());
        move |value: String| {
            let value = value.trim();
            if value.starts_with("github_pat_") {
                fine.quiet(true);
            }
            if value.starts_with("ghp_") {
                fine.quiet(false);
            }
            ontoken.emit(value.into());
            reset();
        }
    };
    let clear = {
        let (reset, ontoken) = (reset.clone(), props.ontoken.clone());
        move |_| {
            ontoken.emit(String::new());
            clears.quiet(clears.get() + 1);
            reset();
        }
    };
    let copy = {
        let text = list.iter().map(|item| format!("{} · {} · {}\n{}", item.name, item.level, item.classification, item.endpoint)).collect::<Vec<_>>().join("\n");
        move |_| {
            let copy = copy_text(&text);
            go(async move {
                copied.set(if copy.await.is_ok() { t("Permission checklist copied.") } else { t("Clipboard unavailable. You can select and copy the checklist.") });
            });
        }
    };
    let official = match capability.get().as_str() {
        "groups" => "self-hosted-runner-groups",
        "monitor" => "workflow-jobs#list-jobs-for-a-workflow-run",
        "workflow" => "workflows#create-a-workflow-dispatch-event",
        _ => "self-hosted-runners",
    };
    let lookups = [
        Some(choice("inventory", t("Read-only runner inventory"))),
        (!guided).then(|| choice("groups", t("Runner group access"))),
        Some(choice("lifecycle", t("Runner lifecycle"))),
        guided.then(|| choice("monitor", t("Workflow and job monitoring"))),
        guided.then(|| choice("workflow", t("Workflow management"))),
    ];
    html! {
        <div class="stack">
            if !saved {
                <Select id="token-method" label={t("Authentication method")} value={if fine.get() { "fine" } else { "classic" }} disabled={busy} onchange={set_method}
                    items={vec![choice("fine", t("Fine-grained personal access token (recommended)")), choice("classic", t("Personal access token (classic)"))]} />
                <Accordion title={t("About authentication methods")}>
                    <p>{ t("Choose a fine-grained token for selected repositories or one organization. A classic token covers every resource your account can reach, so prefer fine-grained tokens.") }</p>
                    <p>{ t("Short-lived runner registration and removal tokens are separate from account credentials: you can add and remove runners with them alone, without saving any account here.") }</p>
                    <p>{ t("This app manages repository and organization runners on github.com. Enterprise-level runners and GitHub Enterprise Server aren’t supported.") }</p>
                </Accordion>
            }
            if saved || at != "identity" {
                <Select id="token-scope" label={t("Resource to validate")} value={at.clone()} disabled={busy} onchange={set_scope}
                    items={vec![choice("repo", t("Personal repository")), choice("org-repo", t("Organization repository")), choice("org", t("Organization")), choice("identity", t("GitHub identity only"))]} />
            }
            if at != "identity" {
                <TextInput id="token-owner" disabled={busy} label={if at.starts_with("org") { t("Organization") } else { t("Resource owner") }} value={owner.get()} onchange={changed(owner)} />
            }
            if repository { <TextInput id="token-repository" disabled={busy} label={t("Repository name")} value={repo.get()} onchange={changed(repo)} /> }
            if !saved {
                <Accordion title={t("Token permission guide")}><div class="stack">
                    <Select id="permission-resource" label={t("Runner scope")} value={guide.get()} items={vec![choice("repo", t("Repository")), choice("org", t("Organization"))]}
                        onchange={move |value| { capability.quiet("inventory".into()); copied.quiet(""); guide.set(value); }} />
                    <Select id="token-capability" label={t("Permissions to look up")} value={capability.get()} onchange={move |value| capability.set(value)} items={lookups.into_iter().flatten().collect::<Vec<_>>()} />
                    <dl class="permission-list">{ for list.iter().map(|item| html! {
                        <div key={item.endpoint.clone()}>
                            <dt>{ format!("{} · {}", item.name, item.level) }</dt>
                            <dd>{ format!("{}. {}", item.classification, item.feature) }</dd>
                            <dd><code>{ item.endpoint.clone() }</code></dd>
                        </div>
                    }) }</dl>
                    if !fine.get() && guided {
                        <p>{ t("GitHub documents ") }<code>{ "repo" }</code>{ t(" for this runner endpoint, including public repositories. Fine-grained Administration read limits exposure.") }</p>
                    }
                    <ol class="instructions">
                        <li>{ t("In GitHub, open Settings → Developer settings → Personal access tokens.") }</li>
                        <li>{ tr!("Select {0} and generate a new token.", if fine.get() { t("Fine-grained tokens") } else { t("Tokens (classic)") }) }</li>
                        <li>{ t("Use an identifiable name and an expiration appropriate for your work.") }</li>
                        if fine.get() { <li>{ t("Choose the resource owner and select only the required repositories.") }</li> }
                        <li>{ t("Grant the permissions recommended above for the features you use.") }</li>
                        <li>{ t("Generate the token, enter it below, and validate the connection.") }</li>
                    </ol>
                    <p>{ t("Organizations can require approval or SAML SSO authorization. Rotate credentials before they expire and revoke unused tokens.") }</p>
                    <p>{ t("Leave deletion, GitHub secrets, webhooks, keys, billing, package deletion, Copilot, deployment, issues, pull requests and Contents write unselected for ordinary runner inventory.") }</p>
                    <div class="toolbar">
                        <Button size="sm" kind="ghost" icon={&LAUNCH} onclick={move |_| open(&format!("{DOCS}{official}"))}>{ t("Official API permissions") }</Button>
                        <Button size="sm" kind="ghost" onclick={copy}>{ t("Copy permission checklist") }</Button>
                    </div>
                    if !copied.get().is_empty() { <p role="status">{ copied.get() }</p> }
                </div></Accordion>
                <div><Button size="sm" kind="ghost" icon={&LAUNCH} onclick={move |_| open(if fine.get() { "https://github.com/settings/personal-access-tokens/new" } else { "https://github.com/settings/tokens/new" })}>{ t("Open GitHub token settings") }</Button></div>
                <PasswordInput key={clears.get()} value={props.token.clone()} id="token" label={t("Personal access token")} show={t("Reveal token")} hide={t("Hide token")} disabled={busy} first=true onchange={set_token} />
                <div><Button size="sm" kind="ghost" disabled={props.token.is_empty() || busy} onclick={clear}>{ t("Clear token") }</Button></div>
            }
            if saved {
                <p>{ t("For permission requirements and SSO troubleshooting, see the ") }<button type="button" class="link-button" onclick={|_| open(GUIDE)}>{ t("GitHub authentication guide") }</button>{ "." }</p>
            } else {
                <p>{ t("Connect account checks the token with GitHub before saving it. Validate first to see your account and basic access; you can check a specific runner scope after connecting.") }</p>
            }
            <div class="toolbar">
                <Button size="sm" kind="tertiary" disabled={!can_probe || busy} onclick={probe}>{ t("Validate connection and access") }</Button>
                if busy { { loading(t("Checking GitHub access…")) } }
            </div>
            if !error.get().is_empty() { { notice("error", t("GitHub validation failed"), error.get()) } }
            if let Some(report) = result.get() {
                <section aria-label={t("GitHub capability report")} aria-live="polite">
                    <p>{ t("Authenticated as ") }<strong>{ report.user.login.clone() }</strong>{ "." }</p>
                    if !report.expires_at.is_empty() {
                        <p>{ tr!("Token expires {0}.{1}", date_time(&report.expires_at), if milliseconds(&report.expires_at) - js_sys::Date::now() < 7.0 * 86_400_000.0 { t(" Rotate this token soon.") } else { "" }) }</p>
                    }
                    <ul class="capability-list">{ for report.capabilities.iter().map(|item| html! {
                        <li key={item.feature.clone()}>
                            <strong>{ item.feature.clone() }</strong>{ " " }{ tag_md(if item.status == "available" { "green" } else { "gray" }, capability_text(&item.status).to_owned()) }
                            if !item.required.is_empty() { <p>{ t("GitHub accepts ") }<code>{ item.required.clone() }</code></p> }
                            if !item.detail.is_empty() { <p>{ item.detail.clone() }</p> }
                        </li>
                    }) }</ul>
                </section>
            }
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct AppConnectionProps {
    pub onconnected: Connected,
    /// Replaces the key of this account.
    #[prop_or_default]
    pub rotate: Option<Account>,
}

/// Connects a GitHub App installation. The private key is read by the application from the file the person picks; only
/// its file name reaches this window.
#[component]
pub fn AppConnection(props: &AppConnectionProps) -> Html {
    let app = use_d::<String>();
    let key = use_d::<String>();
    let found = use_d::<Option<AppChoice>>();
    let installation = use_d::<String>();
    let work = use_operation();
    use_effect_with((), |()| {
        || {
            let forget = forget_app_key();
            go(async move {
                let _ = forget.await;
            });
        }
    });
    let id = app.get().parse::<i64>().ok().filter(|id| *id > 0);
    let rotate = props.rotate.clone();
    let rotating = rotate.is_some();
    let busy = work.is_busy();

    let choose = move |_| {
        work.run(t("Reading the key…"), async move {
            let chosen = choose_app_key().await?;
            if !chosen.name.is_empty() {
                found.quiet(None);
                installation.quiet(String::new());
                key.quiet(chosen.name);
            }
            Ok(())
        });
    };
    let find = move |_| {
        let Some(id) = id else { return };
        work.run(t("Asking GitHub where the App is installed…"), async move {
            let choice = app_installations(id).await?;
            installation.quiet(match &choice.installations[..] {
                [only] => only.id.to_string(),
                _ => String::new(),
            });
            found.quiet(Some(choice));
            Ok(())
        });
    };
    let connect = {
        let onconnected = props.onconnected.clone();
        move |_| {
            let (onconnected, rotate) = (onconnected.clone(), rotate.clone());
            work.run(if rotating { t("Checking the new key…") } else { t("Saving the App…") }, async move {
                if let Some(account) = rotate {
                    rotate_app_key(&account.id).await?;
                    return onconnected.emit(None).await;
                }
                let account = add_app(id.unwrap_or_default(), installation.get().parse().unwrap_or_default()).await?;
                onconnected.emit(Some(account)).await
            });
        }
    };
    let place = |item: &AppInstallation| {
        let kind = if item.target_type == "Organization" { "organization" } else { "user" };
        choice(item.id.to_string(), format!("{} ({kind}), {}", item.account.login, if item.repository_selection == "selected" { t("selected repositories") } else { t("all repositories") }))
    };
    html! {
        <section class="stack" aria-label={t("GitHub App connection")}>
            <p>{ if rotating { t("Choose the new private key. GitHub must accept it before the old one is replaced.") } else {
                t("The app acts as the GitHub App installation you choose and requests short-lived installation tokens itself. The private key is kept in the operating system vault; this window only sees its file name.") } }</p>
            if !rotating {
                <p class="helper">{ t("The App needs ") }<strong>{ t("Administration: Read and write") }</strong>{ t(" on repositories for repository runners, or ") }<strong>{ t("Self-hosted runners: Read and write") }</strong>{ t(" on the organization for organization runners and groups.") }</p>
                <TextInput id="app-id" label={t("App ID")} mode="numeric" value={app.get()} disabled={busy} helper={t("On the App's settings page, under About")} invalid={if !app.get().is_empty() && id.is_none() { t("Enter the numeric App ID") } else { "" }}
                    onchange={move |value: String| { found.quiet(None); app.set(value.trim().into()); }} />
            }
            <div class="toolbar">
                <Button size="sm" kind="tertiary" disabled={busy} onclick={choose}>{ if key.get().is_empty() { t("Choose private key…") } else { t("Choose another key") } }</Button>
                if !key.get().is_empty() { <span class="cell-detail" aria-live="polite">{ tr!("Key: {0}", key.get()) }</span> }
            </div>
            if !rotating && !key.get().is_empty() && id.is_some() && found.get().is_none() { <div><Button size="sm" disabled={busy} onclick={find}>{ t("Find installations") }</Button></div> }
            if let Some(choice_of) = found.get() {
                if choice_of.installations.is_empty() {
                    <p>{ tr!("{0} isn’t installed anywhere yet. Install it from the App’s settings page on GitHub, then find installations again.", choice_of.app.name) }</p>
                } else {
                    <Select id="app-installation" label={tr!("Where {0} acts", choice_of.app.name)} value={installation.get()} disabled={busy} onchange={move |value| installation.set(value)}
                        items={[choice("", t("Choose an installation"))].into_iter().chain(choice_of.installations.iter().map(place)).collect::<Vec<_>>()} />
                }
            }
            if busy { { loading(work.busy.get()) } }
            <ErrorNotice error={work.error.get()} title={t("GitHub App connection failed")} />
            <div><Button size="md" disabled={busy || key.get().is_empty() || (!rotating && installation.get().is_empty())} onclick={connect}>{ if rotating { t("Replace key") } else { t("Connect GitHub App") } }</Button></div>
        </section>
    }
}

#[derive(Properties, PartialEq)]
pub struct BrowserConnectionProps {
    pub onconnected: Connected,
}

#[component]
pub fn BrowserConnection(props: &BrowserConnectionProps) -> Html {
    let private = use_d::<bool>();
    let prompt = use_d::<Option<DevicePrompt>>();
    let error = use_d::<String>();
    let copied = use_d::<&'static str>();
    let pending = use_d::<bool>();
    let request = use_mut_ref(Stop::default);
    {
        let request = request.clone();
        use_effect_with((), move |()| move || request.borrow().stop());
    }
    let authorize = {
        let onconnected = props.onconnected.clone();
        move |_| {
            if pending.get() {
                return;
            }
            prompt.quiet(None);
            error.quiet(String::new());
            copied.quiet("");
            pending.set(true);
            let (onconnected, request, private) = (onconnected.clone(), request.clone(), private.get());
            go(async move {
                let work = async {
                    let start = browser_start(private);
                    request.replace(start.stop.clone());
                    let code = start.await?;
                    prompt.set(Some(code.clone()));
                    let finish = browser_finish(&code.id);
                    request.replace(finish.stop.clone());
                    let account = finish.await?;
                    request.take();
                    onconnected.emit(Some(account)).await
                };
                let answer = work.await;
                request.take();
                pending.quiet(false);
                error.set(answer.err().unwrap_or_default());
            });
        }
    };
    let failure = error.get();
    html! {
        <section class="stack" aria-label={t("GitHub browser authorization")}>
            <p>{ t("Sign in on GitHub in your system browser. The default access lets the app read organization membership.") }</p>
            <Checkbox id="browser-private-repos" label={t("Request private repository access")} checked={private.get()} disabled={pending.get()} onchange={move |on| private.set(on)} />
            <p>{ t("Private repository access uses GitHub’s broad ") }<code>{ "repo" }</code>{ t(" scope. For more precise access, connect with a fine-grained personal access token.") }</p>
            if pending.get() {
                { loading(if prompt.get().is_some() { t("Waiting for authorization on GitHub…") } else { t("Requesting an authorization code…") }) }
                if let Some(code) = prompt.get() {
                    <div class="stack">
                        <p>{ t("Enter ") }<strong><code>{ code.user_code.clone() }</code></strong>{ tr!(" on GitHub before {0}.", time(&code.expires_at)) }</p>
                        <div class="toolbar">
                            <Button size="sm" onclick={|_| open("https://github.com/login/device")}>{ t("Open GitHub") }</Button>
                            <Button size="sm" kind="ghost" onclick={move |_| {
                                let copy = copy_text(&code.user_code);
                                go(async move { copied.set(if copy.await.is_ok() { t("Device code copied.") } else { t("Select the device code to copy it.") }) });
                            }}>{ t("Copy code") }</Button>
                        </div>
                        if !copied.get().is_empty() { <p role="status">{ copied.get() }</p> }
                    </div>
                }
            } else {
                <div><Button size="sm" onclick={authorize}>{ if failure.is_empty() { t("Get authorization code") } else { t("Start again") } }</Button></div>
            }
            if !failure.is_empty() { { notice("error", t("Browser connection failed"), failure.clone()) } }
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked_as_github_names() {
        assert!(is_name("octo-org") && is_name("_x.y") && is_name(&"a".repeat(100)));
        assert!(!is_name("") && !is_name("-a") && !is_name("a/b") && !is_name(&"a".repeat(101)));
    }

    #[test]
    fn permissions_follow_the_scope() {
        let names = |fine, repository, capability| permissions(fine, repository, capability).iter().map(|item| format!("{} {}", item.name, item.level)).collect::<Vec<_>>();
        assert_eq!(names(true, true, "lifecycle"), ["Metadata Read", "Administration Read", "Administration Write"]);
        assert_eq!(names(false, false, "groups"), ["admin:org Scope", "admin:org Scope"]);
    }
}
