//! The workflow runs of a repository: what runs, and starting, cancelling and repeating it.

use std::collections::HashMap;

use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::api::*;
use crate::calls::*;
use crate::carbon::*;
use crate::dialogs::count_of;
use crate::operations::long;
use crate::overlay::*;
use crate::shared::*;
use crate::state::*;

pub const STATES: [(&str, &str); 6] = [("", "All runs"), ("queued", "Waiting"), ("in_progress", "Running"), ("success", "Succeeded"), ("failure", "Failed"), ("cancelled", "Cancelled")];

fn state_of(run: &WorkflowRun) -> String {
    let text = if run.conclusion.is_empty() { &run.status } else { &run.conclusion };
    STATES.iter().find(|(id, _)| id == text).map_or_else(|| text.replace('_', " "), |(_, name)| t(name).into())
}

/// NAME=VALUE lines.
fn inputs(text: &str) -> Result<HashMap<String, String>, String> {
    text.lines().filter(|line| !line.trim().is_empty()).map(|line| line.split_once('=').map(|(name, value)| (name.trim().to_owned(), value.to_owned())).ok_or_else(|| t("Write each input as NAME=VALUE on a line of its own.").to_owned())).collect()
}

#[derive(Properties, PartialEq)]
pub struct WorkflowsProps {
    pub profile: AttrValue,
}

