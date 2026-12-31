//! Tools for jobs, who may manage runners, what was changed, and all runners in one file.

use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::dialogs::count_of;
use crate::operations::{SimpleTable, long};
use crate::overlay::*;
use crate::shared::*;
use crate::state::*;

const TOOLS: [(&str, &str); 5] = [("node", "Node.js"), ("python", "Python"), ("go", "Go"), ("java", "Java"), ("dotnet", ".NET")];

/// What can be done with a tool: its name in a request, for people, and whether it needs a version.
pub const TOOL_ACTIONS: [(&str, &str, bool); 6] = [
    ("install", "Install a version", true),
    ("update", "Update to the newest allowed version", false),
    ("pin", "Limit updates to a version", false),
    ("rollback", "Undo the last update", false),
    ("repair", "Download a version again", true),
    ("remove", "Remove a version", true),
];

fn tool_name(tool: &str) -> String {
    TOOLS.iter().find(|(id, _)| *id == tool).map_or(tool, |(_, name)| name).into()
}

#[component]
fn ToolchainPanel() -> Html {
    let op = use_operation();
    let state = use_d::<Toolchains>();
    let names = use_d::<Vec<String>>();
    let action = use_s(|| "install".to_owned());
    let tool = use_s(|| "node".to_owned());
    let version = use_d::<String>();
    let offered = use_d::<Vec<String>>();
    let picked = use_d::<Vec<String>>();
    let every = use_d::<bool>();
    let copy = use_d::<bool>();
    let purge = use_d::<bool>();
    let filter = use_d::<String>();
    let asking = use_d::<bool>();
    use_live((), move |(), live| {
        go(async move {
            let (read, runners) = (toolchains().await, local_runners("").await);
            if !live.on() {
                return;
            }
            match read {
                Ok(read) => state.set(read),
                Err(failure) => op.error.set(failure),
            }
            names.set(runners.unwrap_or_default().into_iter().filter(|runner| runner.record.installed).map(|runner| runner.record.request.name).collect());
        });
    });
    use_live(tool.get(), move |tool, live| {
        offered.set(Vec::new());
        let asked = tool_versions(tool);
        go(async move {
            // A version can be typed without the list.
            let found = asked.await.unwrap_or_default();
            if live.on() {
                offered.set(found);
            }
        });
    });
    let (does, _, needs) = TOOL_ACTIONS.into_iter().find(|(id, ..)| *id == action.get()).unwrap_or(TOOL_ACTIONS[0]);
    let takes_version = does != "rollback";
    let ready = (every.get() || !picked.get().is_empty()) && (!needs || !version.get().trim().is_empty());
    let run = move || {
        asking.set(false);
        let wanted = ToolRequest {
            action: does.into(),
            tool: tool.get(),
            spec: if takes_version { version.get().trim().into() } else { String::new() },
            runners: if every.get() { Vec::new() } else { picked.get() },
            copy: does == "install" && copy.get(),
            purge: does == "remove" && purge.get(),
        };
        let asked = change_toolchain(&wanted);
        op.run(t("Changing the tools…"), async move {
            state.set(asked.await?);
            Ok(())
        });
    };
    let now = state.get();
    let limit = |at: &ToolAt| now.pins.iter().find(|pin| pin.runner == at.runner && pin.tool == at.tool).map(|pin| pin.spec.clone()).unwrap_or_else(|| t("None").into());
    let rows: Vec<[String; 5]> = now.attached.iter().map(|at| [at.runner.clone(), tool_name(&at.tool), at.version.clone(), if at.mode == "copy" { t("Own copy") } else { t("Shared") }.into(), limit(at)]).collect();
    let shown: Vec<Vec<Html>> = rows.iter().filter(|row| matches(&row.join(" "), &filter.get())).map(|row| row.iter().map(|cell| long(cell.clone())).collect()).collect();
    let newest = offered.get().iter().take(6).cloned().collect::<Vec<_>>().join(", ");
    let example = if ["node", "java"].contains(&tool.get().as_str()) { t("An exact version, a beginning such as 22, latest or lts.") } else { t("An exact version, a beginning such as 3.13, or latest.") };
    let helper = if newest.is_empty() { example.to_owned() } else { tr!("{0} Offered now: {1}.", example, newest) };
    html! {
        <div class="stack">
            <p>{ t("Tools come from their publishers, are checked, and are ready before a job asks for them, so setup actions don’t download them again.") }</p>
            if !rows.is_empty() { <TableSearch label={t("Search tools")} value={filter.get()} onchange={move |text| filter.set(text)} /> }
            <SimpleTable title={t("Tools of the runners")} headers={vec![t("Runner"), t("Tool"), t("Version"), t("Kept as"), t("Update limit")]} rows={shown}
                empty={if rows.is_empty() { t("No tools are installed for a runner.") } else { t("No tools match.") }} />
            <section class="ops-panel" aria-label={t("Change tools")}>
                <h2 class="section-heading">{ t("Change tools") }</h2>
                <Select id="tool-action" label={t("What to do")} value={action.get()} items={TOOL_ACTIONS.map(|(id, text, _)| choice(id, t(text))).to_vec()} onchange={move |value| action.set(value)} />
                <Select id="tool-name" label={t("Tool")} value={tool.get()} items={TOOLS.map(|(id, text)| choice(id, text)).to_vec()} onchange={move |value| tool.set(value)} />
                if takes_version {
                    <TextInput id="tool-version" label={match does { "pin" => t("Version or beginning (empty: no limit)"), "update" => t("Version (empty: the newest allowed)"), _ => t("Version") }} value={version.get()} {helper} onchange={move |value| version.set(value)} />
                }
                { checkbox_group(t("Runners"), html! {
                    <>
                        <Checkbox id="tool-every" label={html! { t("Every runner (administrators)") }} checked={every.get()} onchange={move |on| every.set(on)} />
                        if !every.get() {
                            { for names.get().iter().map(|name| {
                                let (id, on) = (name.clone(), picked.get().contains(name));
                                html! { <Checkbox key={name.clone()} id={format!("tool-{name}")} label={html! { name.clone() }} checked={on} onchange={move |on| picked.change(|picked| *picked = toggled(picked, &id, on))} /> }
                            }) }
                        }
                    </>
                }) }
                if does == "install" { <Checkbox id="tool-copy" label={html! { t("Give each runner its own copy that jobs can change") }} checked={copy.get()} onchange={move |on| copy.set(on)} /> }
                if does == "remove" { <Checkbox id="tool-purge" label={html! { t("Also delete the shared copy when no runner uses it") }} checked={purge.get()} onchange={move |on| purge.set(on)} /> }
                <div><Button size="sm" disabled={!ready || op.is_busy()} onclick={move |_| if ["remove", "rollback"].contains(&does) { asking.set(true) } else { run() }}>{ t("Apply") }</Button></div>
                { op.status() }
            </section>
            if asking.get() {
                <Dialog danger=true size="sm" heading={tr!("Remove {0}{1}?", tool_name(&tool.get()), on_computer())} primary={t("Remove")} onclose={move |()| asking.set(false)} onsubmit={move |()| run()}>
                    <p>{ t("Jobs that ask for this version download it again, or fail if they rely on it being there.") }</p>
                </Dialog>
            }
            if !now.history.is_empty() {
                <SimpleTable title={t("Tool history")} headers={vec![t("When"), t("Change"), t("Runner"), t("Tool"), t("Version")]} rows={now.history.iter().rev().take(50).map(|event| vec![
                    long(date_time(&event.time)), long(event.action.clone()), long(event.runner.clone()), long(tool_name(&event.tool)),
                    long([&event.from, &event.to].into_iter().filter(|text| !text.is_empty()).cloned().collect::<Vec<_>>().join(" → ")),
                ]).collect::<Vec<_>>()} />
            }
        </div>
    }
}

