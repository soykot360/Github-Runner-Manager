//! What opens above the page: dialogs, menus and the list of the repository picker, with their keyboard behaviour.

use std::cell::{Cell, RefCell};

use gloo::events::{EventListener, EventListenerOptions, EventListenerPhase};
use wasm_bindgen::prelude::*;
use web_sys::{Document, DomRect, Element, HtmlElement, Node, ResizeObserver, Window};
use yew::prelude::*;

use crate::i18n::{t, tr};
use crate::carbon::*;
use crate::state::*;

pub fn window() -> Window {
    web_sys::window().expect("the interface runs in a window")
}
pub fn document() -> Document {
    window().document().expect("the window has a document")
}
fn body() -> Element {
    document().body().expect("the document has a body").into()
}
fn active() -> Option<HtmlElement> {
    document().active_element()?.dyn_into().ok()
}

thread_local! {
    static LAST_PRESSED: RefCell<Option<Element>> = const { RefCell::new(None) };
    static MOUSE_DOWN: Cell<bool> = const { Cell::new(false) };
    static LAST_OPENER: RefCell<Option<Element>> = const { RefCell::new(None) };
    static OPEN_DIALOGS: Cell<usize> = const { Cell::new(0) };
    static TO_HEADING: Cell<bool> = const { Cell::new(false) };
}

/// The control a dialog returns focus to: a menu item stands for its menu button.
fn control(element: Option<Element>) -> Option<Element> {
    let element = element?;
    if matches!(element.closest(".cds--menu"), Ok(Some(_))) {
        return document().query_selector(".cds--menu-button__trigger--open").ok()?;
    }
    Some(element)
}

/// WebKit does not focus buttons on click, so the last pressed control is used when nothing has focus.
pub fn follow_presses() {
    let capture = EventListenerOptions { phase: EventListenerPhase::Capture, passive: true };
    let listen = |kind: &'static str, work: fn(&Event)| EventListener::new_with_options(&document(), kind, capture, work).forget();
    listen("pointerdown", |event| {
        let target = event.target().and_then(|target| target.dyn_into::<Element>().ok());
        let pressed = target.and_then(|target| target.closest("button, a, input, select, [tabindex]").ok()?);
        LAST_PRESSED.set(control(pressed));
    });
    listen("mousedown", |_| MOUSE_DOWN.set(true));
    listen("mouseup", |_| MOUSE_DOWN.set(false));
    listen("dragend", |_| MOUSE_DOWN.set(false));
}

/// Call before closing a dialog whose action moves the user elsewhere: focus goes to the page heading.
pub fn return_focus_to_heading() {
    TO_HEADING.set(true);
}

pub fn next_frame(work: impl FnOnce() + 'static) {
    let _ = window().request_animation_frame(Closure::once_into_js(work).unchecked_ref());
}

