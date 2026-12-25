//! Starting the app when the person signs in. The entries look the same as in earlier versions, so one made by those
//! is still found.
use crate::BACKGROUND;
use anyhow::{Context, Result};
#[cfg(not(windows))]
use std::io::Write;
#[cfg(not(windows))]
use std::path::Path;
use std::path::PathBuf;

/// The name of the entry.
#[cfg(any(windows, target_os = "linux"))]
const ENTRY: &str = "github-runner-manager";

fn program() -> Result<PathBuf> {
    let program = ghrunner_core::platform::program().context("could not find this program")?;
    Ok(program.canonicalize().map(plain).unwrap_or(program))
}

/// Windows puts \\?\ before a path that was looked up; the registry has it without.
fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(short) if !short.starts_with("UNC\\") => short.into(),
        _ => path,
    }
}

#[cfg(not(windows))]
fn home() -> Result<PathBuf> {
    std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from).context("the home folder is not known")
}

/// Replaces the file at once, so that a full disk leaves no half entry.
#[cfg(not(windows))]
fn write(path: &Path, text: &str) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let folder = path.parent().context("the entry has no folder")?;
    std::fs::create_dir_all(folder).with_context(|| format!("could not create {}", folder.display()))?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(text.as_bytes())?;
    file.as_file().set_permissions(std::fs::Permissions::from_mode(0o644))?;
    file.persist(path).with_context(|| format!("could not write {}", path.display()))?;
    Ok(())
}

/// The file in a folder that starts program, by what read finds in it.
#[cfg(not(windows))]
fn find(folder: &Path, ending: &str, program: &Path, read: fn(&str) -> Option<String>) -> Result<Option<PathBuf>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("could not read {}", folder.display())),
    };
    let mut files: Vec<_> = entries.filter_map(|entry| Some(entry.ok()?.path())).filter(|path| path.extension().is_some_and(|own| own == ending)).collect();
    files.sort();
    Ok(files.into_iter().find(|path| std::fs::read_to_string(path).ok().and_then(|text| read(&text)).is_some_and(|own| Path::new(&own) == program)))
}

#[cfg(not(windows))]
fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error).with_context(|| format!("could not remove {}", path.display())),
        _ => Ok(()),
    }
}

#[cfg(target_os = "linux")]
mod entry {
    use super::*;
    use anyhow::bail;

