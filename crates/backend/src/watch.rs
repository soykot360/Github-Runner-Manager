//! Watches runners while the Desktop runs: this computer's, and those of the other computers a person chose.
use crate::{Backend, runners};
use anyhow::Result;
use futures_util::future::join_all;
use ghrunner_core::accounts::alerts;
use ghrunner_core::appupdate;
use ghrunner_core::runners::{Check, Health, hostname};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Other computers are asked in every fifth round.
const OTHERS: u32 = 5;
const PATIENCE: Duration = Duration::from_secs(50);
const UNREACHABLE: &str = "Not reachable";

/// Checks the runners until it is dropped. changed gets the current problems after every check, and notify each new one,
/// once; new ones also go to the channels the person set up.
pub async fn watch(backend: &Backend, every: Duration, changed: impl Fn(&[Check]), notify: impl Fn(&Check)) {
    let mut seen: HashMap<String, (Watcher, Vec<Check>)> = HashMap::new();
    let mut round = 0;
    loop {
        let mut targets = vec![(String::new(), String::new())];
        if let Ok(watched) = appupdate::watched().await {
            seen.retain(|address, _| address.is_empty() || watched.contains_key(address));
            if round % OTHERS == 0 {
                targets.extend(watched);
            }
        }
        round += 1;
        let answers = join_all(targets.iter().map(|(address, _)| backend.health_of(address))).await;
        let mut fresh = vec![];
        for ((address, name), health) in targets.into_iter().zip(answers) {
            let Some(health) = health else { continue };
            let stopped = backend.stopped.lock().unwrap().get(&address).cloned().unwrap_or_default();
            let (watcher, problems) = seen.entry(address.clone()).or_default();
            let (now, new) = watcher.check(Instant::now(), health, &stopped);
            let of = |problem: Check| if address.is_empty() { problem } else { Check { detail: format!("{name}: {}", problem.detail), ..problem } };
            *problems = now.into_iter().map(of).collect();
            fresh.extend(new.into_iter().map(|problem| (if address.is_empty() { hostname() } else { name.clone() }, problem.clone(), of(problem))));
        }
        let mut addresses: Vec<_> = seen.keys().cloned().collect();
        addresses.sort_unstable();
        changed(&addresses.iter().flat_map(|address| seen[address].1.clone()).collect::<Vec<_>>());
        if appupdate::alerts_muted().await.is_ok_and(|muted| !muted) {
            fresh.iter().for_each(|(_, _, problem)| notify(problem));
        }
        let sent = join_all(fresh.iter().map(|(computer, problem, _)| alerts::send(computer, &problem.name, &problem.detail))).await;
        for error in sent.into_iter().filter_map(Result::err) {
            eprintln!("could not send an alert: {error:#}");
        }
        tokio::time::sleep(every).await;
    }
}

impl Backend {
    /// The health of a computer, or None when this one could not read its own just now. That another one does not
    /// answer is a problem of its own.
    async fn health_of(&self, address: &str) -> Option<Health> {
        if address.is_empty() {
            return runners::health(runners::inventory().await.ok()?).await.ok();
        }
        let cancel = CancellationToken::new();
        let asked = tokio::time::timeout(PATIENCE, self.on_computer(&cancel, address, None, "HostHealth", vec![json!("")])).await;
        let answer = asked.map_err(|_| "it did not answer in time".to_owned()).and_then(|answer| answer.map_err(|e| format!("{e:#}")));
        let health = answer.and_then(|value| serde_json::from_value(value).map_err(|_| "its answer could not be read".to_owned()));
        Some(health.unwrap_or_else(|detail| Health { alerts: vec![Check { name: UNREACHABLE.into(), detail, ok: false }], ..Health::default() }))
    }
}

pub const REMIND_AFTER: Duration = Duration::from_hours(24);

#[derive(Default)]
pub struct Watcher {
    /// Runners seen running.
    ran: HashSet<String>,
    /// Problems of the check before.
    last: HashSet<String>,
    /// Problems already told about.
    told: HashMap<String, Instant>,
}

impl Watcher {
    /// The problems now, and those to tell about: seen twice in a row, because
    /// an update or a restart also stops a runner for a moment.
    pub fn check(&mut self, now: Instant, health: Health, stopped: &HashSet<String>) -> (Vec<Check>, Vec<Check>) {
        let mut meant = HashSet::new();
        for runner in health.runners {
            let name = runner.record.request.name;
            if runner.service.running {
                self.ran.insert(name);
            } else if stopped.contains(&name) || !self.ran.contains(&name) && !runner.service.start_at_boot {
                meant.insert(name);
            }
        }
        let (mut seen, mut fresh) = (HashSet::new(), vec![]);
        let mut problems = health.alerts;
        problems.retain(|p| p.detail.strip_suffix(" is not running").is_none_or(|name| !meant.contains(name)));
        for problem in &problems {
            let key = match problem.name.as_str() {
                // Its detail starts with the free space, which changes all the time.
                "Low disk" => format!("Low disk {}", problem.detail.split_once(" free at ").map_or("", |(_, path)| path)),
                name @ ("Low memory" | UNREACHABLE) => name.to_owned(),
                name => format!("{name} {}", problem.detail),
            };
            let due = self.told.get(&key).is_none_or(|at| now.duration_since(*at) >= REMIND_AFTER);
            if self.last.contains(&key) && due {
                self.told.insert(key.clone(), now);
                fresh.push(problem.clone());
            }
            seen.insert(key);
        }
        // Stopping again is news; hovering around a limit is not.
        // A computer that doesn't answer says nothing about its other problems.
        let silent = seen.contains(UNREACHABLE);
        self.told.retain(|key, _| silent || seen.contains(key) || key.starts_with("Low "));
        self.last = seen;
        (problems, fresh)
    }
}
