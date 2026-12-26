//! The GitHub accounts this app may use.

use std::collections::BTreeMap;
use std::pin::Pin;

use yew::prelude::*;

use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::operations::passphrase_valid;
use crate::overlay::*;
use crate::runners::known_reason;
use crate::shared::*;
use crate::signin::*;
use crate::state::*;

/// Reads the accounts again; done once they are on screen.
pub type Reload = Callback<(), Pin<Box<dyn Future<Output = ()>>>>;

#[derive(Properties, PartialEq)]
struct ProfileBackupProps {
    onreload: Reload,
    disabled: bool,
}

#[component]
fn ProfilesBackup(props: &ProfileBackupProps) -> Html {
    let mode = use_d::<Option<bool>>(); // whether the open dialog restores
    let passphrase = use_d::<String>();
    let confirm = use_d::<String>();
    let said = use_d::<String>();
    let op = use_operation();
    let dismiss = move || {
        passphrase.quiet(String::new());
        confirm.quiet(String::new());
        mode.set(None);
    };
    let dialog = |restore: bool| {
        let (secret, again, onreload) = (passphrase.get(), confirm.get(), props.onreload.clone());
        let ready = passphrase_valid(&secret) && (restore || secret == again);
        let submit = move |()| {
            let (secret, onreload) = (passphrase.get(), onreload.clone());
            dismiss();
            said.quiet(String::new());
            op.run("Updating encrypted profile data…", async move {
                let result = profile_backup(&secret, restore).await?;
                if result.path.is_empty() {
                    return Ok(());
                }
                if restore {
                    said.set(format!("Restored {} profiles. Connect credentials with Replace token.", result.restored_profiles));
                    onreload.emit(()).await;
                } else {
                    said.set("Encrypted profile backup saved.".into());
                }
                Ok(())
            });
        };
        html! {
            <Dialog size="sm" heading={if restore { "Restore profiles" } else { "Back up profiles" }} primary="Choose file" disabled={!ready} onclose={move |()| dismiss()} onsubmit={submit}>
                <div class="stack">
                    <p>{ "Backups contain account identifiers and logins. GitHub tokens stay in the operating system vault." }</p>
                    <PasswordInput id="backup-passphrase" label="Backup passphrase" helper="Use 14 to 1,024 UTF-8 bytes." first=true autocomplete={if restore { "current-password" } else { "new-password" }} value={secret.clone()} onchange={move |value| passphrase.set(value)} />
                    if !restore {
                        <PasswordInput id="backup-confirm" label="Confirm passphrase" autocomplete="new-password" value={again.clone()} invalid={if !again.is_empty() && again != secret { "Passphrases don’t match." } else { "" }} onchange={move |value| confirm.set(value)} />
                    }
                </div>
            </Dialog>
        }
    };
    let disabled = props.disabled || op.is_busy();
    html! {
        <section class="stack" aria-label="Local account data">
            <div class="toolbar">
                <Button size="md" kind="ghost" {disabled} onclick={move |_| mode.set(Some(false))}>{ "Back up profiles" }</Button>
                <Button size="md" kind="ghost" {disabled} onclick={move |_| mode.set(Some(true))}>{ "Restore profiles" }</Button>
                if op.is_busy() { { loading(op.busy.get()) } }
            </div>
            <ErrorNotice error={op.error.get()} />
            if !said.get().is_empty() { <p role="status" class="feedback">{ said.get() }</p> }
            { mode.get().map(dialog).unwrap_or_default() }
        </section>
    }
}

fn method_name(method: &str) -> String {
    match method {
        "gh" => "GitHub CLI session",
        "app" => "GitHub App",
        "" | "pat" => "Personal access token",
        "device" => "Browser sign-in",
        other => other,
    }
    .into()
}

#[derive(Properties, PartialEq)]
pub struct AccountsProps {
    pub profiles: Vec<Account>,
    pub current: AttrValue,
    pub loading: bool,
    /// Whether the saved accounts could be read.
    pub available: bool,
    pub onreload: Reload,
    /// Goes up each time connecting is asked for elsewhere.
    pub connect: usize,
    pub onselect: Callback<String>,
    pub onadd: Callback<()>,
}

