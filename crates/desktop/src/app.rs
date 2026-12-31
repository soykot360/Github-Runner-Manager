//! The window, its icon in the menu bar or notification area, and what happens to them.
use crate::page::{self, Page};
use crate::{BACKGROUND, NAME, notify, single, system};
use anyhow::{Context, Result, anyhow};
use ghrunner_backend::{Backend, Backup, Choice, Shell, watch};
use ghrunner_core::appupdate::relaunch;
use ghrunner_core::platform::VERSION;
use ghrunner_core::runners::Check;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Icon, Theme, Window, WindowBuilder};
use tokio::runtime::Runtime;
#[cfg(target_os = "linux")]
use crate::tray::Tray;
#[cfg(not(target_os = "linux"))]
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
#[cfg(not(target_os = "linux"))]
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::{NewWindowResponse, WebContext, WebView, WebViewBuilder};

pub const ICON: &[u8] = include_bytes!("../../../desktop/branding/icon-256.png");
const WIDTH: f64 = 1120.0;
const HEIGHT: f64 = 760.0;
/// The title bar and borders.
const FRAME: f64 = 48.0;
const DARK: (u8, u8, u8, u8) = (22, 22, 22, 255);
const LIGHT: (u8, u8, u8, u8) = (255, 255, 255, 255);

type Chosen = mpsc::Sender<Result<Option<PathBuf>>>;

/// What other threads ask of the window's own.
pub enum Ask {
    /// An event for the interface, with its details as JSON.
    Tell(&'static str, String),
    /// The page's process is gone; rebuild also replaces its view.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Recover { rebuild: bool },
    /// Opens the window, with the token some Linux desktops want for it.
    Show(Option<String>),
    /// Someone started this app again, maybe in another version.
    Again { args: Vec<String>, version: String },
    Restart,
    Choose(Choice, Chosen),
    Copy(String),
    Dark(bool),
    Problems(String),
    /// Started at login a minute ago.
    Settled,
    #[cfg(feature = "smoke")]
    Seen,
    Quit,
}

pub type Asker = EventLoopProxy<Ask>;

struct Desktop(Asker);

impl Shell for Desktop {
    fn progress(&self, event: Value) {
        let _ = self.0.send_event(Ask::Tell("runner:progress", event.to_string()));
    }

    fn choose(&self, choice: Choice) -> Result<Option<PathBuf>> {
        let (answer, chosen) = mpsc::channel();
        self.0.send_event(Ask::Choose(choice, answer)).map_err(|_| anyhow!("the window is closed"))?;
        chosen.recv().context("the window is closed")?
    }

    fn at_login(&self) -> Result<bool> {
        crate::login::enabled()
    }

    fn set_at_login(&self, on: bool) -> Result<()> {
        if on { crate::login::enable() } else { crate::login::disable() }
    }
}

pub fn picture(png: &[u8]) -> (Vec<u8>, u32, u32) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().expect("a picture of this app");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a small picture")];
    let info = reader.next_frame(&mut pixels).expect("a picture of this app");
    pixels.truncate(info.buffer_size());
    if info.color_type == png::ColorType::GrayscaleAlpha {
        pixels = pixels.chunks(2).flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]]).collect();
    }
    (pixels, info.width, info.height)
}

pub fn state(problems: &[Check]) -> String {
    match problems {
        [] => "No problems found".into(),
        [problem] => format!("{}: {}", problem.name, problem.detail),
        _ => format!("{} problems; see Health and backup", problems.len()),
    }
}

/// The size of the first window: smaller on a screen with less room.
fn first_size(screen: Option<(f64, f64)>) -> (f64, f64) {
    match screen {
        Some((width, height)) if width > 0.0 && height > FRAME => (WIDTH.min(width), HEIGHT.min(height - FRAME)),
        _ => (WIDTH, HEIGHT),
    }
}

