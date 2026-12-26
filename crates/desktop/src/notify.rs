//! Notifications about this computer's runners. A desktop without them must not keep the app from running.
use crate::app::Asker;
#[cfg(not(windows))]
use crate::app::Ask;

#[cfg(target_os = "linux")]
pub struct Notifier(tokio::sync::mpsc::UnboundedSender<(String, String)>);

#[cfg(target_os = "linux")]
impl Notifier {
    pub fn new(asker: Asker) -> Notifier {
        let (sender, mut wanted) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
        tokio::spawn(async move {
            while let Some((title, body)) = wanted.recv().await {
                let asker = asker.clone();
                tokio::spawn(async move {
                    if let Err(error) = linux::show(&title, &body, &asker).await {
                        eprintln!("could not show a notification: {error}");
                    }
                });
            }
        });
        Notifier(sender)
    }

    pub fn show(&self, title: &str, body: &str) {
        let _ = self.0.send((title.into(), body.into()));
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use futures_util::StreamExt;
    use std::collections::HashMap;
    use zbus::Variant;

    #[zbus::proxy(interface = "org.freedesktop.Notifications", default_service = "org.freedesktop.Notifications", default_path = "/org/freedesktop/Notifications")]
    trait Notifications {
        fn notify(&self, app: &str, replaces: u32, icon: &str, title: &str, body: &str, actions: &[&str], hints: HashMap<&str, Variant<'_>>, timeout: i32) -> zbus::Result<u32>;
        #[zbus(signal)]
        fn action_invoked(&self, id: u32, action: String);
        #[zbus(signal)]
        fn notification_closed(&self, id: u32, reason: u32);
        #[zbus(signal)]
        fn activation_token(&self, id: u32, token: String);
    }

    /// Shows it and waits until it is chosen, which opens the window, or gone.
    pub async fn show(title: &str, body: &str, asker: &Asker) -> zbus::Result<()> {
        let bus = zbus::Connection::session().await?;
        let server = NotificationsProxy::new(&bus).await?;
        let (mut chosen, mut closed, mut tokens) = (server.receive_action_invoked().await?, server.receive_notification_closed().await?, server.receive_activation_token().await?);
        let hints = HashMap::from([("desktop-entry", Variant::from(crate::ID)), ("urgency", Variant::from(1u8))]);
        // The body may hold markup; what a runner is called is not.
        let body = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let id = server.notify(crate::NAME, 0, crate::ID, title, &body, &["default", "Open"], hints, -1).await?;
        let mut token = None;
        loop {
            tokio::select! {
                biased;
                Some(signal) = tokens.next() => {
                    if let Some(args) = signal.args().ok().filter(|args| args.id == id) {
                        token = Some(args.token.clone());
                    }
                }
                Some(signal) = chosen.next() => {
                    if signal.args().is_ok_and(|args| args.id == id) {
                        let _ = asker.send_event(Ask::Show(token));
                        return Ok(());
                    }
                }
                Some(signal) = closed.next() => {
                    if signal.args().is_ok_and(|args| args.id == id) {
                        return Ok(());
                    }
                }
                else => return Ok(()),
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub struct Notifier(Option<mac::Center>);

#[cfg(target_os = "macos")]
impl Notifier {
    pub fn new(asker: Asker) -> Notifier {
        Notifier(mac::Center::new(asker))
    }

    pub fn show(&self, title: &str, body: &str) {
        if let Some(center) = &self.0 {
            center.show(title, body);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send};
    use objc2_foundation::{NSBundle, NSError, NSString};
    use objc2_user_notifications::*;

    define_class!(
        // SAFETY: NSObject has no conditions for its subclasses, and this has no Drop.
        #[unsafe(super(NSObject))]
        #[name = "GRMNotificationDelegate"]
        #[ivars = Asker]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn present(&self, _: &UNUserNotificationCenter, _: &UNNotification, done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>) {
                done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn chosen(&self, _: &UNUserNotificationCenter, _: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
                let _ = self.ivars().send_event(Ask::Show(None));
                done.call(());
            }
        }
    );

    pub struct Center {
        center: Retained<UNUserNotificationCenter>,
        // The center does not keep it alive.
        _delegate: Retained<Delegate>,
    }

    // SAFETY: the center may be used from any thread, and the delegate only holds a sender.
    unsafe impl Send for Center {}
    unsafe impl Sync for Center {}

    impl Center {
        /// None outside an installed app, where macOS has no notifications to offer and would end the program.
        pub fn new(asker: Asker) -> Option<Center> {
            NSBundle::mainBundle().bundleIdentifier()?;
            let center = UNUserNotificationCenter::currentNotificationCenter();
            // SAFETY: the plain initialiser of NSObject.
            let delegate: Retained<Delegate> = unsafe { msg_send![super(Delegate::alloc().set_ivars(asker)), init] };
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            Some(Center { center, _delegate: delegate })
        }

        /// Asks for permission first, which macOS remembers.
        pub fn show(&self, title: &str, body: &str) {
            let content = UNMutableNotificationContent::new();
            content.setTitle(&NSString::from_str(title));
            content.setBody(&NSString::from_str(body));
            let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&format!("{title} {body}")), &content, None);
            let center = self.center.clone();
            let allowed = RcBlock::new(move |allowed: Bool, _: *mut NSError| {
                if allowed.as_bool() {
                    center.addNotificationRequest_withCompletionHandler(&request, None);
                }
            });
            self.center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &allowed);
        }
    }
}

#[cfg(windows)]
pub struct Notifier;

#[cfg(windows)]
impl Notifier {
    pub fn new(_: Asker) -> Notifier {
        Notifier
    }

    pub fn show(&self, title: &str, body: &str) {
        if let Err(error) = windows::show(title, body) {
            eprintln!("could not show a notification: {error}");
        }
    }
}

/// With the shell's own function: it belongs to an icon in the notification area that goes away after it.
#[cfg(windows)]
mod windows {
    use crate::system::wide;
    use std::io::{Error, Result};
    use std::ptr::null_mut;
    use std::sync::mpsc;
    use std::time::Duration;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const SHOWN: Duration = Duration::from_secs(15);

    /// Returns once Windows has accepted it.
    pub fn show(title: &str, body: &str) -> Result<()> {
        let (title, body) = (title.to_owned(), body.to_owned());
        let (accepted, answer) = mpsc::channel();
        // A window belongs to the thread that made it.
        std::thread::spawn(move || {
            // SAFETY: the texts end with a zero; the window and the icon are given back at the end.
            unsafe {
                // A window that is never shown and gets no broadcasts.
                let window = CreateWindowExW(0, wide("STATIC").as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), null_mut(), std::ptr::null());
                if window.is_null() {
                    let _ = accepted.send(Err(Error::last_os_error()));
                    return;
                }
                let mut icon = null_mut();
                if let Ok(program) = std::env::current_exe() {
                    ExtractIconExW(wide(&program.to_string_lossy()).as_ptr(), 0, null_mut(), &mut icon, 1);
                }
                let own = !icon.is_null();
                let mut data = NOTIFYICONDATAW {
                    cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: window,
                    uID: 1,
                    uFlags: NIF_ICON | NIF_TIP | NIF_INFO,
                    dwInfoFlags: NIIF_WARNING,
                    hIcon: if own { icon } else { LoadIconW(null_mut(), IDI_APPLICATION) },
                    ..Default::default()
                };
                fill(&mut data.szTip, crate::NAME);
                fill(&mut data.szInfoTitle, &title);
                fill(&mut data.szInfo, &body);
                let shown = Shell_NotifyIconW(NIM_ADD, &data) != 0;
                let _ = accepted.send(if shown { Ok(()) } else { Err(Error::last_os_error()) });
                if shown {
                    std::thread::sleep(SHOWN);
                    Shell_NotifyIconW(NIM_DELETE, &data);
                }
                if own {
                    DestroyIcon(icon);
                }
                DestroyWindow(window);
            }
        });
        answer.recv().unwrap_or_else(|_| Err(Error::other("the notification was dropped")))
    }

    /// Copies text into a fixed field that ends with a zero, cutting it to fit.
    fn fill(field: &mut [u16], text: &str) {
        let room = field.len() - 1;
        field.iter_mut().zip(text.encode_utf16().take(room)).for_each(|(place, unit)| *place = unit);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn long_texts_are_cut() {
            let mut field = [0; 256];
            fill(&mut field, &"x".repeat(300));
            assert_eq!((field[254], field[255]), (u16::from(b'x'), 0));
        }
    }
}
