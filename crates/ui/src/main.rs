//! The Desktop window's interface: the frame around every view, and which one is shown.

mod accounts;
mod api;
mod calls;
mod carbon;
mod care;
mod computers;
mod dialogs;
mod inventory;
mod operations;
mod overlay;
mod runners;
mod settings;
mod setup;
mod shared;
mod signin;
mod state;
mod updates;

use std::pin::Pin;

use gloo::events::EventListener;
use wasm_bindgen::JsValue;
use web_sys::MediaQueryList;
use yew::prelude::*;

use accounts::Accounts;
use api::*;
use calls::*;
use carbon::*;
use computers::*;
use inventory::Inventory;
use operations::Operations;
use overlay::*;
use runners::LocalRunners;
use shared::*;
use state::*;
use updates::Updates;

struct View {
    id: &'static str,
    group: &'static str,
    title: &'static str,
    icon: &'static Icon,
    description: &'static str,
}

/// Everyday places first, then what is set up once.
static VIEWS: [View; 6] = [
    View { id: "local", group: "Manage", title: "Runners", icon: &LIST_BOXES, description: "Runners installed on this computer. Open one to see its jobs, logs and settings." },
    View { id: "computers", group: "Manage", title: "Computers", icon: &SERVER_PROXY, description: "Manage the runners of your other computers from here, over SSH." },
    View { id: "runners", group: "Manage", title: "Runners on GitHub", icon: &CLOUD, description: "Every runner of a repository or organization, on any computer, as GitHub reports it." },
    View { id: "accounts", group: "Settings", title: "Accounts", icon: &USER_MULTIPLE, description: "GitHub accounts this app may use. Tokens and keys stay in the operating system vault." },
    View { id: "operations", group: "Settings", title: "Health and backup", icon: &DASHBOARD, description: "Check this computer, take over a runner set up by hand, and back up the runner setup." },
    View { id: "updates", group: "Settings", title: "Application updates", icon: &RENEW, description: "Signed releases of this application." },
];

fn hash() -> String {
    window().location().hash().unwrap_or_default()
}

/// #view, or #local/NAME for one runner's page.
fn view_from(hash: &str) -> &'static str {
    let id = hash.trim_start_matches('#').split('/').next().unwrap_or_default();
    VIEWS.iter().find(|view| view.id == id).map_or("local", |view| view.id)
}

fn runner_from_hash() -> String {
    let hash = hash();
    let Some(name) = hash.strip_prefix("#local/") else { return String::new() };
    let state = window().history().and_then(|history| history.state()).unwrap_or(JsValue::NULL);
    // A page of a runner on another computer than the chosen one: a runner here may have the same name.
    let computer = js_sys::Reflect::get(&state, &"computer".into()).ok().and_then(|computer| computer.as_string()).unwrap_or_default();
    if computer != current_address() {
        return String::new();
    }
    js_sys::decode_uri_component(name).map(Into::into).unwrap_or_default()
}

const THEME: &str = "grm.theme";
const THEMES: [(&str, &str); 3] = [("system", "Match system"), ("light", "Light"), ("dark", "Dark")];

fn stored_theme() -> &'static str {
    let stored = storage().and_then(|storage| storage.get_item(THEME).ok()?).unwrap_or_default();
    THEMES.iter().find(|(id, _)| *id == stored).map_or("system", |(id, _)| id)
}

fn system_dark() -> Option<MediaQueryList> {
    window().match_media("(prefers-color-scheme: dark)").ok()?
}

/// The CSS theme follows data-theme on <html>; the native window background follows too, so resizing and window gaps
/// never show the other theme's colour.
fn apply_theme(choice: &str) {
    if let Some(root) = document().document_element() {
        let _ = if choice == "system" { root.remove_attribute("data-theme") } else { root.set_attribute("data-theme", choice) };
    }
    let dark = choice == "dark" || (choice == "system" && system_dark().is_some_and(|query| query.matches()));
    go(async move {
        let _ = dark_window(dark).await;
    });
}