/// Watches an element's size until it is dropped.
pub struct ResizeWatch(ResizeObserver, #[allow(dead_code)] Closure<dyn Fn()>);

impl Drop for ResizeWatch {
    fn drop(&mut self) {
        self.0.disconnect();
    }
}

pub fn on_resize(element: &Element, work: impl Fn() + 'static) -> ResizeWatch {
    let work = Closure::<dyn Fn()>::new(work);
    let observer = ResizeObserver::new(work.as_ref().unchecked_ref()).expect("the web view has ResizeObserver");
    observer.observe(element);
    ResizeWatch(observer, work)
}

/// The padding above and below what an element holds.
fn padding(element: &Element) -> f64 {
    let Some(style) = window().get_computed_style(element).ok().flatten() else { return 0.0 };
    let side = |name| style.get_property_value(name).ok().and_then(|size| size.trim_end_matches("px").parse::<f64>().ok()).unwrap_or_default();
    side("padding-top") + side("padding-bottom")
}

const TABBABLE: &str = "a[href], button:not([disabled]):not([tabindex=\"-1\"]), input:not([disabled]):not([tabindex=\"-1\"]), select:not([disabled]), \
    textarea:not([disabled]), summary, [tabindex]:not([tabindex=\"-1\"])";

fn all(root: &Element, selector: &str) -> Vec<HtmlElement> {
    let found = root.query_selector_all(selector).ok();
    found.map(|found| (0..found.length()).filter_map(|index| found.get(index)?.dyn_into().ok()).collect()).unwrap_or_default()
}

/// Whether the browser can focus it now. One radio button stands for its group.
fn reachable(element: &HtmlElement) -> bool {
    if element.get_client_rects().length() == 0 {
        return false;
    }
    match element.dyn_ref::<web_sys::HtmlInputElement>() {
        Some(input) if input.type_() == "radio" && !input.checked() => {
            let group = format!("input[type=radio][name=\"{}\"]:checked", input.name());
            !matches!(document().query_selector(&group), Ok(Some(_)))
        }
        _ => true,
    }
}

#[derive(Properties, PartialEq)]
pub struct DialogProps {
    pub heading: AttrValue,
    /// Small text above the heading, such as the target.
    #[prop_or_default]
    pub label: AttrValue,
    /// xs, sm or lg; Carbon's own size without one.
    #[prop_or_default]
    pub size: &'static str,
    /// Without buttons of its own.
    #[prop_or_default]
    pub passive: bool,
    #[prop_or_default]
    pub danger: bool,
    #[prop_or_default]
    pub scrolling: bool,
    #[prop_or_default]
    pub primary: AttrValue,
    #[prop_or("Cancel".into())]
    pub secondary: AttrValue,
    #[prop_or_default]
    pub disabled: bool,
    /// Enter in a field presses the primary button.
    #[prop_or_default]
    pub enter: bool,
    pub onclose: Callback<()>,
    #[prop_or_default]
    pub onsubmit: Callback<()>,
    /// What the secondary button does instead of closing.
    #[prop_or_default]
    pub onsecondary: Option<Callback<()>>,
    #[prop_or_default]
    pub node: NodeRef,
    pub children: Html,
}

#[derive(Clone, Default)]
struct Opener(Option<Element>);

/// A dialog, mounted only while open. It renders on the body and makes the application inert behind it, so no engine can
/// tab to background controls, and gives focus back to the control that opened it (the first dialog's opener when one
/// dialog replaces another).
#[component]
pub fn Dialog(props: &DialogProps) -> Html {
    let id = use_id("modal-id");
    let root = use_node_ref();
    let container = props.node.clone();
    let content = use_node_ref();
    let close = use_latest(Some(props.onclose.clone()));
    let overflows = use_d::<bool>();
    let short = use_d::<bool>();
    let outside = use_d::<bool>();

    let opener = use_s(|| {
        let focused = active().map(Element::from);
        if focused.as_ref().is_some_and(|element| matches!(element.closest(".cds--modal"), Ok(Some(_)))) {
            return Opener(LAST_OPENER.with_borrow(Clone::clone));
        }
        let pressed = LAST_PRESSED.take();
        let opener = match focused {
            Some(element) if element != body() => control(Some(element)),
            // What a dialog that is just gone had focused or pressed: the opener of that one is meant.
            _ if pressed.as_ref().is_some_and(|element| !element.is_connected()) => return Opener(LAST_OPENER.with_borrow(Clone::clone)),
            _ => pressed,
        };
        LAST_OPENER.set(opener.clone());
        Opener(opener)
    });
    {
        let (root, container, danger) = (root.clone(), container.clone(), props.danger);
        use_effect_with((), move |()| {
            // Kept here, because the state is gone when the dialog closes.
            let opener = opener.get();
            OPEN_DIALOGS.set(OPEN_DIALOGS.get() + 1);
            let app = || document().get_element_by_id("root");
            if let Some(app) = app() {
                let _ = app.set_attribute("inert", "");
            }
            let _ = body().class_list().add_1("cds--body--with-modal-open");
            if let Some(dialog) = container.cast::<Element>() {
                let first = |selector: &str| dialog.query_selector(selector).ok().flatten();
                let target = first("[data-modal-primary-focus]").or_else(|| danger.then(|| first(".cds--modal-footer .cds--btn--secondary")).flatten()).or_else(|| first(".cds--modal-footer .cds--btn:last-child")).or_else(|| first(".cds--modal-close"));
                // A button that is still disabled can't take focus; the dialog itself can.
                let target = target.filter(|target| !target.matches(":disabled").unwrap_or(false)).unwrap_or_else(|| dialog.clone());
                if let Ok(target) = target.dyn_into::<HtmlElement>() {
                    let _ = target.focus();
                }
            }
            let escape = EventListener::new(&document(), "keydown", move |event| {
                if event.unchecked_ref::<KeyboardEvent>().key() != "Escape" {
                    return;
                }
                let open = all(&body(), ".cds--modal.is-visible");
                if root.cast::<HtmlElement>().is_some_and(|root| open.last() == Some(&root))
                    && let Some(close) = close.get()
                {
                    close.emit(());
                }
            });
            move || {
                drop(escape);
                OPEN_DIALOGS.set(OPEN_DIALOGS.get() - 1);
                if OPEN_DIALOGS.get() > 0 {
                    return;
                }
                if let Some(app) = app() {
                    let _ = app.remove_attribute("inert");
                }
                let _ = body().class_list().remove_1("cds--body--with-modal-open");
                next_frame(move || {
                    if OPEN_DIALOGS.get() > 0 {
                        return;
                    }
                    // A removed or (while saving) disabled opener cannot take focus; the page heading can.
                    let usable = opener.0.filter(|element| element.is_connected() && !element.matches(":disabled").unwrap_or(true));
                    let target = if TO_HEADING.take() { None } else { usable };
                    let target = target.or_else(|| document().query_selector("main h1").ok()?);
                    if let Some(target) = target.and_then(|target| target.dyn_into::<HtmlElement>().ok()) {
                        let _ = target.focus();
                    }
                });
            }
        });
    }
    {
        let content = content.clone();
        use_effect_with((), move |()| {
            let watch = content.cast::<Element>().map(|element| {
                let seen = element.clone();
                let measure = move || {
                    let now = (seen.scroll_height() - seen.client_height() > 5, f64::from(seen.client_height()) - padding(&seen) <= 300.0);
                    if now != (overflows.get(), short.get()) {
                        overflows.quiet(now.0);
                        short.set(now.1);
                    }
                };
                measure();
                // The inner element grows without changing the size of the part that scrolls.
                let inner = element.first_element_child().map(|inner| on_resize(&inner, measure.clone()));
                (on_resize(&element, measure), inner)
            });
            move || drop(watch)
        });
    }

    let scrolls = props.scrolling || overflows.get();
    let heading_id = format!("cds--modal-header__heading--{id}");
    let label_id = format!("cds--modal-header__label--{id}");
    let named = !props.label.is_empty();
    let name = if named { props.label.clone() } else { props.heading.clone() };
    let header = html! {
        <>
            if named { <h2 id={label_id.clone()} class="cds--modal-header__label" dir="auto">{ props.label.clone() }</h2> }
            <h2 id={heading_id.clone()} class="cds--modal-header__heading" dir="auto">{ props.heading.clone() }</h2>
        </>
    };
    let shut = html! {
        <div class="cds--modal-close-button">
            <Tip named=true align="left" label={t("Close")} button="cds--modal-close cds--btn cds--btn--primary cds--btn--icon-only" onclick={props.onclose.reform(|_| ())}>
                { icon(&CLOSE, "20", "cds--modal-close__icon") }
            </Tip>
        </div>
    };

    let onkeydown = {
        let (container, submit, enter) = (container.clone(), props.onsubmit.clone(), props.enter && !props.disabled);
        move |event: KeyboardEvent| {
            let Some(dialog) = container.cast::<Element>() else { return };
            let target = event.target_unchecked_into::<Element>();
            if event.key() == "Enter" && enter && !matches!(target.closest(".cds--modal-close, .cds--modal-footer .cds--btn"), Ok(Some(_))) {
                submit.emit(());
            }
            if event.key() != "Tab" {
                return;
            }
            let stops: Vec<_> = all(&dialog, TABBABLE).into_iter().filter(reachable).collect();
            let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return };
            let at = |stop: &HtmlElement| **stop == target;
            let next = if event.shift_key() && (at(first) || target == dialog) { last } else if !event.shift_key() && at(last) { first } else { return };
            event.prevent_default();
            let _ = next.focus();
        }
    };
    let is_outside = {
        let root = root.clone();
        move |event: &MouseEvent| event.target().and_then(|target| target.dyn_into::<Element>().ok()) == root.cast::<Element>()
    };
    let was_outside = is_outside.clone();
    let (passive, dismiss) = (props.passive, props.onclose.clone());
    let (submit, secondary) = (props.onsubmit.reform(|_| ()), props.onsecondary.clone().unwrap_or_else(|| props.onclose.clone()).reform(|_| ()));
    let footer = html! {
        <div aria-busy="false" class="cds--modal-footer cds--btn-set">
            if !props.secondary.is_empty() { <Button kind="secondary" onclick={secondary}>{ props.secondary.clone() }</Button> }
            <Button kind={if props.danger { "danger" } else { "primary" }} disabled={props.disabled} onclick={submit}>{ props.primary.clone() }</Button>
        </div>
    };
    // Focus that moves below or above what is visible scrolls there. Unlike focus, focusin reaches the parents.
    let onfocusin = {
        let content = content.clone();
        move |event: FocusEvent| {
            let Some(target) = event.target().and_then(|target| target.dyn_into::<Element>().ok()) else { return };
            let Some(content) = content.cast::<Element>().filter(|content| *content != target && content.scroll_height() > content.client_height()) else { return };
            let (seen, at) = (content.get_bounding_client_rect(), target.get_bounding_client_rect());
            if at.top() < seen.top() || at.bottom() > seen.bottom() {
                let options = web_sys::ScrollIntoViewOptions::new();
                options.set_block(web_sys::ScrollLogicalPosition::Center);
                target.scroll_into_view_with_scroll_into_view_options(&options);
            }
        }
    };
    let dialog = create_portal(
        html! {
            <div ref={root} role="presentation" class={classes!("cds--layer-one", "cds--modal", (!passive).then_some("cds--modal-tall"), "is-visible", props.danger.then_some("cds--modal--danger"))}
                onmousedown={move |event: MouseEvent| outside.quiet(was_outside(&event))}
                onclick={move |event: MouseEvent| if passive && outside.get() && is_outside(&event) { dismiss.emit(()) }} {onkeydown}>
                // Carbon would name a dialog after its small label; the heading says what the dialog does, so it is the name
                // and the label describes it.
                <div ref={container} role="dialog" class={classes!("cds--modal-container", some(props.size).map(|size| format!("cds--modal-container--{size}")))} aria-modal="true" tabindex="-1"
                    aria-label={(!named).then(|| name.clone())} aria-labelledby={named.then(|| heading_id.clone())} aria-describedby={named.then(|| label_id.clone())}>
                    <div class="cds--modal-header">
                        if passive { { shut }{ header } } else { { header }{ shut } }
                    </div>
                    <div ref={content} id={format!("cds--modal-body--{id}")} tabindex={scrolls.then_some("0")} role={scrolls.then_some("region")} aria-label={(scrolls && !named).then(|| name.clone())}
                        aria-labelledby={(scrolls && named).then_some(label_id)} {onfocusin}
                        class={classes!("cds--layer-two", "cds--modal-content", scrolls.then_some("cds--modal-scroll-content"), short.get().then_some("cds--modal-scroll-content--no-fade"))}>
                        // A passive dialog would otherwise focus the Close button, whose tooltip swallows the first Escape.
                        if passive { <div class="dialog-body" tabindex="-1" data-modal-primary-focus="true">{ props.children.clone() }</div> } else { { props.children.clone() } }
                    </div>
                    if !passive { { footer } }
                </div>
            </div>
        },
        body(),
    );
    html! { <>{ anchor() }{ dialog }</> }
}