fn open_window(target: &EventLoopWindowTarget<Ask>, background: bool) -> Result<Window> {
    let screen = target.primary_monitor().or_else(|| target.available_monitors().next());
    let screen = screen.map(|screen| (screen.position().to_logical::<f64>(screen.scale_factor()), system::room(&screen)));
    let (width, height) = first_size(screen.map(|(_, room)| room));
    let mut builder = WindowBuilder::new().with_title(NAME).with_inner_size(LogicalSize::new(width, height)).with_min_inner_size(LogicalSize::new(600.0, 400.0)).with_visible(false);
    if let Some((at, (room_x, room_y))) = screen.filter(|_| !cfg!(target_os = "linux")) {
        builder = builder.with_position(LogicalPosition::new(at.x + ((room_x - width) / 2.0).max(0.0), at.y + ((room_y - height - FRAME) / 2.0).max(0.0)));
    }
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowBuilderExtWindows;
        // The class of earlier versions: the installers find the running app by it.
        builder = builder.with_window_classname("WailsWebviewWindow");
    }
    let (pixels, w, h) = picture(ICON);
    let window = builder.with_window_icon(Some(Icon::from_rgba(pixels, w, h)?)).build(target)?;
    window.set_background_color(Some(if window.theme() == Theme::Dark { DARK } else { LIGHT }));
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::GtkWindowExt;
        use tao::platform::unix::WindowExtUnix;
        window.gtk_window().set_position(gtk::WindowPosition::Center);
    }
    if !background {
        window.set_visible(true);
    }
    Ok(window)
}

fn open_view(window: &Window, context: &mut WebContext, page: Page, asker: &Asker) -> Result<WebView> {
    let page = Arc::new(page);
    let builder = WebViewBuilder::new_with_web_context(context)
        .with_asynchronous_custom_protocol(page::SCHEME.into(), move |_, request, answer| page.answer(request, answer))
        .with_navigation_handler(|url| page::own(&url))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_drag_drop_handler(|_| true)
        .with_background_color(if window.theme() == Theme::Dark { DARK } else { LIGHT })
        .with_devtools(cfg!(debug_assertions))
        .with_url(page::START);
    #[cfg(feature = "smoke")]
    let builder = builder.with_initialization_script(page::SMOKE);
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().context("the window has no room for its page")?)
    };
    #[cfg(target_os = "macos")]
    let builder = {
        use wry::WebViewBuilderExtDarwin;
        let asker = asker.clone();
        builder.with_on_web_content_process_terminate_handler(move || drop(asker.send_event(Ask::Recover { rebuild: false })))
    };
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(window);
    let view = view.context("could not open the page of the window")?;
    #[cfg(windows)]
    watch_view(&view, asker.clone())?;
    #[cfg(target_os = "linux")]
    let _ = asker; // WebKitGTK is left as in earlier versions
    Ok(view)
}

/// Reports when a process of WebView2 is gone: the window would stay blank.
/// Processes that WebView2 starts again by itself are left to it.
#[cfg(windows)]
fn watch_view(view: &WebView, asker: Asker) -> Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use wry::WebViewExtWindows;
    let failed = webview2_com::ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND_UNKNOWN_PROCESS_EXITED;
        if let Some(args) = args {
            // SAFETY: kind outlives the call.
            unsafe { args.ProcessFailedKind(&mut kind)? };
        }
        let rebuild = kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
        if rebuild || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE {
            let _ = asker.send_event(Ask::Recover { rebuild });
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: the view is open, and token outlives the call.
    unsafe { view.webview().add_ProcessFailed(&failed, &mut token) }.context("could not watch the page of the window")
}

/// Whether a page that broke is opened again: not over and over.
fn may_recover(earlier: &mut Vec<Instant>, now: Instant) -> bool {
    earlier.retain(|at| now.duration_since(*at) < Duration::from_secs(60));
    earlier.push(now);
    earlier.len() <= 3
}

/// The icon that keeps the app running while its window is closed. Linux has its own.
#[cfg(not(target_os = "linux"))]
struct Tray {
    icon: TrayIcon,
    state: MenuItem,
}

#[cfg(not(target_os = "linux"))]
impl Tray {
    fn tell(&self, _: &Runtime, text: &str) {
        self.state.set_text(text);
        let _ = self.icon.set_tooltip(Some(format!("{NAME}: {text}")));
    }
}

#[cfg(not(target_os = "linux"))]
const OPEN: &str = "open";
#[cfg(not(target_os = "linux"))]
const QUIT: &str = "quit";