#[component]
fn App() -> Html {
    let theme = use_s(stored_theme);
    let about = use_d::<bool>();
    let update_available = use_d::<bool>();
    let update_request = use_d::<usize>();
    let view = use_s(|| view_from(&hash()));
    let runner = use_s(runner_from_hash);
    let computers = use_s(stored_computers);
    let names = use_s(stored_names);
    let changing = use_s(is_changing);
    let computer = use_d::<String>();
    let connect_request = use_d::<usize>();
    let version = use_d::<String>();
    let profiles = use_d::<Vec<Account>>();
    let profile = use_d::<String>();
    let error = use_d::<String>();
    let reading = use_s(|| true);
    let add_runner = use_d::<Option<bool>>(); // asks for the Add dialog; true starts with a token

    use_effect_with(theme.get(), |theme| {
        let theme = *theme;
        apply_theme(theme);
        if let Some(storage) = storage() {
            // Without it the preference stays for this session.
            let _ = if theme == "system" { storage.remove_item(THEME) } else { storage.set_item(THEME, theme) };
        }
        let changed = system_dark().filter(|_| theme == "system").map(|query| EventListener::new(&query, "change", |_| apply_theme("system")));
        move || drop(changed)
    });
    // Each view is a history entry, so Back and Forward move between views.
    let navigate = move |next: &'static str, name: String| {
        let wanted = if name.is_empty() { format!("#{next}") } else { format!("#{next}/{}", String::from(js_sys::encode_uri_component(&name))) };
        let state = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&state, &"computer".into(), &current_address().into());
        if let Ok(history) = window().history() {
            let _ = if hash() == wanted { history.replace_state_with_url(&state, "", Some(&wanted)) } else { history.push_state_with_url(&state, "", Some(&wanted)) };
        }
        view.quiet(next);
        runner.set(name);
    };
    let show = move |next: &'static str| {
        add_runner.quiet(None);
        connect_request.quiet(0); // else every later visit would ask again
        navigate(next, String::new());
    };
    let open_updates = move || {
        return_focus_to_heading();
        about.quiet(false);
        update_request.quiet(update_request.get() + 1);
        navigate("updates", String::new());
    };
    use_effect_with((), move |()| {
        let asked = EventListener::new(&window(), "application:update-check", move |_| open_updates());
        let moved = EventListener::new(&window(), "popstate", move |_| {
            add_runner.quiet(None);
            connect_request.quiet(0);
            view.quiet(view_from(&hash()));
            runner.set(runner_from_hash());
        });
        let watched = watch(Told::Changing, move || changing.set(is_changing()));
        go(async move {
            if let Ok(read) = calls::version().await {
                version.set(read);
            }
        });
        move || drop((asked, moved, watched))
    });
    // Opening or leaving a runner replaces the page, and the control that was pressed is gone.
    let shown_runner = use_s(|| runner.get());
    use_effect_with((runner.get(), view.get()), move |(runner, view)| {
        if shown_runner.get() == *runner {
            return;
        }
        shown_runner.quiet(runner.clone());
        if *view == "local" {
            if let Ok(Some(main)) = document().query_selector("main") {
                main.set_scroll_top(0);
            }
            focus_heading();
        }
    });
    use_effect_with(computers.get(), |computers| store_computers(computers));
    use_effect_with(names.get(), |names| store_names(names));
    // Every view of a computer is mounted anew for the next one, so nothing from the last stays on screen.
    let choose = move |address: String| {
        select_computer(&address, &name_of(names, &address));
        add_runner.quiet(None);
        computer.set(address);
        if !runner.get().is_empty() {
            navigate("local", String::new());
        }
    };
    let rename = move |(address, name): (String, String)| {
        names.change(|names| {
            if name.is_empty() || name == address { names.remove(&address) } else { names.insert(address.clone(), name.clone()) };
        });
        if address == computer.get() {
            select_computer(&address, if name.is_empty() { &address } else { &name });
        }
    };
    let load_profiles = move || -> Pin<Box<dyn Future<Output = ()>>> {
        error.quiet(String::new());
        reading.set(true);
        Box::pin(async move {
            match calls::accounts().await {
                Ok(updated) => {
                    let usable: Vec<&Account> = updated.iter().filter(|account| !account.legacy()).collect();
                    let selected = profile.get();
                    let only = if usable.len() == 1 { usable.first() } else { None };
                    let next = usable.iter().find(|account| account.id == selected).or_else(|| usable.iter().find(|account| account.default)).or(only);
                    profile.quiet(next.map(|account| account.id.clone()).unwrap_or_default());
                    profiles.quiet(updated);
                }
                Err(failure) => error.quiet(failure),
            }
            reading.set(false);
        })
    };
    use_effect_with((), move |()| go(load_profiles()));

    let (current, current_version, chosen) = (view.get(), version.get(), profile.get());
    let usable: Vec<Account> = profiles.get().into_iter().filter(|account| !account.legacy()).collect();
    let label_of = |account: &Account| {
        let twice = usable.iter().filter(|other| other.login == account.login).count() > 1;
        if twice { format!("{} · {}", account.label(), account.id.chars().take(8).collect::<String>()) } else { account.label() }
    };
    let connect = move || {
        connect_request.quiet(1);
        navigate("accounts", String::new());
    };
    let show_add = move |token: bool| {
        add_runner.quiet(Some(token));
        navigate("local", String::new());
    };
    let page = VIEWS.iter().find(|item| item.id == current).unwrap_or(&VIEWS[0]);
    let description = if current == "local" || current == "operations" { page.description.replace("this computer", &here()) } else { page.description.to_owned() };
    let address = computer.get();
    let brand = |size: &'static str| html! { <img src="/grm.svg" width={size} height={size} alt="" /> };
    let theme_items: Vec<Entry> = THEMES.iter().map(|(id, text)| Entry::Choice { label: (*text).into(), chosen: *id == theme.get(), onclick: Callback::from(move |()| theme.set(id)) }).collect();
    let nav = |group: &'static str| html! {
        <div key={group} class="nav-group" role="group" aria-labelledby={format!("nav-{group}")}>
            <span id={format!("nav-{group}")} class="nav-group__label">{ group }</span>
            { for VIEWS.iter().filter(|item| item.group == group).map(|item| html! {
                <button key={item.id} type="button" title={item.title} aria-current={(item.id == current).then_some("page")} onclick={move |_| show(item.id)}>{ icon(item.icon, "16", "") }<span class="nav-label">{ item.title }</span></button>
            }) }
        </div>
    };
    let content = || match current {
        "updates" | "computers" => Html::default(),
        "accounts" => html! {
            <Accounts profiles={profiles.get()} current={chosen.clone()} loading={reading.get()} available={error.get().is_empty()} onreload={Callback::from(move |()| load_profiles())} connect={connect_request.get()}
                onselect={move |id| profile.set(id)} onadd={move |()| show_add(true)} />
        },
        "operations" => html! { <Operations key={address.clone()} profiles={usable.clone()} profile={chosen.clone()} /> },
        "local" => html! {
            <LocalRunners key={address.clone()} profiles={usable.clone()} profile={chosen.clone()} add={add_runner.get()} onconnect={move |()| connect()} name={runner.get()} onopen={move |name| navigate("local", name)} />
        },
        _ if !chosen.is_empty() => html! { <Inventory key={chosen.clone()} profile={chosen.clone()} /> },
        _ => html! {
            <EmptyState title="Choose an account">
                <p>{ if usable.is_empty() { "Connect a GitHub account in Accounts to see what it can access on GitHub." } else { "Choose the GitHub account to use in the bar at the top of the window." } }</p>
                if usable.is_empty() {
                    <div class="toolbar">
                        <Button size="md" onclick={move |_| connect()}>{ "Connect GitHub account" }</Button>
                        <Button size="md" kind="tertiary" onclick={move |_| show_add(true)}>{ "Add runner with a token" }</Button>
                    </div>
                }
            </EmptyState>
        },
    };
    let mut switcher: Vec<Choice> = usable.iter().map(|account| choice(account.id.clone(), label_of(account))).collect();
    if chosen.is_empty() {
        switcher.insert(0, choice("", "Choose an account"));
    }
    let on_page = !runner.get().is_empty();
    html! {
        <div class="shell">
            <header class="topbar">
                <span class="app-brand">{ brand("24") }<span class="app-brand__name">{ "GitHub Runner Manager" }</span></span>
                <div class="topbar-actions">
                    if !computers.get().is_empty() {
                        <Select id="computer" class="account-switcher" size="sm" inline=true label="Computer" value={address.clone()} disabled={changing.get()} title={if changing.get() { "Wait for the current change to finish".into() } else { address.clone() }}
                            items={[choice("", "This computer")].into_iter().chain(computers.get().into_iter().map(|address| { let name = name_of(names, &address); choice(address, name) })).collect::<Vec<_>>()} onchange={choose} />
                    }
                    if !usable.is_empty() { <Select id="profile" class="account-switcher" size="sm" inline=true label="GitHub account" value={chosen.clone()} items={switcher} onchange={move |id| profile.set(id)} /> }
                    if update_available.get() { <Button kind="ghost" size="sm" onclick={move |_| show("updates")}>{ "Update available" }</Button> }
                    <MenuButton label="Theme" items={theme_items} />
                    <Button kind="ghost" size="sm" onclick={move |_| about.set(true)}>{ "About" }</Button>
                </div>
            </header>
            if about.get() {
                <Dialog passive=true size="sm" heading="GitHub Runner Manager" onclose={move |()| about.set(false)}>
                    <div class="stack">
                        <div class="app-brand">{ brand("48") }<p>{ if current_version.is_empty() { "Development preview".into() } else { format!("Version {current_version}") } }</p></div>
                        <p>{ "Independent open-source application for managing GitHub Actions self-hosted runners on github.com repositories and organizations." }</p>
                        <div><Button size="sm" kind="tertiary" onclick={move |_| open_updates()}>{ "Check for updates" }</Button></div>
                    </div>
                </Dialog>
            }
            <nav class="navigation" aria-label="Workspace">
                { nav("Manage") }
                { nav("Settings") }
                <span class="release-channel">{ if current_version.is_empty() || current_version == "development" { "Development preview".into() } else { format!("Development preview · {current_version}") } }</span>
            </nav>
            <main class="workspace">
                <header class="page-header">
                    if on_page { <nav aria-label="Breadcrumb"><ol class="cds--breadcrumb cds--breadcrumb--no-trailing-slash"><li class="cds--breadcrumb-item"><a class="cds--link" href="#local">{ "Runners" }</a></li></ol></nav> }
                    <h1 tabindex="-1">{ if on_page { runner.get() } else { page.title.into() } }</h1>
                    if !on_page { <p class="description">{ description }</p> }
                    if current == "runners" { <div class="toolbar"><Button size="md" onclick={move |_| show_add(false)}>{ "Add runner" }</Button></div> }
                </header>
                <ErrorNotice error={error.get()} title="Local storage unavailable" />
                <div hidden={current != "updates"}><Updates current={current_version} request={update_request.get()} available={update_available} /></div>
                <div hidden={current != "computers"}>
                    <Computers visible={current == "computers"} {computers} {names} list={computers.get()} shown_names={names.get()} current={address.clone()} changing={changing.get()} account={chosen.clone()}
                        onrename={rename} onchoose={choose} onupdates={move |()| open_updates()} onrunners={move |address| { choose(address); show("local"); }} />
                </div>
                { content() }
            </main>
        </div>
    }
}

fn main() {
    apply_theme(stored_theme());
    follow_presses();
    if let Some(root) = document().get_element_by_id("root") {
        yew::Renderer::<App>::with_root(root).render();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_a_view() {
        assert_eq!([view_from("#computers"), view_from("#local/a"), view_from("#gone"), view_from("")], ["computers", "local", "local", "local"]);
    }
}