/// What a component shows instead of nothing. Yew 0.23 panics when one render puts something before a component without a
/// node of its own and removes what follows it.
pub fn anchor() -> Html {
    yew::virtual_dom::VText::new("").into()
}

/// Puts focus on an open dialog itself, after the control that had it is gone.
pub fn focus_dialog(node: &NodeRef) {
    let node = node.clone();
    // After the browser has moved focus away from the removed control by itself.
    next_frame(move || focus(&node));
}

/// Where something of this size opens for its anchor: below when it fits or there is no more room above.
fn vertical(anchor: &DomRect, height: f64, above: bool) -> f64 {
    let room = window().inner_height().ok().and_then(|height| height.as_f64()).unwrap_or_default();
    let (up, down) = (anchor.top() - height, anchor.bottom());
    let (over_top, over_bottom) = ((-up).max(0.0), (down + height - room).max(0.0));
    if (above && over_top > 0.0 && over_bottom < over_top) || (!above && !(over_bottom > 0.0 && over_top < over_bottom)) { down } else { up }
}

/// The nearest place on the screen's own pixels, which are finer than the page's on many screens.
fn snap(place: f64) -> f64 {
    let ratio = window().device_pixel_ratio().max(1.0);
    (place * ratio).round() / ratio
}

/// Calls place now, and again whenever the page scrolls or changes its size, until the answer is dropped.
fn keep_placed(place: impl Fn() + Clone + 'static) -> [EventListener; 2] {
    place();
    let capture = EventListenerOptions { phase: EventListenerPhase::Capture, passive: true };
    let (scrolled, resized) = (place.clone(), place);
    [EventListener::new_with_options(&window(), "scroll", capture, move |_| scrolled()), EventListener::new(&window(), "resize", move |_| resized())]
}