pub const ROLES: [(&str, &str, &str); 4] = [
    ("operator", "Operator", "starts, stops, repairs and updates every runner, and reads its logs"),
    ("auditor", "Auditor", "reads the logs of every runner and the audit trail"),
    ("admin", "Administrator", "does everything on every runner, and manages roles"),
    ("viewer", "Viewer", "only sees the list, which needs no role; written down for your policy"),
];

#[component]
fn RolesPanel() -> Html {
    let op = use_operation();
    let policy = use_d::<Option<AccessPolicy>>();
    let role = use_s(|| "operator".to_owned());
    let kind = use_s(|| "user".to_owned());
    let name = use_d::<String>();
    let revoking = use_d::<Option<AccessGrant>>();
    let change = move |action: &'static str, grant: AccessGrant| {
        revoking.quiet(None);
        let asked = access(action, &grant.role, &grant.kind, &grant.name);
        op.run(if action == "list" { t("Reading roles…") } else { t("Changing roles…") }, async move {
            policy.set(Some(asked.await?));
            if action == "grant" {
                name.set(String::new());
            }
            Ok(())
        });
    };
    let title = |role: &str| ROLES.iter().find(|(id, ..)| *id == role).map_or(role.to_owned(), |(_, name, _)| t(name).into());
    let rows = |grants: &[AccessGrant]| grants.iter().map(|grant| {
        let (asked, who) = (grant.clone(), format!("{} {}", grant.kind, grant.name));
        vec![long(grant.name.clone()), long(if grant.kind == "group" { t("Group") } else { t("User") }), long(title(&grant.role)),
            html! { <Button size="sm" kind="ghost" disabled={op.is_busy()} onclick={move |_| revoking.set(Some(asked.clone()))}>{ t("Take back") }<span class="cds--visually-hidden">{ tr!(" from {0}", who) }</span></Button> }]
    }).collect::<Vec<_>>();
    html! {
        <div class="stack">
            <p>{ t("Without a role, people manage only the runners they set up themselves. A role reaches the runners of everyone on this computer.") }</p>
            <dl class="details-list">{ for ROLES.iter().map(|(_, name, what)| html! { <><dt>{ t(name) }</dt><dd>{ t(what) }</dd></> }) }</dl>
            if let Some(policy) = policy.get() {
                <SimpleTable title={t("Given roles")} headers={vec![t("Name"), t("Kind"), t("Role"), t("Change")]} rows={rows(&policy.grants)} empty={t("No roles are given.")} />
            }
            <div><Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={move |_| change("list", AccessGrant::default())}>{ if policy.get().is_some() { t("Read again") } else { t("Show given roles") } }</Button></div>
            <section class="ops-panel" aria-label={t("Give a role")}>
                <h2 class="section-heading">{ t("Give a role") }</h2>
                <Select id="role" label={t("Role")} value={role.get()} items={ROLES.map(|(id, text, _)| choice(id, t(text))).to_vec()} onchange={move |value| role.set(value)} />
                <Select id="role-kind" label={t("Who")} value={kind.get()} items={vec![choice("user", t("A user of this computer")), choice("group", t("A group of this computer"))]} onchange={move |value| kind.set(value)} />
                <TextInput id="role-name" label={if kind.get() == "group" { t("Group name") } else { t("User name") }} value={name.get()} onchange={move |value| name.set(value)} />
                <div><Button size="sm" disabled={op.is_busy() || name.get().trim().is_empty()} onclick={move |_| change("grant", AccessGrant { role: role.get(), kind: kind.get(), name: name.get().trim().into(), id: String::new() })}>{ t("Give role") }</Button></div>
                { op.status() }
            </section>
            if let Some(grant) = revoking.get() {
                <Dialog danger=true size="sm" heading={tr!("Take {0} back from {1}{2}?", title(&grant.role), grant.name, on_computer())} primary={t("Take back")} onclose={move |()| revoking.set(None)} onsubmit={move |()| change("revoke", grant.clone())}>
                    <p>{ t("They then manage only the runners they set up themselves.") }</p>
                </Dialog>
            }
        </div>
    }
}

