//! What every system does in its own way: the clipboard, opening a page in the browser, questions, and the icon.
use anyhow::{Result, bail};
use std::path::PathBuf;
use tao::monitor::MonitorHandle;
use tao::window::Window;
use tokio::runtime::Runtime;

/// Opens a web page in the person's browser. Only that: what else an address can start is not for the page to choose.
pub fn open(url: &str) -> Result<()> {
    if !url.starts_with("https://") || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("only https addresses can be opened");
    }
    open_page(url)
}

#[cfg(not(windows))]
fn open_page(url: &str) -> Result<()> {
    use std::process::{Command, Stdio};
    let program = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    let mut child = Command::new(program).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(windows)]
fn open_page(url: &str) -> Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: both texts end with a zero and outlive the call.
    let answer = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), url.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    // Anything up to 32 is an error.
    if answer as usize <= 32 {
        bail!("Windows could not open the browser");
    }
    Ok(())
}

#[cfg(windows)]
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().filter(|unit| *unit != 0).chain([0]).collect()
}

/// tao brings its events through an invisible window of its own, and the icon has
/// one too. A program that asks all windows to close, such as taskkill, would
/// destroy them, and the app would run on without reacting or without its icon.
#[cfg(windows)]
pub fn keep_events() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetClassNameW, WM_CLOSE};
    unsafe extern "system" fn stay(window: HWND, kind: u32, first: WPARAM, second: LPARAM, _: usize, _: usize) -> LRESULT {
        // SAFETY: passed on as it came.
        if kind == WM_CLOSE { 0 } else { unsafe { DefSubclassProc(window, kind, first, second) } }
    }
    unsafe extern "system" fn each(window: HWND, _: LPARAM) -> windows_sys::core::BOOL {
        let mut name = [0; 64];
        // SAFETY: the size matches the buffer, and the window belongs to this thread.
        unsafe {
            let size = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32);
            let name = String::from_utf16_lossy(&name[..size as usize]);
            if ["Tao Thread Event Target", "tray_icon_app"].contains(&name.as_str()) {
                SetWindowSubclass(window, Some(stay), 1, 0);
            }
        }
        1
    }
    // SAFETY: each has the asked form and is only called during this call.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), 0) };
}

#[cfg(target_os = "linux")]
pub fn copy(_: &Window, text: &str) -> Result<()> {
    let clipboard = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD);
    clipboard.set_text(text);
    clipboard.store();
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn copy(_: &Window, text: &str) -> Result<()> {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: the type is a constant of AppKit.
    if !board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }) {
        bail!("macOS did not take the text");
    }
    Ok(())
}

#[cfg(windows)]
pub fn copy(window: &Window, text: &str) -> Result<()> {
    use std::io::Error;
    use tao::platform::windows::WindowExtWindows;
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
    let text = wide(text);
    // SAFETY: the memory is as long as the text and belongs to the clipboard once it took it; else it is freed here.
    unsafe {
        // Another program may have it open for a moment.
        if !(0..10).any(|_| OpenClipboard(window.hwnd() as _) != 0 || { std::thread::sleep(std::time::Duration::from_millis(10)); false }) {
            return Err(Error::last_os_error().into());
        }
        let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(&text[..]));
        let place = if memory.is_null() { std::ptr::null_mut() } else { GlobalLock(memory) };
        let mut done = false;
        if !place.is_null() {
            std::ptr::copy_nonoverlapping(text.as_ptr(), place.cast(), text.len());
            GlobalUnlock(memory);
            done = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT.into(), memory).is_null();
        }
        let error = Error::last_os_error();
        if !done && !memory.is_null() {
            GlobalFree(memory);
        }
        CloseClipboard();
        if done { Ok(()) } else { Err(error.into()) }
    }
}

/// The size of a screen without its panels, where the system tells it.
pub fn room(screen: &MonitorHandle) -> (f64, f64) {
    #[cfg(target_os = "linux")]
    {
        use gtk::gdk::prelude::MonitorExt;
        use tao::platform::unix::MonitorHandleExtUnix;
        let area = screen.gdk_monitor().workarea();
        (area.width().into(), area.height().into())
    }
    #[cfg(windows)]
    {
        use tao::platform::windows::MonitorHandleExtWindows;
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: the structure is ours and tells its size.
        if unsafe { GetMonitorInfoW(screen.hmonitor() as _, &mut info) } != 0 {
            let (area, scale) = (info.rcWork, screen.scale_factor());
            return (f64::from(area.right - area.left) / scale, f64::from(area.bottom - area.top) / scale);
        }
        screen.size().to_logical::<f64>(screen.scale_factor()).into()
    }
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::MonitorHandleExtMacOS;
        let size = screen.size().to_logical::<f64>(screen.scale_factor());
        let Some(screen) = screen.ns_screen() else { return size.into() };
        // SAFETY: tao hands out a pointer to an NSScreen that is alive as long as the screen is.
        let area = unsafe { &*screen.cast::<objc2_app_kit::NSScreen>() }.visibleFrame();
        (area.size.width, area.size.height)
    }
}

/// Whether this desktop shows icons of programs; GNOME without the AppIndicator extension, as on Fedora, does not.
#[cfg(target_os = "linux")]
pub fn tray_shown(runtime: &Runtime) -> bool {
    let owned = async {
        let bus = zbus::fdo::DBusProxy::new(&zbus::Connection::session().await?).await?;
        anyhow::Ok(bus.name_has_owner("org.kde.StatusNotifierWatcher".try_into()?).await?)
    };
    runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(2), owned).await }).is_ok_and(|owned| owned.unwrap_or(false))
}

