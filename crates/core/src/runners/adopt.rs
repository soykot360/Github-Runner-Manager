use super::care::private_file;
use super::host::{Account, Host};
use super::native::{self, owned_by_admin_or};
use super::paths::{file_name, gone, join};
use super::record::Record;
use super::request::{Request, default_user, install_dir};
use super::target::parse_target;
use crate::json;
use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::LazyLock;

/// Registration files a configured runner keeps in its folder. They are its
/// identity: whoever holds them can take its jobs.
pub(super) const RUNNER: &str = ".runner";
pub(super) const KEY: &str = ".credentials_rsaparams";
pub(super) const REGISTRATION_FILES: [&str; 3] = [RUNNER, ".credentials", KEY];

pub(super) type RegistrationFiles = HashMap<&'static str, Vec<u8>>;

/// Whether name is one that svc.sh gives a runner service.
pub(super) fn foreign_service(name: &str) -> bool {
    static SERVICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^actions\.runner\.[A-Za-z0-9._-]{1,200}$").unwrap());
    SERVICE.is_match(name)
}

/// What a configured runner folder says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunnerSettings {
    #[serde(rename = "agentId")]
    pub id: i64,
    #[serde(rename = "agentName")]
    pub name: String,
    #[serde(rename = "gitHubUrl")]
    pub url: String,
    #[serde(rename = "poolName")]
    pub pool: String,
    pub ephemeral: bool,
    #[serde(rename = "disableUpdate")]
    pub disable_update: bool,
}

fn without_bom(data: &[u8]) -> &[u8] {
    data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data)
}

/// Reads the settings of a runner set up with config.sh.
pub fn read_runner_folder(folder: &str) -> Result<RunnerSettings> {
    if !Path::new(folder).is_absolute() {
        bail!("give the runner folder as an absolute path");
    }
    let data = read_plain(&join(folder, RUNNER), 64 << 10).with_context(|| format!("{folder} is not a configured runner folder"))?;
    json::decode::<RunnerSettings>(without_bom(&data))
        .ok()
        .filter(|s| !s.name.is_empty() && !s.url.is_empty())
        .with_context(|| format!("the runner settings in {folder} are unreadable"))
}

/// Builds the request that takes over a runner folder. Labels are kept on
/// GitHub; pass them to keep the journal complete.
pub fn adopt_request(folder: &str, labels: Vec<String>) -> Result<Request> {
    let settings = read_runner_folder(folder)?;
    let target = parse_target(&settings.url)?;
    let group = if settings.pool != "Default" && target.scope != "repo" { settings.pool } else { String::new() };
    let request = Request {
        target,
        user: default_user(&settings.name),
        name: settings.name,
        labels,
        group,
        ephemeral: settings.ephemeral,
        disable_update: settings.disable_update,
        create_user: true,
        start_at_boot: true,
        adopt: folder.to_owned(),
        ..Request::default()
    };
    request.validate()?;
    Ok(request)
}

/// Reads a regular file that is not a link.
pub(super) fn read_plain(path: &str, limit: u64) -> Result<Vec<u8>> {
    let name = file_name(path);
    let plain = fs_err::symlink_metadata(path)?.is_file();
    let file = if plain { Some(native::open_plain(path)?) } else { None };
    let Some(file) = file.filter(|f| f.metadata().is_ok_and(|i| i.is_file())) else {
        bail!("{name} is not a regular file");
    };
    if native::linked(&file) {
        bail!("{name} has more than one hard link"); // another name of a file that this user could not read
    }
    let mut data = vec![];
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        bail!("{name} is too large");
    }
    Ok(data)
}

/// Moves a hand-made runner's registration into the managed install: its old
/// service is removed first so two copies never listen, the work folder is
/// pointed at the managed workspace, and the old copies of the registration
/// files are deleted so the old folder cannot run again.
pub(super) fn adopt_registration(host: &dyn Host, record: &mut Record, account: &Account) -> Result<String> {
    let source = record.request.adopt.clone();
    if !super::record::is_dir(&source) {
        bail!("{source} is not a folder");
    }
    let owner = record.owner_person();
    if !owned_by_admin_or(&source, owner.as_ref()) {
        bail!("the runner folder must belong to you or an administrator");
    }
    let settings = read_runner_folder(&source)?;
    if settings.name != record.request.name {
        bail!("the folder holds runner {}, not {}", settings.name, record.request.name);
    }
    let mut files = RegistrationFiles::new();
    for name in REGISTRATION_FILES {
        let path = join(&source, name);
        if !gone(&path) && !owned_by_admin_or(&path, owner.as_ref()) {
            bail!("{path} belongs to another user");
        }
        files.insert(name, read_plain(&path, 1 << 20)?);
    }
    let service = read_plain(&join(&source, ".service"), 4096).ok();
    let detail = match service {
        Some(data) => {
            let recorded = String::from_utf8_lossy(without_bom(&data)).trim().to_owned();
            native::remove_foreign_service(host, &source, &recorded).context("stopping the old runner service")?
        }
        None => "No service was installed for it".to_owned(),
    };
    place_registration(record, account, files)?;
    record.registered = true;
    record.save()?;
    for name in REGISTRATION_FILES.into_iter().chain([".service"]) {
        let _ = std::fs::remove_file(join(&source, name));
    }
    Ok(format!("{detail}; took over the registration from {source} (delete that folder when you no longer need it)"))
}

/// Writes a runner's registration files into its managed install, readable
/// only by the runner user, with the managed work folder.
pub(super) fn place_registration(record: &Record, account: &Account, mut files: RegistrationFiles) -> Result<()> {
    let settings = files.get_mut(RUNNER).context("the runner settings are missing")?;
    let mut fields: Map<String, Value> = serde_json::from_slice(without_bom(settings)).map_err(|_| anyhow!("the runner settings are unreadable"))?;
    fields.insert("workFolder".into(), record.request.workspace_for().into());
    *settings = serde_json::to_vec_pretty(&fields)?;
    let install = install_dir(&record.request.name);
    for name in REGISTRATION_FILES {
        let path = join(&install, name);
        let _ = std::fs::remove_file(&path); // never write through a link the runner user left
        let mut file = private_file(&path)?;
        file.write_all(&files[name])?;
        native::give_file(&file, &path, account)?;
    }
    Ok(())
}

pub(super) fn remove_registration(name: &str) {
    for file in REGISTRATION_FILES {
        let _ = std::fs::remove_file(join(&install_dir(name), file));
    }
    let _ = super::change_user::forget_kept(name);
}
