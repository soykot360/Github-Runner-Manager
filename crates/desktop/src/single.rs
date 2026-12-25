//! One app at a time: started again, it hands its arguments to the one that runs and ends. The messages are those of
//! earlier versions, so an old app that still runs after an update hears of the new one, and the other way round.
use crate::app::{Ask, Asker};
#[cfg(not(target_os = "macos"))]
use ghrunner_core::platform::VERSION;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn again(message: &str) -> Ask {
    let message: Value = serde_json::from_str(message).unwrap_or_default();
    let args = message["args"].as_array().into_iter().flatten().filter_map(|arg| arg.as_str().map(str::to_owned)).collect();
    Ask::Again { args, version: message["additionalData"]["version"].as_str().unwrap_or_default().to_owned() }
}

#[cfg(not(target_os = "macos"))]
fn message() -> String {
    let args: Vec<_> = std::env::args_os().map(|arg| arg.to_string_lossy().into_owned()).collect();
    let folder = std::env::current_dir().map(|folder| folder.to_string_lossy().into_owned()).unwrap_or_default();
    json!({ "args": args, "workingDir": folder, "additionalData": { "version": VERSION } }).to_string()
}

/// Whether another one runs and took over. Without a session bus there is no telling, and this one runs.
#[cfg(target_os = "linux")]
pub fn handed_over(runtime: &Runtime, asker: &Asker) -> bool {
    runtime.block_on(linux::hand_over(asker.clone())).unwrap_or_else(|error| {
        eprintln!("could not look for a running {}: {error}", crate::NAME);
        false
    })
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use zbus::Connection;
    use zbus::fdo::{RequestNameFlags, RequestNameReply};

    const NAME: &str = "io.github.soykot360.GitHubRunnerManager.SingleInstance";
    const PATH: &str = "/io/github/soykot360/GitHubRunnerManager/SingleInstance";

    struct Running(Asker);

    #[zbus::interface(name = "io.github.soykot360.GitHubRunnerManager.SingleInstance")]
    impl Running {
        fn send_message(&self, message: &str) {
            let _ = self.0.send_event(again(message));
        }
    }

    pub async fn hand_over(asker: Asker) -> zbus::Result<bool> {
        let bus = Connection::session().await?;
        bus.object_server().at(PATH, Running(asker)).await?;
        let taken = match bus.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into()).await {
            Ok(reply) => reply == RequestNameReply::Exists,
            Err(zbus::Error::NameTaken) => true,
            Err(error) => return Err(error),
        };
        if taken {
            bus.call_method(Some(NAME), PATH, Some(NAME), "SendMessage", &message()).await?;
        } else {
            std::mem::forget(bus); // the name is ours until this process ends
        }
        Ok(taken)
    }
}

#[cfg(target_os = "macos")]
pub fn handed_over(_: &Runtime, _: &Asker) -> bool {
    false
}

#[cfg(windows)]
pub fn handed_over(_: &Runtime, asker: &Asker) -> bool {
    windows::hand_over(asker.clone())
}

#[cfg(windows)]
mod windows {
    use super::*;
    use crate::system::wide;
    use std::ptr::null_mut;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// What marks a message of this kind.
    const KIND: usize = 1542;
    static ASKER: OnceLock<Asker> = OnceLock::new();

    pub fn hand_over(asker: Asker) -> bool {
        let name = |ending: &str| wide(&format!("wails-app-{}-{ending}", crate::ID));
        let (class, title) = (name("sic"), name("siw"));
        // SAFETY: the texts end with a zero and outlive the calls. The mutex and the window stay until this process ends.
        unsafe {
            let mutex = CreateMutexW(std::ptr::null(), 0, name("sim").as_ptr());
            let error = GetLastError();
            if error == ERROR_ALREADY_EXISTS || (mutex.is_null() && error == ERROR_ACCESS_DENIED) {
                let running = FindWindowExW(HWND_MESSAGE, null_mut(), class.as_ptr(), title.as_ptr());
                if !running.is_null() {
                    let mut process = 0;
                    GetWindowThreadProcessId(running, &mut process);
                    AllowSetForegroundWindow(process);
                    let text = wide(&message());
                    let data = COPYDATASTRUCT { dwData: KIND, cbData: size_of_val(&text[..]) as u32, lpData: text.as_ptr().cast_mut().cast() };
                    SendMessageTimeoutW(running, WM_COPYDATA, 0, &raw const data as LPARAM, SMTO_ABORTIFHUNG, 5000, null_mut());
                }
                return true;
            }
            let _ = ASKER.set(asker);
            let own = GetModuleHandleW(std::ptr::null());
            let kind = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(hear), hInstance: own, lpszClassName: class.as_ptr(), ..Default::default() };
            RegisterClassExW(&kind);
            CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), own, std::ptr::null());
        }
        false
    }

    unsafe extern "system" fn hear(window: HWND, kind: u32, first: WPARAM, second: LPARAM) -> LRESULT {
        if kind != WM_COPYDATA {
            // SAFETY: passed on as it came.
            return unsafe { DefWindowProcW(window, kind, first, second) };
        }
        // SAFETY: with this kind, Windows passes a copy that is valid during the call.
        if let Some(data) = unsafe { (second as *const COPYDATASTRUCT).as_ref() }
            && data.dwData == KIND
            && !data.lpData.is_null()
        {
            let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
            let text: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).take_while(|unit| *unit != 0).collect();
            if let Some(asker) = ASKER.get() {
                let _ = asker.send_event(again(&String::from_utf16_lossy(&text)));
            }
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_of_an_earlier_version_is_understood() {
        let Ask::Again { args, version } = again(r#"{"args":["/usr/bin/ghrunner-desktop","--background"],"workingDir":"/","additionalData":{"version":"0.1.1-beta.12"}}"#) else { panic!() };
        assert_eq!((args.len(), args[1].as_str(), version.as_str()), (2, "--background", "0.1.1-beta.12"));
        assert!(matches!(again("nonsense"), Ask::Again { args, version } if args.is_empty() && version.is_empty()));
    }
}