#[cfg(not(target_os = "linux"))]
pub fn tray_shown(_: &Runtime) -> bool {
    true
}

/// Asks a question and goes on with yes. The window keeps working meanwhile.
#[cfg(target_os = "linux")]
pub fn question(window: &Window, _: &Runtime, text: &str, yes: impl FnOnce() + Send + 'static) {
    use gtk::prelude::{DialogExt, GtkWindowExt, WidgetExt, WidgetExtManual};
    use tao::platform::unix::WindowExtUnix;
    let dialog = gtk::MessageDialog::new(Some(window.gtk_window()), gtk::DialogFlags::MODAL, gtk::MessageType::Question, gtk::ButtonsType::YesNo, text);
    dialog.set_title(crate::NAME);
    dialog.set_default_response(gtk::ResponseType::Yes);
    let yes = std::cell::Cell::new(Some(yes));
    dialog.connect_response(move |dialog, answer| {
        // SAFETY: nothing uses the dialog after its answer.
        unsafe { dialog.destroy() };
        if let Some(yes) = yes.take().filter(|_| answer == gtk::ResponseType::Yes) {
            yes();
        }
    });
    dialog.show();
}

#[cfg(not(target_os = "linux"))]
pub fn question(window: &Window, runtime: &Runtime, text: &str, yes: impl FnOnce() + Send + 'static) {
    let dialog = rfd::AsyncMessageDialog::new().set_title(crate::NAME).set_description(text).set_buttons(rfd::MessageButtons::YesNo).set_parent(window).show();
    runtime.spawn(async move {
        if dialog.await == rfd::MessageDialogResult::Yes {
            yes();
        }
    });
}

/// What a dialog for files is for.
pub enum Pick {
    File,
    Folder,
    /// A new file, with the name it proposes.
    Save(&'static str),
}

/// Files of one kind: its name and the endings.
type Filter = Option<(&'static str, &'static [&'static str])>;

/// Asks for a file or folder; nothing was picked when the person cancels.
#[cfg(target_os = "linux")]
pub fn choose(window: &Window, _: &Runtime, title: &str, filter: Filter, pick: Pick, picked: impl FnOnce(Option<PathBuf>) + Send + 'static) {
    use gtk::FileChooserAction::{Open, Save, SelectFolder};
    use gtk::prelude::{FileChooserExt, NativeDialogExt};
    use tao::platform::unix::WindowExtUnix;
    let (action, accept) = match pick {
        Pick::File => (Open, "_Open"),
        Pick::Folder => (SelectFolder, "_Open"),
        Pick::Save(_) => (Save, "_Save"),
    };
    let dialog = gtk::FileChooserNative::new(Some(title), Some(window.gtk_window()), action, Some(accept), Some("_Cancel"));
    dialog.set_modal(true);
    if let Pick::Save(name) = pick {
        dialog.set_current_name(name);
        dialog.set_do_overwrite_confirmation(true);
    }
    if let Some((name, endings)) = filter {
        let kind = gtk::FileFilter::new();
        kind.set_name(Some(name));
        endings.iter().for_each(|ending| kind.add_pattern(&format!("*.{ending}")));
        dialog.add_filter(kind);
    }
    // GTK does not keep the dialog; it lives in its own answer until that comes.
    let open = std::cell::Cell::new(Some((dialog.clone(), picked)));
    dialog.connect_response(move |dialog, answer| {
        if let Some((_, picked)) = open.take() {
            picked(dialog.filename().filter(|_| answer == gtk::ResponseType::Accept));
        }
    });
    dialog.show();
}

#[cfg(not(target_os = "linux"))]
pub fn choose(window: &Window, runtime: &Runtime, title: &str, filter: Filter, pick: Pick, picked: impl FnOnce(Option<PathBuf>) + Send + 'static) {
    let mut dialog = rfd::AsyncFileDialog::new().set_parent(window).set_title(title);
    if let Some((name, endings)) = filter {
        dialog = dialog.add_filter(name, endings);
    }
    let answer: std::pin::Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>> = match pick {
        Pick::File => Box::pin(dialog.pick_file()),
        Pick::Folder => Box::pin(dialog.pick_folder()),
        Pick::Save(name) => Box::pin(dialog.set_file_name(name).save_file()),
    };
    runtime.spawn(async move { picked(answer.await.map(|file| file.path().to_owned())) });
}

/// Tells about a failure that the page can't show.
#[cfg(target_os = "linux")]
pub fn failure(window: Option<&Window>, text: &str) {
    use gtk::prelude::{DialogExt, GtkWindowExt, WidgetExtManual};
    use tao::platform::unix::WindowExtUnix;
    let dialog = gtk::MessageDialog::new(window.map(|window| window.gtk_window()), gtk::DialogFlags::MODAL, gtk::MessageType::Error, gtk::ButtonsType::Close, text);
    dialog.set_title(crate::NAME);
    dialog.run();
    // SAFETY: nothing uses the dialog after its answer.
    unsafe { dialog.destroy() };
}

#[cfg(not(target_os = "linux"))]
pub fn failure(window: Option<&Window>, text: &str) {
    let dialog = rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title(crate::NAME).set_description(text);
    match window {
        Some(window) => dialog.set_parent(window).show(),
        None => dialog.show(),
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_web_pages_are_opened() {
        for bad in ["http://github.com", "file:///etc/passwd", "javascript:alert(1)", "-h", "https://a b", "https://a\nb", ""] {
            assert!(super::open(bad).is_err(), "{bad}");
        }
    }
}