#[cfg(not(target_os = "linux"))]
fn open_tray() -> Result<Tray> {
    let menu = Menu::new();
    let line = MenuItem::new(state(&[]), false, None);
    let open = MenuItem::with_id(OPEN, format!("Open {NAME}"), true, None);
    let quit = MenuItem::with_id(QUIT, format!("Quit {NAME}"), true, None);
    menu.append_items(&[&line, &PredefinedMenuItem::separator(), &open, &PredefinedMenuItem::separator(), &quit])?;
    // Black on clear: macOS draws it in the menu bar's colour, and a click opens the menu, as others there do.
    let mac = cfg!(target_os = "macos");
    let (pixels, w, h) = picture(if mac { include_bytes!("../../../desktop/branding/tray-template.png") } else { ICON });
    let builder = TrayIconBuilder::new().with_id("ghrunner-desktop").with_menu(Box::new(menu)).with_menu_on_left_click(mac);
    let icon = tray_icon::Icon::from_rgba(pixels, w, h)?;
    #[cfg(target_os = "macos")]
    let builder = builder.with_icon_templated(icon);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(icon);
    let icon = builder.with_tooltip(NAME).build()?;
    Ok(Tray { icon, state: line })
}

/// The Edit menu is also what makes copy and paste work on macOS.
#[cfg(target_os = "macos")]
fn open_menu() -> Result<Menu> {
    use tray_icon::menu::Submenu;
    let line = PredefinedMenuItem::separator;
    let app = Submenu::with_items(
        NAME,
        true,
        &[
            &PredefinedMenuItem::about(None, None),
            &line(),
            &PredefinedMenuItem::services(None),
            &line(),
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &line(),
            &MenuItem::with_id(QUIT, format!("Quit {NAME}"), true, Some("Cmd+Q".parse()?)),
        ],
    )?;
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &line(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    )?;
    let window = Submenu::with_items(
        "Window",
        true,
        &[&PredefinedMenuItem::minimize(None), &PredefinedMenuItem::zoom(None), &PredefinedMenuItem::fullscreen(None), &line(), &PredefinedMenuItem::close_window(None)],
    )?;
    let help = Submenu::with_items("Help", true, &[&MenuItem::with_id(CHECK, "Check for Updates", true, None)])?;
    let menu = Menu::with_items(&[&app, &edit, &window, &help])?;
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();
    help.set_as_help_menu_for_nsapp();
    Ok(menu)
}

#[cfg(not(target_os = "linux"))]
const CHECK: &str = "check";

fn show(window: &Window, token: Option<String>) {
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::{GtkWindowExt, WidgetExt};
        use tao::platform::unix::WindowExtUnix;
        let window = window.gtk_window();
        if let Some(token) = token {
            window.set_startup_id(&token);
        }
        window.show_all();
        window.deiconify();
        window.present();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = token;
        window.set_visible(true);
        window.set_minimized(false);
        window.set_focus();
    }
}

fn backup(kind: Backup) -> (&'static str, &'static str, &'static [&'static str]) {
    match kind {
        Backup::Profiles => ("profiles", "profiles.grmbackup", &["grmbackup"]),
        // json: version 1 backups
        Backup::RunnerState => ("runner state", "runner-state.grmstate", &["grmstate", "json"]),
    }
}

/// The dialog opens on the window's thread; its answer is awaited elsewhere.
fn choose(window: &Window, runtime: &Runtime, choice: Choice, answer: Chosen) {
    use system::Pick;
    let (title, filter, pick) = match choice {
        Choice::Open(kind) => {
            let (kind, _, endings) = backup(kind);
            (format!("Open a {kind} backup"), Some(("Runner Manager backup", endings)), Pick::File)
        }
        Choice::Save(kind) => {
            let (kind, name, endings) = backup(kind);
            (format!("Save an encrypted {kind} backup"), Some(("Runner Manager backup", endings)), Pick::Save(name))
        }
        Choice::AppKey => ("Choose the GitHub App private key".into(), Some(("Private key", &["pem"][..])), Pick::File),
        Choice::DownloadFolder => ("Choose where to save the application update".into(), None, Pick::Folder),
        Choice::Package => ("Choose a downloaded application package".into(), None, Pick::File),
        Choice::Folder => ("Choose a folder".into(), None, Pick::Folder),
        Choice::SaveLog => ("Save the log".into(), Some(("Text", &["txt", "log"][..])), Pick::Save("runner-log.txt")),
        Choice::SaveAudit => ("Save the audit trail".into(), Some(("JSON Lines", &["jsonl"][..])), Pick::Save("audit-trail.jsonl")),
        Choice::SaveFleet => ("Save the fleet file".into(), Some(("Fleet file", &["json", "yaml", "yml"][..])), Pick::Save("fleet.json")),
        Choice::OpenFleet => ("Open a fleet file".into(), Some(("Fleet file", &["json", "yaml", "yml"][..])), Pick::File),
    };
    system::choose(window, runtime, &title, filter, pick, move |path| {
        let _ = answer.send(Ok(path));
    });
}