/// The open dialog: connect, add, gh, browser and app start something; rotate, remove and rotate-app are about an
/// account.
type Step = (&'static str, Option<Account>);

/// How an account signs in again.
fn reconnect(account: &Account) -> Step {
    match account.method.as_str() {
        "app" => ("rotate-app", Some(account.clone())),
        "gh" => ("connect", None),
        "device" => ("browser", None),
        _ => ("rotate", Some(account.clone())),
    }
}

#[component]
pub fn Accounts(props: &AccountsProps) -> Html {
    let step = use_d::<Option<Step>>();
    let token = use_d::<String>();
    let token_error = use_d::<String>();
    let by_browser = use_d::<bool>();
    let sessions = use_d::<Option<Vec<CliSession>>>();
    let session = use_d::<String>();
    let session_error = use_d::<String>();
    let session_loading = use_d::<bool>();
    let checked_access = use_d::<String>();
    let renaming = use_d::<Option<Account>>();
    let display_name = use_d::<String>();
    let error = use_d::<String>();
    let failed = use_d::<Option<Account>>();
    let feedback = use_d::<String>();
    let busy = use_d::<bool>();
    let filter = use_d::<String>();
    // Whether each account's sign-in works: nothing when it does, else why not. A changed account is unknown again.
    let checks = use_d::<BTreeMap<String, String>>();
    use_effect_with((), move |()| {
        go(async move {
            if let Ok(configured) = browser_configured().await {
                by_browser.set(configured);
            }
        });
    });
    use_effect_with(props.connect, move |connect| {
        if *connect > 0 {
            step.set(Some(("connect", None)));
        }
    });
    // A replaced credential changes nothing else about its account, so reading them again counts too.
    use_effect_with((props.profiles.clone(), props.loading), move |_| checks.set(BTreeMap::new()));

    let start = move || {
        error.quiet(String::new());
        failed.quiet(None);
        feedback.quiet(String::new());
        busy.set(true);
    };
    let close = move || {
        if busy.get() || session_loading.get() {
            return;
        }
        token.quiet(String::new());
        session.quiet(String::new());
        sessions.quiet(None);
        session_error.quiet(String::new());
        token_error.quiet(String::new());
        step.set(None);
    };
    let load_sessions = move || {
        sessions.quiet(None);
        session.quiet(String::new());
        session_error.quiet(String::new());
        session_loading.set(true);
        go(async move {
            let answer = cli_sessions().await;
            session_loading.quiet(false);
            match answer {
                Ok(found) => {
                    let found: Vec<CliSession> = found.into_iter().filter(|item| item.state == "success").collect();
                    if let [only] = found.as_slice() {
                        session.quiet(only.login.clone());
                    }
                    sessions.set(Some(found));
                }
                Err(failure) => session_error.set(failure),
            }
        });
    };
    let check_all = {
        let ids: Vec<String> = props.profiles.iter().filter(|account| !account.legacy()).map(|account| account.id.clone()).collect();
        move |_| {
            let ids = ids.clone();
            checks.quiet(BTreeMap::new());
            start();
            go(async move {
                for id in ids {
                    let problem = verify_account(&id).await.err().map(|failure| if failure.is_empty() { "Unknown error".into() } else { failure }).unwrap_or_default();
                    checks.change(|known| drop(known.insert(id, problem)));
                }
                busy.set(false);
            });
        }
    };
    let perform = {
        let (onreload, onselect) = (props.onreload.clone(), props.onselect.clone());
        move |()| {
            // AddAccount and RotateAccount verify the token with GitHub before saving it, so validating first is optional.
            let Some((kind, account)) = step.get().filter(|_| !busy.get()) else { return };
            let (credential, login, onreload, onselect) = (token.get(), session.get(), onreload.clone(), onselect.clone());
            token_error.quiet(String::new());
            start();
            let id = account.map(|account| account.id).unwrap_or_default();
            go(async move {
                let done = match kind {
                    "gh" => connect_cli(&login).await.map(Some),
                    "add" => add_account(&credential).await.map(Some),
                    "rotate" => rotate_account(&id, &credential).await.map(|_| None),
                    _ => remove_account(&id).await.map(|_| None),
                };
                busy.quiet(false);
                match done {
                    // A rejected token keeps the dialog open with the token, so it can be corrected.
                    Err(failure) if kind == "add" || kind == "rotate" => token_error.set(failure),
                    Err(failure) => {
                        error.quiet(failure);
                        close();
                    }
                    Ok(connected) => {
                        if kind == "remove" {
                            return_focus_to_heading(); // the row that opened this is about to go
                        }
                        close();
                        onreload.emit(()).await;
                        feedback.set(match connected {
                            Some(account) => {
                                onselect.emit(account.id);
                                format!("Connected {}. It is now the current account.", account.login)
                            }
                            None if kind == "rotate" => "Updated the stored credential".into(),
                            None => "Removed the local profile".into(),
                        });
                    }
                }
            });
        }
    };
    let save = {
        let onreload = props.onreload.clone();
        move |call: Call<serde_json::Value>, done: &'static str| {
            let onreload = onreload.clone();
            start();
            go(async move {
                let answer = call.await;
                if answer.is_ok() {
                    renaming.quiet(None);
                    onreload.emit(()).await;
                    feedback.quiet(done.into());
                }
                error.quiet(answer.err().unwrap_or_default());
                busy.set(false);
            });
        }
    };
    let verify = move |account: Account| {
        start();
        go(async move {
            match verify_account(&account.id).await {
                Ok(owner) => feedback.quiet(format!("Authenticated as {}", owner.login)),
                Err(failure) => {
                    error.quiet(failure);
                    failed.quiet(Some(account));
                }
            }
            busy.set(false);
        });
    };
    // From one way to sign in back to the list of them.
    let back = move || {
        if !busy.get() && !session_loading.get() {
            close();
            step.set(Some(("connect", None)));
        }
    };
    let back_button = move || html! { <div><Button size="sm" kind="ghost" onclick={move |_| back()}>{ "Back" }</Button></div> };
    let connected: Connected = {
        let (onreload, onselect) = (props.onreload.clone(), props.onselect.clone());
        Callback::from(move |account: Option<Account>| {
            let (onreload, onselect) = (onreload.clone(), onselect.clone());
            let work: Pin<Box<dyn Future<Output = Answer<()>>>> = Box::pin(async move {
                close();
                onreload.emit(()).await;
                match account {
                    Some(account) => onselect.emit(account.id),
                    None => feedback.set("Replaced the GitHub App key".into()),
                }
                Ok(())
            });
            work
        })
    };

    let (waiting, none) = (props.loading || busy.get(), props.profiles.is_empty());
    let connect_button = |icon: Option<&'static Icon>, disabled: bool| html! { <Button size="md" {icon} {disabled} onclick={move |_| step.set(Some(("connect", None)))}>{ "Connect GitHub account" }</Button> };
    let token_button = || {
        let onadd = props.onadd.clone();
        html! { <Button size="md" kind="tertiary" onclick={move |_| onadd.emit(())}>{ "Add runner with a token" }</Button> }
    };
    let row = |account: &Account| {
        let (legacy, check) = (account.legacy(), checks.get().remove(&account.id));
        let problem = check.clone().filter(|problem| !problem.is_empty());
        let is_current = props.current == account.id;
        let of = || account.clone();
        let mut menu = Vec::new();
        if legacy {
            menu.push(item("Migration guide", || open(MIGRATION_GUIDE)));
        } else {
            let (to_verify, id, to_replace, to_rename, to_default, save) = (of(), account.id.clone(), of(), of(), of(), save.clone());
            menu.push(item("Verify identity", move || verify(to_verify.clone())));
            menu.push(item("Check access", move || checked_access.set(id.clone())));
            match account.method.as_str() {
                "app" => menu.push(item("Replace key", move || step.set(Some(("rotate-app", Some(to_replace.clone())))))),
                "gh" => {}
                _ => menu.push(item("Replace token", move || step.set(Some(("rotate", Some(to_replace.clone())))))),
            }
            menu.push(item("Rename", move || {
                display_name.quiet(to_rename.display_name.clone());
                renaming.set(Some(to_rename.clone()));
            }));
            menu.push(item(if account.default { "Clear default" } else { "Set as default" }, move || {
                if to_default.default { save(set_default(""), "Default account cleared") } else { save(set_default(&to_default.id), "Default account updated") }
            }));
        }
        let to_remove = of();
        menu.extend([Entry::Divider, item("Remove", move || step.set(Some(("remove", Some(to_remove.clone()))))).danger()]);
        let (again, to_use, onselect) = (of(), of(), props.onselect.clone());
        html! {
            <tr key={account.id.clone()}>
                <td>
                    if account.display_name.is_empty() { <strong>{ account.login.clone() }</strong> } else { <strong>{ account.display_name.clone() }</strong><span class="cell-detail">{ account.login.clone() }</span> }
                    if legacy { <span class="cell-detail cell-detail--warning">{ format!("{}: GitHub Enterprise hosts aren’t supported any more. The profile is kept so you can export it or remove it.", account.host) }</span> }
                </td>
                <td>{ method_name(&account.method) }</td>
                <td>
                    <div class="tags">
                        if legacy { { tag("red", "Unsupported host") } } else if is_current { { tag("blue", "Current") } }
                        if account.default { { tag("gray", "Default") } }
                        if check.is_some() { if problem.is_some() { { tag("red", "Sign-in failed") } } else { { tag("green", "Sign-in works") } } }
                    </div>
                    if let Some(problem) = &problem {
                        <LongText class="cell-detail cell-detail--warning">{ if problem.contains("expired or revoked") { "It has expired or was revoked.".to_owned() } else { known_reason(problem).map_or_else(|| problem.clone(), Into::into) } }</LongText>
                    }
                </td>
                <td class="actions-cell"><div class="toolbar" role="group" aria-label={format!("Actions for {}", account.login)}>
                    if problem.is_some() { <Button size="sm" kind="tertiary" disabled={busy.get()} onclick={move |_| step.set(Some(reconnect(&again)))}>{ "Sign in again…" }</Button> }
                    if !legacy {
                        <Button size="sm" kind="ghost" disabled={busy.get() || is_current} onclick={move |_| {
                            onselect.emit(to_use.id.clone());
                            feedback.set(format!("{} is now the current account.", to_use.login));
                        }}>{ "Use" }</Button>
                    }
                    <MenuButton label="Actions" align="top-end" disabled={busy.get()} items={menu} />
                </div></td>
            </tr>
        }
    };
    let table = || {
        let wanted = filter.get().trim().to_lowercase();
        let shown: Vec<&Account> = props.profiles.iter().filter(|account| format!("{} {}", account.login, account.display_name).to_lowercase().contains(&wanted)).collect();
        html! {
            <TableContainer title="Saved accounts" description={format!("{} saved · the current account is used for every GitHub action", props.profiles.len())}
                toolbar={table_toolbar("accounts table toolbar", html! { <TableSearch label="Search accounts" value={filter.get()} onchange={move |text| filter.set(text)} /> })}
                head={["Account", "Sign-in method", "Status", "Actions"].map(head).into_iter().collect::<Html>()}>
                if shown.is_empty() { <tr><td colspan="4">{ "No accounts match the search." }</td></tr> }
                <>{ for shown.into_iter().map(row) }</>
            </TableContainer>
        }
    };
    let connect_dialog = || {
        let way = |kind: &'static str, title: &'static str, text: Html| {
            let choose = move |_| {
                step.set(Some((kind, None)));
                if kind == "gh" {
                    load_sessions();
                }
            };
            html! { <button type="button" class="choice" onclick={choose}><strong>{ title }</strong><span>{ text }</span></button> }
        };
        html! {
            <Dialog key="connect" passive=true scrolling=true heading="Connect GitHub account" onclose={move |()| close()}>
                <div class="stack">
                    <p>{ "Choose how this app signs in to github.com. Each method can list repositories, organizations and runners; registering and removing runners needs administrator access to them." }</p>
                    <div class="choices">
                        if by_browser.get() { { way("browser", "Sign in with GitHub in your browser", "Approve a one-time code on github.com. Reads organizations; private repositories only if you ask for them. Nothing to copy.".into()) } }
                        { way("gh", "Use a GitHub CLI session", html! { <>{ "Reuses an account you signed in to with " }<code>{ "gh auth login" }</code>{ ". GitHub CLI keeps the token; this app asks it each time." }</> }) }
                        { way("add", "Use a personal access token", "Fine-grained is recommended: Administration on repositories, or Self-hosted runners on an organization. Stored in the operating system vault.".into()) }
                        { way("app", "Use a GitHub App", "Short-lived installation tokens from the App’s private key. Suited to shared or automated use.".into()) }
                    </div>
                    <p class="helper">{ "To add a runner without any account, close this and choose Add runner with a token." }</p>
                </div>
            </Dialog>
        }
    };
    let dialog = |(kind, account): Step| {
        let login = account.as_ref().map(|account| account.login.clone()).unwrap_or_default();
        match kind {
            "connect" => return connect_dialog(),
            "browser" => return html! { <Dialog key="browser" passive=true scrolling=true heading="Sign in with GitHub" onclose={move |()| close()}><div class="stack">{ back_button() }<BrowserConnection onconnected={connected.clone()} /></div></Dialog> },
            "app" | "rotate-app" => return html! {
                <Dialog key="app" passive=true scrolling=true heading={if account.is_some() { format!("Replace the key of {login}") } else { "Connect a GitHub App".into() }} onclose={move |()| close()}>
                    <div class="stack">
                        if account.is_none() { { back_button() } }
                        <AppConnection rotate={account} onconnected={connected.clone()} />
                    </div>
                </Dialog>
            },
            _ => {}
        }
        let (verb, ready) = match kind {
            "gh" => ("Connect GitHub CLI account", !session.get().is_empty()),
            "rotate" => ("Replace token", !token.get().is_empty()),
            "remove" => ("Remove account", true),
            _ => ("Connect account", !token.get().is_empty()),
        };
        let content = match kind {
            "remove" => html! {
                <div class="stack">
                    <p>{ "Removes the profile and its stored credential from this computer." }</p>
                    <ul class="plain-list">
                        <li>{ "Runners on this computer and on GitHub keep running." }</li>
                        <li>{ "GitHub CLI sessions and GitHub Apps stay as they are." }</li>
                        <li>{ "A personal access token stays valid on GitHub until you revoke it there." }</li>
                    </ul>
                </div>
            },
            "gh" => html! {
                <div class="stack">
                    <p>{ "Accounts signed in to GitHub CLI on github.com. The app asks GitHub CLI for a token whenever it needs one and never stores it." }</p>
                    <div><Button size="sm" kind="ghost" icon={&RENEW} disabled={session_loading.get() || busy.get()} onclick={move |_| load_sessions()}>{ "Refresh GitHub CLI sessions" }</Button></div>
                    if session_loading.get() { { loading("Finding authenticated GitHub CLI accounts…") } }
                    <ErrorNotice error={session_error.get()} />
                    if let Some(found) = sessions.get() {
                        if found.is_empty() {
                            <p>{ "No signed-in account was found. Open Terminal and run " }<code>{ "gh auth login" }</code>{ ", then refresh. You can also go back and use a personal access token." }</p>
                        } else {
                            <Select id="gh-session" label="GitHub CLI account" value={session.get()} disabled={busy.get()} onchange={move |value| session.set(value)}
                                items={[choice("", "Select an account")].into_iter().chain(found.iter().map(|item| choice(item.login.clone(), item.login.clone()))).collect::<Vec<_>>()} />
                        }
                    }
                </div>
            },
            _ => html! {
                <>
                    <ErrorNotice error={token_error.get()} title="GitHub didn’t accept the token" />
                    <TokenWizard token={token.get()} ontoken={move |value| { token_error.quiet(String::new()); token.set(value); }} />
                </>
            },
        };
        let remove = kind == "remove";
        let first = !remove && kind != "rotate"; // opened from the list of ways to sign in
        html! {
            <Dialog key={kind} scrolling=true size={if remove { "sm" } else { "" }} danger={remove} heading={verb} label={login} primary={verb} disabled={busy.get() || !ready}
                secondary={if first { "Back" } else { "Cancel" }} onsecondary={first.then(|| Callback::from(move |()| back()))} onclose={move |()| close()} onsubmit={perform.clone()}>{ content }</Dialog>
        }
    };
    let failure = failed.get().filter(|account| !account.legacy());
    html! {
        <>
            <div class="toolbar">
                { connect_button(Some(&ADD), waiting || !props.available) }
                { token_button() }
                <Button size="md" kind="ghost" icon={&RENEW} disabled={waiting} onclick={let onreload = props.onreload.clone(); move |_| go(onreload.emit(()))}>{ "Refresh" }</Button>
                if props.available && !none { <Button size="md" kind="ghost" disabled={waiting} onclick={check_all}>{ "Check sign-ins" }</Button> }
                if waiting { { loading("Updating account information…") } }
            </div>
            <ErrorNotice error={error.get()} />
            if let Some(account) = failure {
                <div class="toolbar">
                    <Button size="sm" kind="tertiary" onclick={let account = account.clone(); move |_| step.set(Some(reconnect(&account)))}>{ match account.method.as_str() {
                        "app" => "Replace the App key",
                        "gh" => "Connect again with GitHub CLI",
                        "device" => "Sign in again",
                        _ => "Replace token",
                    } }</Button>
                    if account.method == "gh" { <span class="cell-detail">{ "If the GitHub CLI session expired, run " }<code>{ "gh auth refresh" }</code>{ " first." }</span> }
                </div>
            }
            if !feedback.get().is_empty() { <p role="status" class="feedback">{ feedback.get() }</p> }
            if props.available && none && !props.loading {
                <EmptyState title="No GitHub accounts are connected.">
                    <p>{ "Connect an account to list the repositories, organizations and runners it can see, and to register runners without copying tokens." }</p>
                    <p>{ "No account? Add a runner with a one-hour registration token copied from the repository or organization settings on GitHub. Nothing is saved." }</p>
                    <div class="toolbar">{ connect_button(None, false) }{ token_button() }</div>
                </EmptyState>
            } else if props.available && !none {
                { table() }
            }
            <h2 class="section-heading">{ "Local account data" }</h2>
            <p class="description">{ "Profiles live in an encrypted local database whose key is in the operating system vault. Backups hold account identifiers and logins, never tokens." }</p>
            <ProfilesBackup onreload={props.onreload.clone()} disabled={waiting || !props.available} />
            if let Some(account) = renaming.get() {
                <Dialog size="sm" heading={format!("Rename {}", account.login)} primary="Save name" disabled={busy.get()} onclose={move |()| if !busy.get() { renaming.set(None) }}
                    onsubmit={let id = account.id.clone(); move |()| save(rename_account(&id, &display_name.get()), "Profile name saved")}>
                    <div class="stack">
                        <TextInput id="account-display-name" label="Local profile name" helper="Leave blank to use the GitHub login." placeholder={account.login.clone()} max={80} value={display_name.get()} onchange={move |value| display_name.set(value)} first=true />
                        <ErrorNotice error={error.get()} />
                    </div>
                </Dialog>
            }
            if !checked_access.get().is_empty() {
                <Dialog passive=true scrolling=true heading="Check GitHub access" onclose={move |()| checked_access.set(String::new())}><TokenWizard account={checked_access.get()} /></Dialog>
            }
            { step.get().map(dialog).unwrap_or_default() }
        </>
    }
}