    fn folder() -> Result<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME").filter(|config| !config.is_empty()).map(PathBuf::from);
        Ok(config.map_or_else(|| home().map(|home| home.join(".config")), Ok)?.join("autostart"))
    }

    pub fn enabled() -> Result<bool> {
        Ok(find(&folder()?, "desktop", &program()?, started)?.is_some())
    }

    pub fn enable() -> Result<()> {
        let (folder, program) = (folder()?, program()?);
        let path = folder.join(format!("{ENTRY}.desktop"));
        let text = text(program.to_str().context("the path of this program is not text")?)?;
        if let Some(old) = find(&folder, "desktop", &program, started)?.filter(|old| *old != path) {
            remove(&old)?;
        }
        write(&path, &text)
    }

    pub fn disable() -> Result<()> {
        find(&folder()?, "desktop", &program()?, started)?.map_or(Ok(()), |path| remove(&path))
    }

    pub fn text(program: &str) -> Result<String> {
        if program.chars().any(|c| c.is_ascii_control() && c != '\t') {
            bail!("the path of this program has characters that a start entry can't hold");
        }
        let special = |c: char| "\"`$\\".contains(c);
        let mut quoted: String = program.chars().flat_map(|c| special(c).then_some('\\').into_iter().chain([c])).collect();
        if program.chars().any(|c| special(c) || c == ' ' || c == '\t') {
            quoted = format!("\"{quoted}\"");
        }
        Ok(format!("[Desktop Entry]\nType=Application\nName={}\nExec={quoted} {BACKGROUND}\nX-GNOME-Autostart-enabled=true\nHidden=false\nNoDisplay=false\nTerminal=false\n", crate::NAME))
    }

    /// The program that an entry starts.
    pub fn started(text: &str) -> Option<String> {
        let line = text.lines().find_map(|line| line.trim().strip_prefix("Exec="))?.trim();
        let Some(quoted) = line.strip_prefix('"') else { return line.split([' ', '\t']).next().map(str::to_owned) };
        let (mut program, mut chars) = (String::new(), quoted.chars());
        loop {
            match chars.next()? {
                '"' => return Some(program),
                '\\' => program.push(chars.next()?),
                c => program.push(c),
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod entry {
    use super::*;
    use anyhow::anyhow;
    use objc2::runtime::AnyClass;
    use objc2_foundation::NSBundle;
    use objc2_service_management::{SMAppService, SMAppServiceStatus};
    use std::process::Command;

    fn bundle() -> Option<String> {
        NSBundle::mainBundle().bundleIdentifier().map(|id| id.to_string())
    }

    /// The system's own login items, from macOS 13 on and for an installed app only.
    fn service() -> Option<objc2::rc::Retained<SMAppService>> {
        let program = program().ok()?;
        let contents = program.parent().filter(|folder| folder.ends_with("Contents/MacOS"))?.parent()?;
        contents.parent()?.extension().filter(|ending| *ending == "app")?;
        bundle()?;
        AnyClass::get(c"SMAppService")?;
        // SAFETY: the class exists, and this has no other conditions.
        Some(unsafe { SMAppService::mainAppService() })
    }

    fn agents() -> Result<PathBuf> {
        Ok(home()?.join("Library/LaunchAgents"))
    }

    fn agent() -> Result<Option<PathBuf>> {
        find(&agents()?, "plist", &program()?, started)
    }

    pub fn enabled() -> Result<bool> {
        // SAFETY: a plain question.
        if service().is_some_and(|service| unsafe { service.status() } == SMAppServiceStatus::Enabled) {
            return Ok(true);
        }
        Ok(agent()?.is_some())
    }

    pub fn enable() -> Result<()> {
        if let Some(service) = service() {
            // SAFETY: the app is a bundle, as this needs.
            return unsafe { service.registerAndReturnError() }.map_err(|error| anyhow!("macOS did not add the login item: {}", error.localizedDescription()));
        }
        let label = bundle().unwrap_or_else(|| "wails.autostart.github-runner-manager".into());
        let path = agents()?.join(format!("{label}.plist"));
        write(&path, &text(&label, program()?.to_str().context("the path of this program is not text")?))?;
        control("bootstrap", &path);
        Ok(())
    }

    pub fn disable() -> Result<()> {
        let mut done = Ok(());
        // SAFETY: plain questions and an own login item.
        if let Some(service) = service().filter(|service| unsafe { service.status() } != SMAppServiceStatus::NotRegistered) {
            done = unsafe { service.unregisterAndReturnError() }.map_err(|error| anyhow!("macOS did not remove the login item: {}", error.localizedDescription()));
        }
        if let Some(path) = agent()? {
            control("bootout", &path);
            remove(&path)?;
        }
        done
    }

    /// Only for this session: the file itself counts from the next login on.
    fn control(verb: &str, path: &Path) {
        // SAFETY: getuid can't fail.
        let user = format!("gui/{}", unsafe { getuid() });
        let _ = Command::new("/bin/launchctl").arg(verb).arg(user).arg(path).output();
    }

    unsafe extern "C" {
        fn getuid() -> u32;
    }

    pub fn text(label: &str, program: &str) -> String {
        let safe = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n  <dict>\n    <key>Label</key>\n    <string>{}</string>\n    <key>ProgramArguments</key>\n    <array>\n      <string>{}</string>\n      \
             <string>{BACKGROUND}</string>\n    </array>\n    <key>RunAtLoad</key>\n    <true/>\n    <key>KeepAlive</key>\n    <false/>\n  </dict>\n</plist>\n",
            safe(label),
            safe(program)
        )
    }

    /// The program that an agent starts.
    pub fn started(text: &str) -> Option<String> {
        let (_, args) = text.split_once("<key>ProgramArguments</key>")?;
        let (program, _) = args.split_once("<string>")?.1.split_once("</string>")?;
        let plain = [("&lt;", "<"), ("&gt;", ">"), ("&#34;", "\""), ("&#39;", "'"), ("&amp;", "&")];
        Some(plain.iter().fold(program.to_owned(), |text, (coded, plain)| text.replace(coded, plain)))
    }
}

#[cfg(windows)]
mod entry {
    use super::*;
    use crate::system::wide;
    use std::io::Error;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::*;

    struct Key(HKEY);

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: opened below, and closed once.
            unsafe { RegCloseKey(self.0) };
        }
    }

    fn done(code: u32) -> Result<()> {
        if code == ERROR_SUCCESS { Ok(()) } else { Err(Error::from_raw_os_error(code as i32)).context("the start entry in the registry") }
    }

    fn run_key() -> Result<Key> {
        let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let mut key = null_mut();
        // SAFETY: the texts end with a zero, and the key is closed when it is dropped.
        done(unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, null(), 0, KEY_QUERY_VALUE | KEY_SET_VALUE, null(), &mut key, null_mut()) })?;
        Ok(Key(key))
    }

    /// The names of the entries that start this program.
    fn own(key: &Key) -> Result<Vec<String>> {
        let program = program()?.to_string_lossy().to_lowercase();
        let mut names = vec![];
        for index in 0.. {
            let (mut name, mut data) = (vec![0u16; 16384], vec![0u16; 16384]);
            let (mut name_size, mut data_size, mut kind) = (name.len() as u32, size_of_val(&data[..]) as u32 - 2, 0);
            // SAFETY: the sizes are those of the buffers.
            let code = unsafe { RegEnumValueW(key.0, index, name.as_mut_ptr(), &mut name_size, null(), &mut kind, data.as_mut_ptr().cast(), &mut data_size) };
            if code != ERROR_SUCCESS {
                // The end, or an entry too long to be ours.
                if code == windows_sys::Win32::Foundation::ERROR_MORE_DATA {
                    continue;
                }
                break;
            }
            let text = String::from_utf16_lossy(&data[..data_size as usize / 2]);
            if [REG_SZ, REG_EXPAND_SZ].contains(&kind) && started(text.trim_end_matches('\0')).to_lowercase() == program {
                names.push(String::from_utf16_lossy(&name[..name_size as usize]));
            }
        }
        Ok(names)
    }

    pub fn enabled() -> Result<bool> {
        Ok(!own(&run_key()?)?.is_empty())
    }

    pub fn enable() -> Result<()> {
        let key = run_key()?;
        remove(&key, own(&key)?)?;
        let (name, text) = (wide(ENTRY), wide(&format!("\"{}\" {BACKGROUND}", program()?.display())));
        // SAFETY: the size is that of the text with its zero.
        done(unsafe { RegSetValueExW(key.0, name.as_ptr(), 0, REG_SZ, text.as_ptr().cast(), size_of_val(&text[..]) as u32) })
    }

    pub fn disable() -> Result<()> {
        let key = run_key()?;
        remove(&key, own(&key)?)
    }

    fn remove(key: &Key, names: Vec<String>) -> Result<()> {
        for name in names {
            // SAFETY: the name ends with a zero.
            match unsafe { RegDeleteValueW(key.0, wide(&name).as_ptr()) } {
                ERROR_FILE_NOT_FOUND => {}
                code => done(code)?,
            }
        }
        Ok(())
    }

    /// The program that a command starts.
    pub fn started(command: &str) -> &str {
        let command = command.trim();
        match command.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().unwrap_or_default(),
            None => command.split([' ', '\t']).next().unwrap_or_default(),
        }
    }
}

