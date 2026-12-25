//! What the window's page may load and call. The page has no other way out: its policy allows this origin only.
use crate::app::{Ask, Asker};
use crate::system;
use anyhow::{Context, Result, bail};
use ghrunner_backend::Backend;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use wry::RequestAsyncResponder;
use wry::http::{Method, Request, Response, header};

/// Kept from earlier versions, because the web view stores the theme and the list of computers under it.
pub const SCHEME: &str = "wails";
pub const START: &str = "wails://localhost/";

static PAGES: &[(&str, &[u8])] = &include!(concat!(env!("OUT_DIR"), "/pages.rs"));

/// The app opens on this computer's runners; the account list proves the database and the vault.
#[cfg(feature = "smoke")]
pub const SMOKE: &str = r#"
    addEventListener("DOMContentLoaded", () => {
        const probe = setInterval(() => {
            const title = document.querySelector("main h1")?.textContent;
            if (title === "Runners") {
                [...document.querySelectorAll("nav button")].find((b) => b.textContent.trim() === "Accounts")?.click();
            }
            if (title === "Accounts" && document.querySelector("main .empty")?.textContent === "No GitHub accounts are connected." &&
                !document.querySelector("main [role=alert]:not(:empty)")) {
                clearInterval(probe);
                fetch("/__desktop-smoke-ready", { method: "POST" });
            }
        }, 125);
    });
"#;

/// Whether the window may open this address.
pub fn own(url: &str) -> bool {
    url.starts_with(START) || cfg!(windows) && url.starts_with("http://wails.localhost/")
}

/// The script that hands an event to the page. The details stay JSON inside a string, so nothing in them is run.
pub fn event(name: &str, detail: &str) -> String {
    format!("window.dispatchEvent(new CustomEvent({}, {{ detail: {} }}))", Value::from(name), Value::from(detail))
}

type Reply = Response<Cow<'static, [u8]>>;

fn reply(status: u16, kind: &str, body: impl Into<Cow<'static, [u8]>>) -> Reply {
    let reply = Response::builder().status(status).header(header::CONTENT_TYPE, kind).header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    reply.header(header::CACHE_CONTROL, "no-cache").body(body.into()).expect("a plain reply")
}

fn kind(path: &str) -> &'static str {
    match path.rsplit_once('.').map_or("", |(_, ending)| ending) {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        _ => "application/octet-stream",
    }
}

fn file(path: &str) -> Reply {
    let path = if path == "/" { "/index.html" } else { path };
    match PAGES.iter().find(|(name, _)| *name == path) {
        Some((name, bytes)) => reply(200, kind(name), *bytes),
        None => reply(404, "text/plain", b"not found".as_slice()),
    }
}

/// A call of the page: {id, method, args}. The page names it, to be able to cancel it.
fn parse(body: &[u8]) -> Result<(String, String, Vec<Value>)> {
    let mut call: Value = serde_json::from_slice(body).context("this is not a call")?;
    let text = |name: &str| call[name].as_str().map(str::to_owned).with_context(|| format!("the call has no {name}"));
    let (id, method) = (text("id")?, text("method")?);
    match call["args"].take() {
        Value::Array(args) => Ok((id, method, args)),
        Value::Null => Ok((id, method, vec![])),
        _ => bail!("the call has no list of arguments"),
    }
}

pub struct Page {
    backend: Arc<Backend>,
    runtime: Handle,
    asker: Asker,
    calls: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

impl Page {
    pub fn new(backend: Arc<Backend>, runtime: Handle, asker: Asker) -> Page {
        Page { backend, runtime, asker, calls: Arc::default() }
    }

    pub fn answer(&self, request: Request<Vec<u8>>, answer: RequestAsyncResponder) {
        match (request.method(), request.uri().path()) {
            (&Method::POST, "/call") => self.call(request.body(), answer),
            (&Method::POST, "/cancel") => {
                let call: Value = serde_json::from_slice(request.body()).unwrap_or_default();
                if let Some(cancel) = call["id"].as_str().and_then(|id| self.calls.lock().unwrap().get(id).cloned()) {
                    cancel.cancel();
                }
                answer.respond(json_reply(Ok(Value::Null)));
            }
            #[cfg(feature = "smoke")]
            (&Method::POST, "/__desktop-smoke-ready") => {
                let _ = self.asker.send_event(Ask::Seen);
                answer.respond(json_reply(Ok(Value::Null)));
            }
            (&Method::GET | &Method::HEAD, path) => answer.respond(file(path)),
            _ => answer.respond(reply(405, "text/plain", b"not allowed".as_slice())),
        }
    }