#[component]
pub fn Workflows(props: &WorkflowsProps) -> Html {
    let op = use_operation();
    let repositories = use_d::<Vec<Resource>>();
    let finding = use_s(|| true);
    let repository = use_d::<String>();
    let state = use_d::<String>();
    let filter = use_d::<String>();
    let runs = use_d::<Option<Vec<WorkflowRun>>>();
    let asking = use_d::<Option<(i64, &'static str)>>();
    let starting = use_d::<bool>();
    let workflow = use_d::<String>();
    let branch = use_s(|| "main".to_owned());
    let given = use_d::<String>();
    let done = use_d::<String>();
    let profile = props.profile.clone();
    use_live(profile.clone(), move |profile, live| {
        let asked = inventory(profile, "repositories", "", "");
        go(async move {
            let found = asked.await;
            if !live.on() {
                return;
            }
            finding.quiet(false);
            match found {
                Ok(found) => repositories.set(found.into_iter().map(|item| Resource { name: item.full_name, private: Some(item.private) }).filter(|item| !item.name.is_empty()).collect()),
                Err(failure) => op.error.set(failure),
            }
        });
    });
    let load = {
        let profile = profile.clone();
        move || {
            let asked = workflow_runs(&profile, repository.get().trim(), &state.get(), 100);
            op.run(t("Reading workflow runs…"), async move {
                runs.set(Some(asked.await?));
                Ok(())
            });
        }
    };
    let change = {
        let profile = profile.clone();
        move |id: i64, action: &'static str| {
            asking.quiet(None);
            let name = repository.get();
            let (asked, again) = (change_workflow_run(&profile, &name, id, action), workflow_runs(&profile, &name, &state.get(), 100));
            op.run(t("Asking GitHub…"), async move {
                asked.await?;
                done.quiet(if action == "cancel" { t("GitHub is cancelling the run.") } else { t("GitHub runs it again.") }.into());
                runs.set(Some(again.await?));
                Ok(())
            });
        }
    };
    let dispatch = {
        let profile = profile.clone();
        move || {
            let Ok(given) = inputs(&given.get()) else { return };
            starting.quiet(false);
            let name = repository.get();
            let (asked, again) = (dispatch_workflow(&profile, &name, workflow.get().trim(), branch.get().trim(), &given), workflow_runs(&profile, &name, &state.get(), 100));
            op.run(t("Starting the workflow…"), async move {
                asked.await?;
                done.quiet(t("The workflow was started. It can take a moment to appear here.").into());
                runs.set(Some(again.await?));
                Ok(())
            });
        }
    };
    let row = |run: &WorkflowRun| {
        let (id, url) = (run.id, run.html_url.clone());
        let title = if run.display_title.is_empty() { run.name.clone() } else { run.display_title.clone() };
        let ended = !run.conclusion.is_empty();
        let mut items = vec![item(t("Open on GitHub"), move || {
            let url = url.clone();
            go(async move {
                let _ = open_url(&url).await;
            });
        })];
        if ended {
            items.push(item(t("Run again…"), move || asking.set(Some((id, "rerun")))));
            if run.conclusion == "failure" {
                items.push(item(t("Run the failed jobs again…"), move || asking.set(Some((id, "rerun-failed")))));
            }
        } else {
            items.push(item(t("Cancel…"), move || asking.set(Some((id, "cancel")))));
        }
        html! {
            <tr key={run.id}>
                <td id={format!("run-{id}")}>{ long(title) }<span class="cell-detail">{ if run.run_attempt > 1 { tr!("{0} · attempt {1}", run.name, run.run_attempt) } else { run.name.clone() } }</span></td>
                <td>{ state_of(run) }</td><td>{ long(run.head_branch.clone()) }</td><td class="os-cell">{ run.event.replace('_', " ") }</td><td class="os-cell">{ date_time(&run.created_at) }</td>
                <td><MenuButton label={t("Actions")} about={format!("run-{id}")} {items} disabled={op.is_busy()} /></td>
            </tr>
        }
    };
    let bad_inputs = inputs(&given.get()).err().unwrap_or_default();
    let table = |all: Vec<WorkflowRun>| {
        let shown: Vec<&WorkflowRun> = all.iter().filter(|run| matches(&[&run.display_title, &run.name, &run.head_branch, &run.event].map(String::as_str).join(" "), &filter.get())).collect();
        let description = tr!("The newest {0} of {1}", count_of(all.len(), "run"), repository.get()) + &shown_of(shown.len(), all.len());
        html! {
            <TableContainer title={t("Workflow runs")} {description} size="sm" head={html! { <>{ head(t("Run")) }{ head(t("Result")) }{ head(t("Branch")) }{ head_in("os-cell", t("Started by")) }{ head_in("os-cell", t("Started")) }{ head(t("Actions")) }</> }}
                toolbar={html! { <TableSearch label={t("Search workflow runs")} value={filter.get()} onchange={move |text| filter.set(text)} /> }}>
                { for shown.into_iter().map(row) }
                if all.is_empty() { <tr><td colspan="6">{ t("GitHub has no runs here.") }</td></tr> }
            </TableContainer>
        }
    };
    let submit = {
        let load = load.clone();
        move |event: SubmitEvent| {
            event.prevent_default();
            done.quiet(String::new());
            load();
        }
    };
    let ready = !repository.get().trim().is_empty();
    html! {
        <section class="stack" aria-label={t("Workflow runs")}>
            <form class="stack" aria-label={t("Choose a repository")} onsubmit={submit}>
                <div class="form-row">
                    <div class="field"><ResourcePicker id="workflow-repository" label={t("Repository")} kind="repositories" resources={repositories.get()} loading={finding.get()} value={repository.get()} onchange={move |value| { runs.quiet(None); repository.set(value); }} /></div>
                    <div class="field field--narrow"><Select id="workflow-state" label={t("Show")} value={state.get()} items={STATES.map(|(id, text)| choice(id, t(text))).to_vec()} onchange={move |value| state.set(value)} /></div>
                </div>
                <div class="toolbar">
                    <Button size="md" disabled={!ready || op.is_busy()} r#type="submit">{ t("Show runs") }</Button>
                    <Button size="md" kind="tertiary" disabled={!ready || op.is_busy()} onclick={move |_| starting.set(true)}>{ t("Start a workflow…") }</Button>
                </div>
            </form>
            if !done.get().is_empty() { <p role="status" class="feedback">{ done.get() }</p> }
            { op.status() }
            { runs.get().map(table).unwrap_or_default() }
            if starting.get() {
                <Dialog size="sm" heading={t("Start a workflow")} label={repository.get()} primary={t("Start")} disabled={workflow.get().trim().is_empty() || branch.get().trim().is_empty() || !bad_inputs.is_empty()} onclose={move |()| starting.set(false)} onsubmit={move |()| dispatch()}>
                    <div class="stack">
                        <TextInput id="workflow-file" first=true label={t("Workflow file")} value={workflow.get()} helper={t("Its file name, such as build.yml. It needs the workflow_dispatch trigger.")} onchange={move |value| workflow.set(value)} />
                        <TextInput id="workflow-branch" label={t("Branch or tag")} value={branch.get()} onchange={move |value| branch.set(value)} />
                        <div class="cds--form-item">
                            <label for="workflow-inputs" class="cds--label">{ t("Inputs, one NAME=VALUE on each line (optional)") }</label>
                            <textarea id="workflow-inputs" class="cds--text-area" rows="4" spellcheck="false" aria-describedby="workflow-inputs-error" value={given.get()} oninput={move |event: InputEvent| given.set(event.target_unchecked_into::<web_sys::HtmlTextAreaElement>().value())} />
                            <span id="workflow-inputs-error" role="status" class="helper">{ bad_inputs }</span>
                        </div>
                    </div>
                </Dialog>
            }
            if let Some((id, action)) = asking.get() {
                <Dialog size="sm" danger={action == "cancel"} heading={match action { "cancel" => t("Cancel this run?"), "rerun" => t("Run it again?"), _ => t("Run the failed jobs again?") }} primary={if action == "cancel" { t("Cancel the run") } else { t("Run again") }} secondary={t("Back")}
                    onclose={move |()| asking.set(None)} onsubmit={move |()| change(id, action)}>
                    <p>{ if action == "cancel" { t("Its running and waiting jobs end.") } else { t("GitHub uses the same commit and the runners that are free now.") } }</p>
                </Dialog>
            }
        </section>
    }
}
