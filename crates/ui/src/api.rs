//! What the page asks the application. Each call is a POST to the shell, which runs it on this computer or, through
//! OnComputer, on another one.

use crate::i18n::{t, tr};
use std::cell::{Cell, RefCell};
use std::future::{Future, poll_fn};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Poll, Waker};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

macro_rules! types {
    ($($(#[$meta:meta])* $name:ident { $($(#[$field:meta])* $key:ident: $kind:ty),* $(,)? })*) => {$(
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
        #[serde(default)]
        pub struct $name { $($(#[$field])* pub $key: $kind),* }
    )*};
}

types! {
    Account { id: String, login: String, github_id: i64, host: String, method: String, display_name: String, default: bool }
    Owner { login: String, id: i64 }
    AppInstallation { id: i64, account: Owner, target_type: String, repository_selection: String }
    AppInfo { id: i64, slug: String, name: String }
    AppChoice { app: AppInfo, installations: Vec<AppInstallation> }
    DevicePrompt { id: String, user_code: String, expires_at: String }
    CliSession { host: String, login: String, state: String, active: bool }
    Label { id: i64, name: String, r#type: String }
    InventoryItem { id: i64, full_name: String, login: String, name: Option<String>, private: bool, os: Option<String>, status: Option<String>, busy: bool, version: String, labels: Vec<Label> }
    RunnerDetails { id: i64, name: String, os: String, status: String, busy: bool, ephemeral: Option<bool>, version: String, labels: Vec<Label> }
    Capability { feature: String, status: String, required: String, detail: String }
    AccessReport { user: Owner, expires_at: String, capabilities: Vec<Capability> }
    UpdatePreferences { channel: String, hours: i64 }
    Artifact { name: String, size: f64, platform: String, sha256: String }
    UpdateResult {
        current: String, channel: String, status: String, checked: String, version: String, source_commit: String, published: String,
        notes: String, release_url: String, native_signing: String, artifact: Option<Artifact>, artifact_verified: bool, path: String,
    }
    /// The host is github.com for every supported target; another value marks a legacy record kept for recovery.
    Target { host: String, scope: String, name: String }
    FolderGrant { path: String, access: String }
    /// Fields that were not given stay away, so a saved request goes back as it came.
    RunnerRequest {
        target: Target, name: String,
        #[serde(skip_serializing_if = "Option::is_none")] labels: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")] group: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")] ephemeral: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")] disable_update: Option<bool>,
        user: String, create_user: bool,
        #[serde(skip_serializing_if = "Option::is_none")] workspace: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")] folders: Option<Vec<FolderGrant>>,
        #[serde(skip_serializing_if = "Option::is_none")] docker: Option<bool>,
        start_at_boot: bool,
        #[serde(skip_serializing_if = "Option::is_none")] profile: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")] docker_rootful: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")] outbound: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")] jit: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")] env: Option<Map<String, Value>>,
        #[serde(skip_serializing_if = "Option::is_none")] cpu_percent: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")] memory_mb: Option<i64>,
        /// Takes over the name from a runner GitHub already has; never saved.
        #[serde(skip_serializing_if = "Option::is_none")] replace: Option<bool>,
        /// What a newer version on another computer adds.
        #[serde(flatten)] more: Map<String, Value>,
    }
    DockerInfo { installed: bool, mode: String, grant: String, supported: bool, reason: String, rootless: bool, rootless_reason: String }
    Isolation { name: String, available: bool, enforced: bool, detail: String }
    RunnerDefaults { name: String, os: String, base: String, docker: DockerInfo, supported: bool, reason: String, runner_version: String }
    TargetInfo { target: Target, url: String, settings_url: String, permission: String, default_user: String }
    ReviewItem { title: String, detail: String, risk: String }
    RunnerPlan { review: Vec<ReviewItem>, dependencies: Vec<String>, docker: DockerInfo, supported: bool, reason: String }
    /// The status is pending, running, done, failed, cancelled or skipped.
    SetupStep { name: String, status: String, detail: String }
    RunnerRecord {
        request: RunnerRequest, user_created: bool, workspace_created: bool, controls: Vec<Isolation>, registered: bool, installed: bool,
        runner_version: String, previous_runner_version: String, steps: Vec<SetupStep>, updated: String,
        /// What a forced removal could not undo.
        left: Vec<String>,
        /// Clean its work folder this often; 0 means never.
        clean_days: i64,
    }
    ToolAt { runner: String, tool: String, version: String, mode: String, spec: String }
    ToolEvent { time: String, action: String, runner: String, tool: String, from: String, to: String, detail: String }
    Toolchains { store: Vec<ToolAt>, attached: Vec<ToolAt>, pins: Vec<ToolAt>, history: Vec<ToolEvent> }
    /// No runners means every one, for administrators.
    ToolRequest { action: String, tool: String, spec: String, runners: Vec<String>, copy: bool, purge: bool }
    AccessPolicy { grants: Vec<AccessGrant> }
    AccessGrant { role: String, kind: String, name: String, id: String }
    AuditEntry { seq: i64, time: String, actor: String, op: String, runner: String, detail: String, result: String, error: String }
    AuditReport { entries: i64, first_seq: i64, head: String, ok: bool, problem: String }
    /// The action is add, reconfigure, unchanged, remove or conflict.
    FleetChange { runner: String, action: String, detail: String }
    Fleet { plan: Vec<FleetChange>, error: String, file: String }
    WorkflowRun { id: i64, name: String, display_title: String, status: String, conclusion: String, head_branch: String, event: String, html_url: String, created_at: String, run_attempt: i64 }
    BackupSchedule { folder: String, days: i64, keep: i64, last: String, error: String }
    /// The fewest and most runners, and how long fewer must be enough before a copy goes.
    AutoScale { min: i64, max: i64, idle_minutes: i64 }
    /// What the app does for a runner for as long as it runs; without scale it serves just-in-time jobs.
    Serving { scale: Option<AutoScale>, state: String, error: String, running: bool }
    Service { installed: bool, running: bool, start_at_boot: bool, busy: bool }
    LocalRunner { record: RunnerRecord, service: Service, github: Option<RunnerDetails>, problem: String }
    RemoveOptions { unregister: bool, delete_workspace: bool, delete_user: bool, force: bool }
    /// The copies to add or remove for a number of jobs at the same time, and the numbered name for the runner itself.
    RunnerScale { add: Vec<RunnerRequest>, remove: Vec<String>, rename: String, review: Vec<ReviewItem> }
    Job { id: i64, name: String, status: String, conclusion: String, workflow_name: String, head_branch: String, started_at: String, completed_at: String, html_url: String }
    Check { name: String, ok: bool, detail: String }
    Memory { total_bytes: f64, available_bytes: f64, unavailable: String }
    Disk { path: String, free_bytes: f64, total_bytes: f64 }
    Health { memory: Memory, load_1m: f64, cpus: i64, disks: Vec<Disk>, alerts: Vec<Check> }
    Background { notify: bool, at_login: bool }
    /// How problems are mailed; the password is never read back.
    Mail { server: String, port: u16, user: String, password: String, from: String, to: String }
    AlertChannels { webhook: String, mail: Option<Mail> }
    FolderUse { path: String, bytes: f64 }
    RunnerUsage { processes: usize, cpu_percent: f64, memory_bytes: f64, folders: Vec<FolderUse> }
    HelperResult { error: String, text: String }
    RestoreReport { format: String, restored: Vec<String>, skipped: Map<String, Value>, access_policy: String }
    RunnerStateResult { path: String, runners: i64, report: Option<RestoreReport> }
    AdoptCandidate { request: RunnerRequest, busy: bool, checked: bool }
    ProfileBackup { path: String, restored_profiles: i64 }
    AppKey { name: String }
}

pub type Answer<T> = Result<T, String>;

/// Stops a call: the application is told, and the call fails at once.
#[derive(Clone, Default)]
pub struct Stop(Rc<StopState>);

#[derive(Default)]
struct StopState {
    id: String,
    stopped: Cell<bool>,
    waker: RefCell<Option<Waker>>,
}

impl Stop {
    pub fn stop(&self) {
        if self.0.stopped.replace(true) || self.0.id.is_empty() {
            return;
        }
        let id = json!({ "id": self.0.id }).to_string();
        crate::state::go(async move {
            let _ = post("/cancel", &id).await;
        });
        if let Some(waker) = self.0.waker.take() {
            waker.wake();
        }
    }
}

pub struct Call<T> {
    pub stop: Stop,
    work: Pin<Box<dyn Future<Output = Answer<T>>>>,
}

impl<T: 'static> IntoFuture for Call<T> {
    type Output = Answer<T>;
    type IntoFuture = Pin<Box<dyn Future<Output = Answer<T>>>>;

    fn into_future(self) -> Self::IntoFuture {
        self.work
    }
}

fn text(error: JsValue) -> String {
    error.dyn_ref::<js_sys::Error>().map_or_else(|| format!("{error:?}"), |error| error.message().into())
}

async fn post(path: &str, body: &str) -> Answer<(bool, String)> {
    let options = web_sys::RequestInit::new();
    options.set_method("POST");
    options.set_body(&body.into());
    let request = web_sys::Request::new_with_str_and_init(path, &options).map_err(text)?;
    request.headers().set("content-type", "application/json").map_err(text)?;
    let window = web_sys::window().ok_or("there is no window")?;
    let reply: web_sys::Response = JsFuture::from(window.fetch_with_request(&request)).await.map_err(text)?.unchecked_into();
    let body = JsFuture::from(reply.text().map_err(text)?).await.map_err(text)?;
    Ok((reply.ok(), body.as_string().unwrap_or_default()))
}

/// Go and Rust leave out or send null for what is empty.
fn drop_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, value| !value.is_null());
            map.values_mut().for_each(drop_nulls);
        }
        Value::Array(list) => list.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

pub fn decode<T: DeserializeOwned + Default>(text: &str) -> Answer<T> {
    let mut value: Value = serde_json::from_str(text).map_err(|error| tr!("The application gave an answer that can't be read: {0}", error))?;
    if value.is_null() {
        return Ok(T::default());
    }
    drop_nulls(&mut value);
    serde_json::from_value(value).map_err(|error| tr!("The application gave an answer that can't be read: {0}", error))
}

pub fn call<T: DeserializeOwned + Default + 'static>(method: &str, args: Value) -> Call<T> {
    let id = js_sys::Math::random().to_string();
    let body = json!({ "id": id, "method": method, "args": args }).to_string();
    let stop = Stop(Rc::new(StopState { id, ..StopState::default() }));
    let state = stop.0.clone();
    let mut work = Box::pin(async move {
        let (ok, reply) = post("/call", &body).await?;
        if ok {
            return decode(&reply);
        }
        let message = serde_json::from_str::<Value>(&reply).ok().and_then(|value| Some(value.get("message")?.as_str()?.to_owned()));
        Err(message.unwrap_or(reply))
    });
    let work = poll_fn(move |context| {
        if state.stopped.get() {
            return Poll::Ready(Err(t("The call was cancelled.").into()));
        }
        *state.waker.borrow_mut() = Some(context.waker().clone());
        work.as_mut().poll(context)
    });
    Call { stop, work: Box::pin(work) }
}

thread_local! {
    /// The computer whose runners are shown: no address is this one, anything else is an SSH address. The name is for
    /// people only; calls always go to the address.
    static COMPUTER: RefCell<(String, String)> = RefCell::default();
    static CHANGING: Cell<usize> = const { Cell::new(0) };
    static WATCHERS: RefCell<Vec<(usize, Told, Rc<dyn Fn()>)>> = RefCell::default();
}

#[derive(Clone, Copy, PartialEq)]
pub enum Told {
    /// A change started or ended.
    Changing,
    /// A change finished or failed, because one that fails may have changed something too.
    Finished,
}

/// Calls work until the answer is dropped.
pub fn watch(what: Told, work: impl Fn() + 'static) -> impl Drop {
    struct Watch(usize);
    impl Drop for Watch {
        fn drop(&mut self) {
            WATCHERS.with(|all| all.borrow_mut().retain(|(id, ..)| *id != self.0));
        }
    }
    let id = WATCHERS.with(|all| all.borrow().last().map_or(0, |(id, ..)| id + 1));
    WATCHERS.with(|all| all.borrow_mut().push((id, what, Rc::new(work))));
    Watch(id)
}

fn tell(what: Told) {
    let all: Vec<_> = WATCHERS.with(|all| all.borrow().iter().filter(|(_, kind, _)| *kind == what).map(|(.., work)| work.clone()).collect());
    all.iter().for_each(|work| work());
}

pub fn select_computer(address: &str, name: &str) {
    COMPUTER.with(|computer| *computer.borrow_mut() = (address.into(), name.into()));
}
pub fn current_address() -> String {
    COMPUTER.with(|computer| computer.borrow().0.clone())
}
fn name() -> String {
    COMPUTER.with(|computer| computer.borrow().1.clone())
}
pub fn is_here() -> bool {
    current_address().is_empty()
}
pub fn here() -> String {
    if is_here() { t("this computer").into() } else { name() }
}
/// Names another computer in a confirmation; on this one nothing needs saying.
pub fn on_computer() -> String {
    if is_here() { String::new() } else { tr!(" on {0}", name()) }
}
pub fn authorizes() -> String {
    if is_here() { t("You authorize as an administrator.").into() } else { tr!("Changes are made on {0} as root or with sudo.", name()) }
}
pub fn is_changing() -> bool {
    CHANGING.get() > 0
}

/// While one of these runs the computer can't be switched, so its result and progress stay on screen.
const CHANGES: &[&str] = &[
    "AddRunner", "RemoveRunner", "ReconfigureRunner", "ControlRunner", "RepairRunner", "UpdateRunner", "BulkRunners", "RenameRunner",
    "RegisterRunner", "CleanRunner", "WhenIdle", "InstallRunnerDependencies", "RunnerState",
    "ChangeRunnerUser", "EditUser", "ScheduleClean", "ScheduleBackup", "ChangeToolchain", "ApplyFleet",
];


/// Counts a change while it runs, and announces its end. It goes on when its reader is gone.
pub fn announced<T: 'static>(call: Call<T>, counts: bool) -> Call<T> {
    struct Shared<T> {
        answer: Cell<Option<Answer<T>>>,
        waker: Cell<Option<Waker>>,
    }
    let count = move |step: isize| {
        if counts {
            CHANGING.set(CHANGING.get().saturating_add_signed(step));
            tell(Told::Changing);
        }
    };
    count(1);
    let Call { stop, work } = call;
    let shared = Rc::new(Shared { answer: Cell::new(None), waker: Cell::new(None) });
    let done = shared.clone();
    crate::state::go(async move {
        done.answer.set(Some(work.await));
        count(-1);
        tell(Told::Finished);
        if let Some(waker) = done.waker.take() {
            waker.wake();
        }
    });
    let work = poll_fn(move |context| match shared.answer.take() {
        Some(answer) => Poll::Ready(answer),
        None => {
            shared.waker.set(Some(context.waker().clone()));
            Poll::Pending
        }
    });
    Call { stop, work: Box::pin(work) }
}

/// For the list of computers, whichever one is chosen; no address is this computer.
pub fn on<T: DeserializeOwned + Default + 'static>(address: &str, method: &str, args: Value) -> Call<T> {
    let asked = if address.is_empty() { call(method, args) } else { call("OnComputer", json!([address, method, args])) };
    if CHANGES.contains(&method) { announced(asked, true) } else { asked }
}