pub use entry::{disable, enable, enabled};

#[cfg(test)]
mod tests {
    use super::entry::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn entries_are_as_in_earlier_versions() {
        let own = text("/opt/ghrunner/ghrunner-desktop").unwrap();
        assert_eq!(
            own,
            "[Desktop Entry]\nType=Application\nName=GitHub Runner Manager\nExec=/opt/ghrunner/ghrunner-desktop --background\n\
             X-GNOME-Autostart-enabled=true\nHidden=false\nNoDisplay=false\nTerminal=false\n"
        );
        for program in ["/usr/bin/ghrunner-desktop", "/home/a b/app", "/home/$x/a\"b`c\\d"] {
            assert_eq!(started(&text(program).unwrap()).as_deref(), Some(program));
        }
        assert!(text("/tmp/a\nExec=evil").is_err());
        assert_eq!(started("[Desktop Entry]\nName=x"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn agents_are_as_in_earlier_versions() {
        for program in ["/Applications/GitHub Runner Manager.app/Contents/MacOS/ghrunner-desktop", "/Users/a&b/<app>"] {
            assert_eq!(started(&text("an.app", program)).as_deref(), Some(program));
        }
        assert_eq!(started("<key>ProgramArguments</key><array><string>/a&#39;b</string></array>").as_deref(), Some("/a'b"));
    }

    #[cfg(windows)]
    #[test]
    fn commands_are_as_in_earlier_versions() {
        assert_eq!(started(r#""C:\Program Files\App\app.exe" --background"#), r"C:\Program Files\App\app.exe");
        assert_eq!(started(r"C:\app.exe --background"), r"C:\app.exe");
        assert_eq!(started(""), "");
    }
}