    fn call(&self, body: &[u8], answer: RequestAsyncResponder) {
        let (id, method, args) = match parse(body) {
            Ok(call) => call,
            Err(error) => return answer.respond(json_reply(Err(error))),
        };
        if let Some(done) = self.window_call(&method, &args) {
            return answer.respond(json_reply(done.map(|()| Value::Null)));
        }
        let cancel = CancellationToken::new();
        self.calls.lock().unwrap().insert(id.clone(), cancel.clone());
        let (backend, calls) = (self.backend.clone(), self.calls.clone());
        // In a task of its own, so that the page hears of it even when it crashes.
        let work = self.runtime.spawn(async move { backend.call(&cancel, &method, args).await });
        self.runtime.spawn(async move {
            let done = work.await.unwrap_or_else(|error| Err(error.into()));
            calls.lock().unwrap().remove(&id);
            answer.respond(json_reply(done));
        });
    }

    /// The calls that are about the window itself.
    fn window_call(&self, method: &str, args: &[Value]) -> Option<Result<()>> {
        let ask = match (method, args) {
            ("OpenURL", [Value::String(url)]) => return Some(system::open(url)),
            ("CopyText", [Value::String(text)]) => Ask::Copy(text.clone()),
            ("DarkWindow", [Value::Bool(dark)]) => Ask::Dark(*dark),
            ("Quit", []) => Ask::Quit,
            _ => return None,
        };
        Some(self.asker.send_event(ask).map_err(|_| anyhow::anyhow!("the window is closed")))
    }
}

fn json_reply(done: Result<Value>) -> Reply {
    match done {
        Ok(value) => reply(200, "application/json", value.to_string().into_bytes()),
        Err(error) => reply(500, "application/json", json!({ "message": format!("{error:#}") }).to_string().into_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_stays_on_its_own_page() {
        assert!(own("wails://localhost/"));
        assert!(own("wails://localhost/#local"));
        for other in ["https://github.com/", "wails://localhost.example.com/", "wails://other/", "file:///etc/passwd", "javascript:alert(1)", "about:blank"] {
            assert!(!own(other), "{other}");
        }
    }

    #[test]
    fn details_of_events_are_not_run() {
        let script = event("runner:progress", r#"{"step":"\"); alert(1); (\""}"#);
        assert_eq!(script, r#"window.dispatchEvent(new CustomEvent("runner:progress", { detail: "{\"step\":\"\\\"); alert(1); (\\\"\"}" }))"#);
    }

    #[test]
    fn calls_are_read() {
        let (id, method, args) = parse(br#"{"id":"1","method":"Accounts","args":[1,"a"]}"#).unwrap();
        assert_eq!((id.as_str(), method.as_str(), args), ("1", "Accounts", vec![json!(1), json!("a")]));
        assert!(parse(br#"{"id":"1","method":"Accounts","args":null}"#).unwrap().2.is_empty());
        for bad in [&b""[..], b"[]", br#"{"id":"1"}"#, br#"{"id":1,"method":"a","args":[]}"#, br#"{"id":"1","method":"a","args":"x"}"#] {
            assert!(parse(bad).is_err());
        }
    }

    #[test]
    fn files_have_their_kind() {
        assert_eq!(file("/missing").status(), 404);
        assert_eq!(file("/../Cargo.toml").status(), 404);
        if !PAGES.is_empty() {
            assert_eq!(file("/").headers()["content-type"], "text/html; charset=utf-8");
            assert!(PAGES.iter().any(|(name, _)| kind(name) == "application/wasm"));
            assert!(PAGES.iter().all(|(name, _)| kind(name) != "application/octet-stream"));
        }
    }
}