#[component]
fn AuditPanel() -> Html {
    let op = use_operation();
    let entries = use_d::<Option<Vec<AuditEntry>>>();
    let report = use_d::<Option<AuditReport>>();
    let saved = use_d::<String>();
    let filter = use_d::<String>();
    let result = use_d::<String>();
    let read = move |_| {
        let asked = audit("list", 1000);
        op.run(t("Reading the audit trail…"), async move {
            entries.set(Some(decode(&asked.await?)?));
            Ok(())
        });
    };
    let check = move |_| {
        let asked = audit("verify", 0);
        op.run(t("Checking the audit trail…"), async move {
            report.set(Some(decode(&asked.await?)?));
            Ok(())
        });
    };
    let save = move |_| {
        let asked = audit("export", 0);
        op.run(t("Saving the audit trail…"), async move {
            let path = save_audit(&asked.await?).await?;
            saved.set(if path.is_empty() { path } else { tr!("Saved to {0}.", path) });
            Ok(())
        });
    };
    let row = |entry: &AuditEntry| [date_time(&entry.time), entry.actor.clone(), entry.op.clone(), entry.runner.clone(), if entry.error.is_empty() { entry.detail.clone() } else { entry.error.clone() }, entry.result.clone()];
    html! {
        <div class="stack">
            <p>{ t("Every change this app makes as an administrator, with who asked and how it ended. The entries form a chain, so a check finds one that was edited, removed or moved.") }</p>
            <div class="toolbar">
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={read}>{ if entries.get().is_some() { t("Read again") } else { t("Read the audit trail") } }</Button>
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={check}>{ t("Check the chain") }</Button>
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={save}>{ t("Save to a file…") }</Button>
            </div>
            if !saved.get().is_empty() { <p role="status" class="feedback">{ saved.get() }</p> }
            if let Some(report) = report.get() {
                if report.ok {
                    { notice("success", t("The audit trail is unchanged"), tr!("{0} entries. Keep this value elsewhere to notice a rewritten trail later: {1}", report.entries, report.head)) }
                } else {
                    { notice("error", t("The audit trail was changed"), report.problem) }
                }
            }
            { op.status() }
            if let Some(entries) = entries.get() {
                <div class="toolbar">
                    <TableSearch label={t("Search the audit trail")} value={filter.get()} onchange={move |text| filter.set(text)} />
                    { table_filter("audit-result", t("Filter by result"), result.get(), vec![choice("", t("All results")), choice("ok", t("Done")), choice("failed", t("Failed"))], move |value| result.set(value)) }
                </div>
                <SimpleTable title={t("Audit trail")} headers={vec![t("When"), t("Who"), t("Change"), t("Runner"), t("Details"), t("Result")]} empty={if entries.is_empty() { t("The audit trail is empty.") } else { t("No entries match.") }}
                    rows={entries.iter().filter(|entry| result.get().is_empty() || entry.result == result.get()).map(row).filter(|row| matches(&row.join(" "), &filter.get())).take(200)
                        .map(|row| row.into_iter().map(long).collect()).collect::<Vec<_>>()} />
                if entries.len() > 200 { <p class="helper">{ t("The table shows the first 200 that match. Search to find others, or save them all to a file.") }</p> }
            }
        </div>
    }
}