/// Asks before it switches to a version installed while this one kept running, because quitting ends whatever is still
/// going on in the window.
fn offer_restart(window: &Window, runtime: &Runtime, asker: &Asker, version: &str) {
    let text = format!("Version {version} is installed, but {VERSION} is still running. Restart now? Wait for anything in progress to finish first.");
    let asker = asker.clone();
    system::question(window, runtime, &text, move || {
        let _ = asker.send_event(Ask::Restart);
    });
}

/// Restarts from where the program was at its start: once an update replaces the file, Linux reports it as deleted.
fn restart(window: &Window, program: &Path) -> bool {
    match relaunch(program) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("could not start {}: {error}", program.display());
            system::failure(Some(window), "The new version did not start. Quit the app from its icon, then open it again.");
            false
        }
    }
}

/// Where the web view keeps the interface's own settings, the same as in earlier versions.
fn data_folder() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "linux") {
        Some(var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local/share")))?.join("ghrunner-desktop"))
    } else if cfg!(windows) {
        Some(var("APPDATA")?.join(std::env::current_exe().ok()?.file_name()?))
    } else {
        None
    }
}

fn watch_runners(runtime: &Runtime, backend: Arc<Backend>, asker: Asker) {
    runtime.spawn(async move {
        let notifier = notify::Notifier::new(asker.clone());
        let changed = |problems: &[Check]| {
            let _ = asker.send_event(Ask::Problems(state(problems)));
        };
        watch(&backend, Duration::from_mins(1), changed, |problem| notifier.show(&problem.name, &problem.detail)).await;
    });
}

