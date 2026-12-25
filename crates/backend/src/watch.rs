//! Watches this computer's runners while the Desktop runs.
use crate::{Backend, runners};
use ghrunner_core::appupdate;
use ghrunner_core::runners::{Check, Health};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Checks this computer's runners until it is dropped. changed gets the
/// current problems after every check, and notify each new one, once.
pub async fn watch(backend: &Backend, every: Duration, changed: impl Fn(&[Check]), notify: impl Fn(&Check)) {
    let mut watcher = Watcher::default();
    loop {
        if let Ok(found) = runners::inventory().await
            && let Ok(health) = runners::health(found).await
        {
            let stopped = backend.stopped.lock().unwrap().clone();
            let (problems, fresh) = watcher.check(Instant::now(), health, &stopped);
            changed(&problems);
            if appupdate::alerts_muted().await.is_ok_and(|muted| !muted) {
                fresh.iter().for_each(&notify);
            }
        }
        tokio::time::sleep(every).await;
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
                "Low memory" => "Low memory".to_owned(),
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
        self.told.retain(|key, _| seen.contains(key) || key.starts_with("Low "));
        self.last = seen;
        (problems, fresh)
    }
}