#[derive(Properties, PartialEq)]
struct FleetPanelProps {
    profile: AttrValue,
}

#[component]
fn FleetPanel(props: &FleetPanelProps) -> Html {
    let op = use_operation();
    let text = use_d::<String>();
    let plan = use_d::<Option<Vec<FleetChange>>>();
    let outcome = use_d::<(String, bool)>(); // what happened, and whether it failed
    let force = use_d::<bool>();
    let asking = use_d::<bool>();
    let edit = move |next: String| {
        plan.quiet(None);
        outcome.quiet(Default::default());
        text.set(next);
    };
    let open = move |_| op.run(t("Opening…"), async move {
        let read = open_fleet().await?;
        if !read.is_empty() {
            edit(read);
        }
        Ok(())
    });
    let export = move |_| op.run(t("Reading the runners…"), async move {
        edit(plan_fleet("").await?.file);
        Ok(())
    });
    let save = move |_| op.run(t("Saving…"), async move {
        let path = save_fleet(&text.get()).await?;
        outcome.set((if path.is_empty() { path } else { tr!("Saved to {0}.", path) }, false));
        Ok(())
    });
    let compare = move |_| op.run(t("Comparing…"), async move {
        outcome.quiet(Default::default());
        plan.set(Some(plan_fleet(&text.get()).await?.plan));
        Ok(())
    });
    let profile = props.profile.clone();
    let apply = move || {
        asking.set(false);
        let asked = apply_fleet(&text.get(), &profile, force.get());
        op.run(t("Applying the file…"), async move {
            let done = asked.await?;
            plan.quiet(Some(done.plan));
            outcome.set(if done.error.is_empty() { (t("The runners match the file.").into(), false) } else { (done.error, true) });
            Ok(())
        });
    };
    let changes = plan.get().unwrap_or_default();
    let pending = changes.iter().filter(|change| change.action != "unchanged").count();
    let conflict = changes.iter().any(|change| change.action == "conflict");
    let removed: Vec<String> = changes.iter().filter(|change| change.action == "remove").map(|change| change.runner.clone()).collect();
    let action = |action: &str| match action {
        "add" => t("Add"),
        "reconfigure" => t("Change"),
        "remove" => t("Remove"),
        "conflict" => t("Can’t be done"),
        _ => t("No change"),
    };
    let (told, failed) = outcome.get();
    let empty = text.get().trim().is_empty();
    html! {
        <div class="stack">
            <p>{ t("One JSON or YAML file describes every runner of a computer. Compare it with the runners there, then apply the difference.") }</p>
            <div class="toolbar">
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={open}>{ t("Open a file…") }</Button>
                <Button size="sm" kind="tertiary" disabled={op.is_busy()} onclick={export}>{ t("Start from the present runners") }</Button>
                <Button size="sm" kind="tertiary" disabled={op.is_busy() || empty} onclick={save}>{ t("Save to a file…") }</Button>
            </div>
            <div class="cds--form-item">
                <label for="fleet-text" class="cds--label">{ t("Fleet file") }</label>
                <textarea id="fleet-text" class="cds--text-area log-view" rows="14" spellcheck="false" value={text.get()} oninput={move |event: InputEvent| edit(event.target_unchecked_into::<web_sys::HtmlTextAreaElement>().value())} />
            </div>
            <div><Button size="sm" kind="secondary" disabled={op.is_busy() || empty} onclick={compare}>{ t("Compare") }</Button></div>
            { op.status() }
            if !told.is_empty() { if failed { <ErrorNotice error={told} /> } else { <p role="status" class="feedback">{ told }</p> } }
            if plan.get().is_some() {
                <SimpleTable title={t("Differences")} headers={vec![t("Runner"), t("Change"), t("Details")]} empty={t("The file lists no runners.")}
                    rows={changes.iter().map(|change| vec![long(change.runner.clone()), long(action(&change.action)), long(change.detail.clone())]).collect::<Vec<_>>()} />
                if conflict {
                    <p>{ t("A runner that would have to be set up again is not changed by a file. Resolve this first; nothing is applied until then.") }</p>
                } else if !is_here() {
                    <p>{ t("Applying works on this computer only. Run ghrunner fleet apply there.") }</p>
                } else if pending > 0 {
                    <Checkbox id="fleet-force" label={html! { t("Cancel running jobs instead of stopping") }} checked={force.get()} onchange={move |on| force.set(on)} />
                    <div><Button size="sm" disabled={op.is_busy()} onclick={move |_| asking.set(true)}>{ tr!("Apply {0}…", count_of(pending, "change")) }</Button></div>
                }
            }
            if asking.get() {
                <Dialog size="sm" danger={!removed.is_empty()} heading={tr!("Apply {0}?", count_of(pending, "change"))} primary={t("Apply")} onclose={move |()| asking.set(false)} onsubmit={move |()| apply()}>
                    if !removed.is_empty() { <p>{ tr!("This removes {0}.", removed.join(", ")) }</p> }
                    if force.get() { <p>{ t("Running jobs of the runners it changes are cancelled.") }</p> }
                    <p>{ authorizes() }</p>
                </Dialog>
            }
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct ToolsProps {
    pub profile: AttrValue,
}

#[component]
pub fn Tools(props: &ToolsProps) -> Html {
    let tab = use_d::<usize>();
    // Each panel reads when it is first opened.
    let opened = use_s(|| vec![0usize]);
    let onchange = move |index: usize| {
        if !opened.get().contains(&index) {
            opened.change(|opened| opened.push(index));
        }
        tab.set(index);
    };
    let panel = |index: usize, content: Html| if opened.get().contains(&index) { content } else { Html::default() };
    html! {
        <Tabs label={t("Tools and access")} titles={vec![t("Tools for jobs").into(), t("Roles").into(), t("Audit trail").into(), t("Fleet file").into()]} selected={tab.get()} {onchange}
            panels={vec![panel(0, html! { <ToolchainPanel /> }), panel(1, html! { <RolesPanel /> }), panel(2, html! { <AuditPanel /> }), panel(3, html! { <FleetPanel profile={props.profile.clone()} /> })]} />
    }
}
