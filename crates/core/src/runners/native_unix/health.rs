//! What the system reports about its disks, memory and load.
use super::system;
use anyhow::{Context, Result, anyhow, bail};

/// Free and total bytes of the disk that holds path.
pub(in crate::runners) fn disk_space(path: &str) -> Result<(u64, u64)> {
    let disk = rustix::fs::statfs(path).with_context(|| format!("could not read the disk of {path}"))?;
    #[allow(clippy::cast_sign_loss, clippy::unnecessary_cast)] // the types differ between systems
    let block = disk.f_bsize as u64;
    Ok((disk.f_bavail * block, disk.f_blocks * block))
}

/// The options of the mount that holds path, on Linux.
pub(in crate::runners) fn mount_options(path: &str) -> String {
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let (mut best, mut options) = (String::new(), "");
    for line in mounts.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        let (Some(mount), Some(own)) = (fields.get(4), fields.get(5)) else { continue };
        let mount = mount.replace(r"\040", " ");
        if (path == mount || path.starts_with(&format!("{}/", mount.trim_end_matches('/')))) && mount.len() >= best.len() {
            (best, options) = (mount, own);
        }
    }
    options.to_owned()
}

/// The load of the last minute, or -1.
pub(in crate::runners) fn load_average() -> f64 {
    let text = std::fs::read_to_string("/proc/loadavg").or_else(|_| system("/usr/sbin/sysctl", &["-n", "vm.loadavg"]));
    let text = text.unwrap_or_default();
    text.trim_matches(['{', '}', ' ', '\n']).split_whitespace().next().and_then(|f| f.parse().ok()).unwrap_or(-1.0)
}

/// Total and available bytes.
pub(in crate::runners) fn memory() -> Result<(u64, u64)> {
    if let Ok(info) = std::fs::read_to_string("/proc/meminfo") {
        return parse_meminfo(&info);
    }
    // macOS: available = free + inactive + speculative pages.
    let total = system("/usr/sbin/sysctl", &["-n", "hw.memsize"]).map_err(|e| anyhow!("sysctl hw.memsize: {e}"))?;
    let total = total.trim().parse().context("sysctl hw.memsize")?;
    let pages = system("/usr/bin/vm_stat", &[]).map_err(|e| anyhow!("vm_stat: {e}"))?;
    Ok((total, parse_vm_stat(&pages)?))
}

pub(in crate::runners) fn parse_meminfo(text: &str) -> Result<(u64, u64)> {
    let field = |name: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(name))?;
        line.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1 << 10)
    };
    field("MemTotal:").zip(field("MemAvailable:")).context("/proc/meminfo has no MemTotal or MemAvailable")
}

pub(in crate::runners) fn parse_vm_stat(text: &str) -> Result<u64> {
    let size = text.split_once("page size of ").and_then(|(_, rest)| rest.split_whitespace().next()?.parse().ok());
    let page: u64 = size.unwrap_or(4096);
    let mut available = None;
    for (name, count) in text.lines().filter_map(|l| l.split_once(':')) {
        if ["Pages free", "Pages inactive", "Pages speculative"].contains(&name) {
            let count: u64 = count.trim().trim_end_matches('.').parse().with_context(|| format!("vm_stat {name}"))?;
            available = Some(available.unwrap_or(0) + count * page);
        }
    }
    match available {
        Some(bytes) => Ok(bytes),
        None => bail!("vm_stat reported no free pages"),
    }
}