pub fn launch(runtime: Runtime, background: bool) -> Result<()> {
    let program = ghrunner_core::platform::program().context("could not find this program")?;
    #[cfg(target_os = "linux")]
    gtk::glib::set_prgname(Some(crate::ID)); // by this, desktops find the app's icon and name
    #[allow(unused_mut)]
    let mut events: EventLoop<Ask> = EventLoopBuilder::with_user_event().build();
    #[cfg(windows)]
    system::keep_events();
    let asker = events.create_proxy();
    let smoke = cfg!(feature = "smoke");
    // macOS itself opens the running app again. A test of a package must run by itself.
    if !cfg!(target_os = "macos") && !smoke && single::handed_over(&runtime, &asker) {
        return Ok(());
    }
    let window = open_window(&events, background)?;
    let backend = Arc::new(Backend::new(Arc::new(Desktop(asker.clone()))));
    let mut context = WebContext::new(data_folder());
    let page = {
        let (backend, handle, asker) = (backend.clone(), runtime.handle().clone(), asker.clone());
        move || Page::new(backend.clone(), handle.clone(), asker.clone())
    };
    let mut view = match open_view(&window, &mut context, page(), &asker) {
        Ok(view) => Some(view),
        Err(error) => {
            system::failure(None, &format!("{NAME} could not open its window. {error:#}"));
            return Err(error);
        }
    };
    #[cfg(target_os = "macos")]
    let menu = open_menu()?;

    #[cfg(not(target_os = "linux"))]
    let from_menu = asker.clone();
    #[cfg(not(target_os = "linux"))]
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let _ = from_menu.send_event(match event.id().as_ref() {
            OPEN => Ask::Show(None),
            QUIT => Ask::Quit,
            CHECK => Ask::Tell("application:update-check", "null".into()),
            _ => return,
        });
    })));
    #[cfg(not(target_os = "linux"))]
    let from_icon = asker.clone();
    #[cfg(not(target_os = "linux"))]
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, activation_token, .. } = event
            && !cfg!(target_os = "macos")
        {
            let _ = from_icon.send_event(Ask::Show(activation_token));
        }
    }));
    let later = asker.clone();
    if smoke || background {
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(if smoke { 30 } else { 60 })).await;
            let _ = later.send_event(if smoke { Ask::Quit } else { Ask::Settled });
        });
    }

    let mut tray = None;
    let mut shown = state(&[]);
    let mut recovered = vec![];
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        #[cfg(target_os = "macos")]
        let _ = &menu;
        match event {
            Event::NewEvents(tao::event::StartCause::Init) => {
                #[cfg(target_os = "linux")]
                let opened = {
                    let asker = asker.clone();
                    Tray::open(&runtime, move |ask| _ = asker.send_event(ask))
                };
                #[cfg(not(target_os = "linux"))]
                let opened = open_tray();
                tray = opened.inspect_err(|error| eprintln!("the icon is not available: {error:#}")).ok();
                #[cfg(windows)]
                system::keep_events(); // the icon's window exists only now
                if !smoke {
                    watch_runners(&runtime, backend.clone(), asker.clone());
                }
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                // Without an icon nothing would be left to open or quit it with.
                if tray.is_some() && system::tray_shown(&runtime) {
                    window.set_visible(false);
                } else {
                    *flow = ControlFlow::Exit;
                }
            }
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => show(&window, None),
            Event::UserEvent(ask) => match ask {
                Ask::Tell(name, detail) => {
                    if let Some(view) = &view {
                        let _ = view.evaluate_script(&page::event(name, &detail));
                    }
                }
                Ask::Recover { rebuild } => {
                    eprintln!("the page of the window stopped");
                    if may_recover(&mut recovered, Instant::now()) {
                        if rebuild {
                            view = None; // the old one must let go of the window first
                            view = open_view(&window, &mut context, page(), &asker).inspect_err(|error| eprintln!("{error:#}")).ok();
                        } else if let Some(view) = &view {
                            let _ = view.reload(); // load_url would need the address as WebView2 knows it
                        }
                    }
                }
                Ask::Show(token) => show(&window, token),
                Ask::Again { args, version } => {
                    if args.iter().any(|arg| arg == BACKGROUND) {
                        return;
                    }
                    show(&window, None);
                    if !version.is_empty() && version != VERSION {
                        offer_restart(&window, &runtime, &asker, &version);
                    }
                }
                Ask::Restart => {
                    if restart(&window, &program) {
                        *flow = ControlFlow::Exit;
                    }
                }
                Ask::Choose(choice, answer) => choose(&window, &runtime, choice, answer),
                Ask::Copy(text) => {
                    if let Err(error) = system::copy(&window, &text) {
                        eprintln!("could not copy: {error:#}");
                    }
                }
                Ask::Dark(dark) => {
                    let colour = if dark { DARK } else { LIGHT };
                    window.set_background_color(Some(colour));
                    if let Some(view) = &view {
                        let _ = view.set_background_color(colour);
                    }
                }
                Ask::Problems(text) => {
                    if let Some(tray) = tray.as_ref().filter(|_| text != shown) {
                        tray.tell(&runtime, &text);
                        shown = text;
                    }
                }
                Ask::Settled => {
                    if !window.is_visible() && (tray.is_none() || !system::tray_shown(&runtime)) {
                        window.set_visible(true);
                        window.set_minimized(true);
                    }
                }
                #[cfg(feature = "smoke")]
                Ask::Seen => std::process::exit(0),
                Ask::Quit if smoke => {
                    eprintln!("desktop smoke did not render the accounts view after database and vault initialization");
                    *flow = ControlFlow::ExitWithCode(1);
                }
                Ask::Quit => *flow = ControlFlow::Exit,
            },
            _ => {}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str) -> Check {
        Check { name: name.into(), ok: false, detail: "detail".into() }
    }

    #[test]
    fn a_broken_page_is_not_opened_again_for_ever() {
        let (start, mut earlier) = (Instant::now(), vec![]);
        let at = |second| start + Duration::from_secs(second);
        assert!([0, 1, 2].iter().all(|second| may_recover(&mut earlier, at(*second))));
        assert!(!may_recover(&mut earlier, at(3)));
        assert!(may_recover(&mut earlier, at(100)));
    }

    #[test]
    fn the_icon_tells_what_is_wrong() {
        assert_eq!(state(&[]), "No problems found");
        assert_eq!(state(&[check("Runner")]), "Runner: detail");
        assert_eq!(state(&[check("a"), check("b")]), "2 problems; see Health and backup");
    }

    #[test]
    fn the_first_window_fits_the_screen() {
        assert_eq!(first_size(None), (1120.0, 760.0));
        assert_eq!(first_size(Some((1920.0, 1080.0))), (1120.0, 760.0));
        assert_eq!(first_size(Some((1024.0, 700.0))), (1024.0, 652.0));
    }

    #[test]
    fn pictures_have_four_bytes_a_pixel() {
        for file in [ICON, include_bytes!("../../../desktop/branding/tray-template.png")] {
            let (pixels, width, height) = picture(file);
            assert_eq!(pixels.len(), (width * height * 4) as usize);
        }
    }
}