#[derive(Clone, PartialEq)]
pub enum Entry {
    Item { label: AttrValue, disabled: bool, danger: bool, onclick: Callback<()> },
    /// One of the menu's choices, of which one is chosen.
    Choice { label: AttrValue, chosen: bool, onclick: Callback<()> },
    Divider,
}

pub fn item(label: impl Into<AttrValue>, onclick: impl Fn() + 'static) -> Entry {
    Entry::Item { label: label.into(), disabled: false, danger: false, onclick: Callback::from(move |()| onclick()) }
}

impl Entry {
    pub fn off(mut self, off: bool) -> Self {
        if let Entry::Item { disabled, .. } = &mut self {
            *disabled = off;
        }
        self
    }
    pub fn danger(mut self) -> Self {
        if let Entry::Item { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
}

/// The items of a menu that can be chosen.
const ITEMS: &str = "[role^=menuitem]:not([aria-disabled=true])";

#[derive(Properties, PartialEq)]
pub struct MenuButtonProps {
    pub label: AttrValue,
    #[prop_or("ghost")]
    pub kind: &'static str,
    #[prop_or("sm")]
    pub size: &'static str,
    #[prop_or("bottom-end")]
    pub align: &'static str,
    #[prop_or_default]
    pub disabled: bool,
    /// The container, so that a page can give it focus.
    #[prop_or_default]
    pub node: NodeRef,
    /// The id of what the menu is about.
    #[prop_or_default]
    pub about: AttrValue,
    pub items: Vec<Entry>,
}

#[component]
pub fn MenuButton(props: &MenuButtonProps) -> Html {
    let id = use_id("MenuButton");
    let open = use_d::<bool>();
    let trigger = use_node_ref();
    let menu = use_node_ref();
    // Enter and Space press an item only when they went down on it: the key that opened the menu is still down.
    let armed = use_d::<bool>();
    let shut = {
        let trigger = trigger.clone();
        move || {
            if open.get() {
                open.set(false);
                focus(&trigger);
            }
        }
    };
    {
        let (trigger, menu, align) = (trigger.clone(), menu.clone(), props.align);
        use_effect_with(open.get(), move |open| {
            let placed = open.then(|| {
                let shown = menu.clone();
                let placed = keep_placed(move || {
                    let (Some(menu), Some(anchor)) = (shown.cast::<HtmlElement>(), trigger.cast::<Element>()) else { return };
                    let (anchor, size) = (anchor.get_bounding_client_rect(), menu.get_bounding_client_rect());
                    let left = if align.ends_with("end") { anchor.right() - size.width() } else { anchor.left() };
                    let _ = menu.style().set_property("left", &format!("{left}px"));
                    // A long menu in a low window covers its button instead of leaving the screen.
                    let room = window().inner_height().ok().and_then(|height| height.as_f64()).unwrap_or_default();
                    let top = vertical(&anchor, size.height(), align.starts_with("top")).min(room - size.height()).max(0.0);
                    let _ = menu.style().set_property("top", &format!("{top}px"));
                });
                focus(&menu); // when every item is disabled
                if let Some(first) = menu.cast::<Element>().and_then(|menu| all(&menu, ITEMS).into_iter().next()) {
                    let _ = first.focus();
                }
                placed
            });
            move || drop(placed)
        });
    }
    let toggle = {
        let shut = shut.clone();
        move |_: MouseEvent| if open.get() { shut() } else { open.set(true) }
    };
    let onkeydown = {
        let (menu, shut) = (menu.clone(), shut.clone());
        move |event: KeyboardEvent| {
            event.stop_propagation();
            let key = event.key();
            if key == "Escape" || key == "Tab" {
                event.prevent_default();
                return shut();
            }
            armed.quiet(key == "Enter" || key == " ");
            if armed.get() {
                event.prevent_default();
            }
            if key != "ArrowDown" && key != "ArrowUp" {
                return;
            }
            event.prevent_default();
            let Some(menu) = menu.cast::<Element>() else { return };
            let items = all(&menu, ITEMS);
            let at = active().and_then(|active| items.iter().position(|item| *item == active));
            let next = match at {
                None => 0,
                Some(at) if key == "ArrowDown" => (at + 1) % items.len(),
                Some(at) => (at + items.len() - 1) % items.len(),
            };
            if let Some(item) = items.get(next) {
                let _ = item.focus();
            }
        }
    };
    let onfocusout = {
        let (menu, shut) = (menu.clone(), shut.clone());
        move |event: FocusEvent| {
            let next = event.related_target().and_then(|target| target.dyn_into::<Node>().ok());
            if menu.cast::<Node>().is_some_and(|menu| !menu.contains(next.as_ref())) {
                shut();
            }
        }
    };
    let entry = |role: &'static str, label: &AttrValue, chosen: Option<bool>, disabled: bool, danger: bool, onclick: &Callback<()>| {
        let press = {
            let (shut, onclick) = (shut.clone(), onclick.clone());
            move || {
                if !disabled {
                    shut();
                    onclick.emit(());
                }
            }
        };
        let click = press.clone();
        html! {
            <li {role} class={classes!("cds--menu-item", disabled.then_some("cds--menu-item--disabled"), danger.then_some("cds--menu-item--danger"))} tabindex={if disabled { "-1" } else { "0" }}
                aria-checked={chosen.map(|chosen| chosen.to_string())} aria-disabled={disabled.then_some("true")} aria-haspopup="false" title={label.clone()} onclick={move |_| click()}
                onkeyup={move |event: KeyboardEvent| if armed.get() && (event.key() == "Enter" || event.key() == " ") { armed.quiet(false); press(); }}>
                <div class="cds--menu-item__selection-icon">if chosen == Some(true) { { icon(&CHECKMARK, "16", "") } }</div>
                <div class="cds--menu-item__icon"></div>
                <div class="cds--menu-item__label" dir="auto">{ label.clone() }</div>
            </li>
        }
    };
    let choices = props.items.iter().any(|item| matches!(item, Entry::Choice { .. }));
    let items: Html = props.items.iter().map(|item| match item {
        Entry::Item { label, disabled, danger, onclick } => entry("menuitem", label, None, *disabled, *danger, onclick),
        Entry::Choice { label, chosen, onclick } => entry("menuitemradio", label, Some(*chosen), false, false, onclick),
        Entry::Divider => html! { <li class="cds--menu-item-divider" role="separator"></li> },
    }).collect();
    html! {
        <div class="cds--menu-button__container" ref={props.node.clone()} aria-owns={open.get().then(|| (*id).clone())}>
            <button ref={trigger} type="button" tabindex="0" aria-describedby={some(props.about.clone())} aria-haspopup="true" aria-expanded={open.get().to_string()} aria-controls={open.get().then(|| (*id).clone())} disabled={props.disabled}
                class={classes!("cds--menu-button__trigger", open.get().then_some("cds--menu-button__trigger--open"), "cds--btn", format!("cds--btn--{0} cds--layout--size-{0}", props.size),
                    format!("cds--btn--{}", props.kind), props.disabled.then_some("cds--btn--disabled"))}
                onmousedown={|event: MouseEvent| event.prevent_default()} onclick={toggle}>
                { props.label.clone() }
                { icon(&CHEVRON_DOWN, "16", "cds--btn__icon") }
            </button>
            if open.get() {
                { create_portal(html! {
                    <ul ref={menu} id={(*id).clone()} role="menu" aria-label={props.label.clone()} tabindex="-1" style="position: fixed;" {onkeydown} {onfocusout}
                        class={classes!(format!("cds--menu-button__{}", props.align), "cds--menu", format!("cds--menu--{}", props.size), props.align.starts_with("top").then_some("cds--menu--box-shadow-top"),
                            "cds--menu--open", "cds--menu--shown", choices.then_some("cds--menu--with-selectable-items"), "cds--autoalign")}>
                        if choices { <li class="cds--menu-item-radio-group" role="none"><ul role="group" aria-label={props.label.clone()}>{ items }</ul></li> } else { { items } }
                    </ul>
                }, body()) }
            }
        </div>
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resource {
    pub name: String,
    pub private: Option<bool>,
}

#[derive(Properties, PartialEq)]
pub struct ResourcePickerProps {
    pub id: AttrValue,
    pub label: AttrValue,
    /// repositories or organizations.
    pub kind: AttrValue,
    pub resources: Vec<Resource>,
    pub loading: bool,
    pub value: AttrValue,
    pub onchange: Callback<String>,
}

const SHOWN: usize = 100;

pub fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn option(resource: &Resource) -> Html {
    let (owner, name) = resource.name.split_at(resource.name.rfind('/').map_or(0, |slash| slash + 1));
    html! {
        <span class="resource-option">
            <span class="resource-option__name">
                if !owner.is_empty() { <span class="resource-option__owner">{ owner.to_owned() }</span> }
                { name.to_owned() }
            </span>
            { resource.private.map(|private| tag(if private { "gray" } else { "cool-gray" }, if private { t("Private") } else { t("Public") })).unwrap_or_default() }
        </span>
    }
}

/// Searchable picker for repositories and organizations. Matching ignores case over the full owner/name, and only the
/// first matches are rendered so large inventories stay fast.
#[component]
pub fn ResourcePicker(props: &ResourcePickerProps) -> Html {
    let id = use_id("downshift");
    let query = use_d::<String>();
    let open = use_d::<bool>();
    let lit = use_d::<Option<usize>>();
    let focused = use_d::<bool>();
    let field = use_node_ref();
    let input = use_node_ref();
    let menu = use_node_ref();

    let selected = props.resources.iter().find(|resource| props.value == resource.name).map(|resource| resource.name.clone());
    // The text follows a choice made elsewhere, such as by typing another target below.
    let shown_for = use_d::<Option<String>>();
    if shown_for.get() != selected {
        shown_for.quiet(selected.clone());
        query.quiet(selected.clone().unwrap_or_default());
    }
    let text = query.get();
    let needle = if selected.as_ref() == Some(&text) { String::new() } else { text.trim().to_lowercase() };
    let matches: Vec<&Resource> = props.resources.iter().filter(|resource| needle.is_empty() || resource.name.to_lowercase().contains(&needle)).collect();
    let kind = &props.kind;
    let help = if props.loading {
        tr!("Loading {0}…", kind)
    } else if let Some(name) = &selected {
        tr!("Selected {0}", name)
    } else if props.resources.is_empty() {
        tr!("No {0} found for this account. Enter a target manually instead.", kind)
    } else if matches.len() > SHOWN {
        tr!("Showing {0} of {1} matches. Type to narrow the list.", SHOWN, thousands(matches.len()))
    } else {
        tr!("{0} of {1} {2}", thousands(matches.len()), thousands(props.resources.len()), kind)
    };
    let items: Vec<Resource> = matches.into_iter().take(SHOWN).cloned().collect();
    let names: Vec<String> = items.iter().map(|item| item.name.clone()).collect();
    let chosen = selected.as_ref().and_then(|selected| names.iter().position(|name| name == selected));

    {
        let (field, menu) = (field.clone(), menu.clone());
        use_effect_with((open.get(), items.len()), move |(open, _)| {
            let placed = open.then(|| {
                keep_placed(move || {
                    let (Some(menu), Some(frame)) = (menu.cast::<HtmlElement>(), field.cast::<Element>().and_then(|field| field.parent_element())) else { return };
                    let anchor = frame.get_bounding_client_rect();
                    let style = menu.style();
                    let _ = style.set_property("width", &format!("{}px", frame.client_width()));
                    // From the corner it has without a shift: a parent that is transformed moves that corner.
                    let _ = style.set_property("transform", "none");
                    let size = menu.get_bounding_client_rect();
                    let top = vertical(&anchor, size.height(), false);
                    let _ = style.set_property("transform", &format!("translate({}px, {}px)", snap(anchor.left() + (anchor.width() - size.width()) / 2.0 - size.left()), snap(top - size.top())));
                })
            });
            move || drop(placed)
        });
    }
    {
        let menu = menu.clone();
        use_effect_with(lit.get(), move |lit| {
            let item = lit.and_then(|lit| menu.cast::<Element>()?.children().item(lit as u32));
            if let Some(item) = item {
                let options = web_sys::ScrollIntoViewOptions::new();
                options.set_block(web_sys::ScrollLogicalPosition::Nearest);
                item.scroll_into_view_with_scroll_into_view_options(&options);
            }
        });
    }

    let show = move || {
        lit.quiet(chosen);
        open.set(true);
    };
    let hide = move || {
        lit.quiet(None);
        open.set(false);
    };
    let pick = {
        let (onchange, selected) = (props.onchange.clone(), selected.clone());
        move |name: String| {
            query.quiet(name.clone());
            hide();
            if selected.as_ref() != Some(&name) {
                onchange.emit(name);
            }
        }
    };
    let restore = {
        let selected = selected.clone();
        move || query.quiet(selected.clone().unwrap_or_default())
    };
    let oninput = {
        let (onchange, had) = (props.onchange.clone(), selected.is_some());
        move |event: InputEvent| {
            let text = input_value(&event);
            let empty = text.is_empty();
            // The first shown name that holds the text; the new list starts with it.
            lit.quiet((!empty).then_some(0));
            query.quiet(text);
            open.set(true);
            if empty && had {
                onchange.emit(String::new()); // else the old choice comes back on leaving the field
            }
        }
    };
    let onkeydown = {
        let (pick, names, onchange, selected, text) = (pick.clone(), names.clone(), props.onchange.clone(), selected.clone(), text.clone());
        move |event: KeyboardEvent| {
            let count = names.len();
            match event.key().as_str() {
                key @ ("ArrowDown" | "ArrowUp") => {
                    event.prevent_default();
                    if !open.get() {
                        lit.quiet(chosen.or((count > 0).then_some(0)));
                        open.set(true);
                    } else if count > 0 {
                        lit.set(Some(match lit.get() {
                            None => 0,
                            Some(at) if key == "ArrowDown" => (at + 1) % count,
                            Some(at) => (at + count - 1) % count,
                        }));
                    }
                }
                "Enter" if open.get() => {
                    event.prevent_default();
                    event.stop_propagation();
                    if let Some(name) = lit.get().and_then(|at| names.get(at)) {
                        pick(name.clone());
                    }
                }
                "Escape" if open.get() => {
                    event.stop_propagation();
                    hide();
                }
                "Escape" if !text.is_empty() => {
                    query.set(String::new());
                    if selected.is_some() {
                        onchange.emit(String::new());
                    }
                }
                _ => {}
            }
        }
    };
    let onblur = {
        let (pick, names, restore) = (pick.clone(), names.clone(), restore.clone());
        move |_: FocusEvent| {
            focused.quiet(false);
            // Leaving with Tab takes the highlighted entry; a click elsewhere doesn't.
            match lit.get().and_then(|at| names.get(at)).filter(|_| open.get() && !MOUSE_DOWN.get()) {
                Some(name) => pick(name.clone()),
                None => {
                    restore();
                    hide();
                }
            }
        }
    };
    let clear = {
        let (onchange, input) = (props.onchange.clone(), input.clone());
        move |_: MouseEvent| {
            query.set(String::new());
            onchange.emit(String::new());
            focus(&input);
        }
    };
    let toggle = {
        let input = input.clone();
        move |_: MouseEvent| {
            if open.get() {
                restore();
                hide();
            } else {
                show();
            }
            focus(&input);
        }
    };
    let keep = |event: MouseEvent| event.prevent_default();
    let is_open = open.get();
    let word = if is_open { t("Close") } else { t("Open") };
    html! {
        <div class="cds--list-box__wrapper resource-picker">
            <label class="cds--label" id={format!("{id}-label")} for={props.id.clone()} dir="auto">{ props.label.clone() }</label>
            <div class={classes!("cds--combo-box", "cds--autoalign", "cds--list-box", is_open.then_some("cds--list-box--expanded"))}>
                <div class="cds--list-box__field" ref={field}>
                    <input ref={input} class={classes!("cds--text-input", text.is_empty().then_some("cds--text-input--empty"), focused.get().then_some("cds--combo-box--input--focus"))} tabindex="0" type="text"
                        aria-haspopup="listbox" aria-activedescendant={lit.get().filter(|_| is_open).map_or_else(String::new, |at| format!("{id}-item-{at}"))} aria-autocomplete="list"
                        aria-controls={format!("{id}-menu")} aria-expanded={is_open.to_string()} aria-labelledby={format!("{id}-label")} autocomplete="off" spellcheck="false" autocapitalize="none"
                        id={props.id.clone()} role="combobox" placeholder={if props.loading { t("Loading…") } else { t("Search by owner or name") }} aria-describedby={format!("{id}-helper")} value={text.clone()}
                        {oninput} {onkeydown} {onblur} onfocus={move |_| focused.set(true)} onclick={move |_| if !open.get() { show() }} />
                    if !text.is_empty() {
                        <button aria-label={t("Clear selected item")} class="cds--list-box__selection" tabindex="-1" title={t("Clear selected item")} type="button" onmousedown={keep} onclick={clear}>{ icon(&CLOSE, "16", "") }</button>
                    }
                    <button aria-controls={format!("{id}-menu")} aria-expanded={is_open.to_string()} id={format!("{id}-toggle-button")} tabindex="-1" aria-label={word} title={word} type="button"
                        class={classes!("cds--list-box__menu-icon", is_open.then_some("cds--list-box__menu-icon--open"))} onmousedown={keep} onclick={toggle}>{ icon(&CHEVRON_DOWN, "16", "") }</button>
                </div>
                <ul ref={menu} id={format!("{id}-menu")} class="cds--list-box__menu" role="listbox" aria-labelledby={format!("{id}-label")} style="position: fixed; left: 0px; top: 0px;" onmousedown={keep}>
                    if is_open {
                        { for items.iter().enumerate().map(|(at, item)| {
                            let (is_chosen, pick, name) = (chosen == Some(at), pick.clone(), item.name.clone());
                            html! {
                                <li key={item.name.clone()} id={format!("{id}-item-{at}")} role="option" aria-selected={is_chosen.to_string()} onclick={move |_| pick(name.clone())}
                                    class={classes!("cds--list-box__menu-item", is_chosen.then_some("cds--list-box__menu-item--active"), (lit.get() == Some(at)).then_some("cds--list-box__menu-item--highlighted"))}>
                                    <div class="cds--list-box__menu-item__option">
                                        { option(item) }
                                        if is_chosen { { icon(&CHECKMARK, "16", "cds--list-box__menu-item__selected-icon") } }
                                    </div>
                                </li>
                            }
                        }) }
                    }
                </ul>
            </div>
            <div id={format!("{id}-helper")} class="cds--form__helper-text" dir="auto">{ help }</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_numbers_are_grouped() {
        assert_eq!([0, 999, 1000, 1234567].map(thousands), ["0", "999", "1,000", "1,234,567"]);
    }
}
