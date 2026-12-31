//! Carbon's controls with the markup its stylesheet and assistive technology expect. The styles are Carbon's own; only
//! what this app uses is here.

use crate::dialogs::count_of;
use crate::i18n::{t, tr};
use gloo::events::EventListener;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, HtmlInputElement, HtmlSelectElement};
use yew::prelude::*;

use crate::overlay::document;
use crate::state::*;

pub struct Icon(&'static str, &'static [&'static str]);

macro_rules! icons {
    ($($name:ident = $view:literal $($path:literal)+;)*) => { $(pub const $name: Icon = Icon($view, &[$($path),+]);)* };
}

icons! {
    CHEVRON_DOWN = "0 0 16 16" "M8 11 3 6 3.7 5.3 8 9.6 12.3 5.3 13 6z";
    CHEVRON_RIGHT = "0 0 16 16" "M11 8 6 13 5.3 12.3 9.6 8 5.3 3.7 6 3z";
    CHEVRON_LEFT = "0 0 16 16" "M5 8 10 3 10.7 3.7 6.4 8 10.7 12.3 10 13z";
    CARET_LEFT = "0 0 32 32" "M20 24 10 16 20 8z";
    CARET_RIGHT = "0 0 32 32" "M12 8 22 16 12 24z";
    LIST_BOXES = "0 0 32 32" "M16 8H30V10H16z" "M16 22H30V24H16z" "M10,14H4a2.0023,2.0023,0,0,1-2-2V6A2.0023,2.0023,0,0,1,4,4h6a2.0023,2.0023,0,0,1,2,2v6A2.0023,2.0023,0,0,1,10,14ZM4,6v6h6.0012L10,6Z"
        "M10,28H4a2.0023,2.0023,0,0,1-2-2V20a2.0023,2.0023,0,0,1,2-2h6a2.0023,2.0023,0,0,1,2,2v6A2.0023,2.0023,0,0,1,10,28ZM4,20v6h6.0012L10,20Z";
    SERVER_PROXY = "0 0 32 32" "M6,30H26a2,2,0,0,0,2-2V22a2,2,0,0,0-2-2H6a2,2,0,0,0-2,2v6A2,2,0,0,0,6,30Zm0-8H26v6H6Z" "M8 25a1 1 0 1 0 2 0a1 1 0 1 0-2 0z"
        "M26,2,24.59,3.41,27.17,6H22.315A6.9835,6.9835,0,0,0,9.08,10H4.83L7.41,7.41,6,6,1,11l5,5,1.41-1.41L4.83,12H9.685A6.9835,6.9835,0,0,0,22.92,8h4.25l-2.58,2.59L26,12l5-5ZM21,9a4.983,4.983,0,0,1-8.9745,3H16V10H11.1011a4.9852,4.9852,0,0,1,8.8734-4H16V8h4.8989A5.0019,5.0019,0,0,1,21,9Z";
    CLOUD = "0 0 32 32" "M16,7h0a7.66,7.66,0,0,1,1.51.15,8,8,0,0,1,6.35,6.34l.26,1.35,1.35.24a5.5,5.5,0,0,1-1,10.92H7.5a5.5,5.5,0,0,1-1-10.92l1.34-.24.26-1.35A8,8,0,0,1,16,7m0-2a10,10,0,0,0-9.83,8.12A7.5,7.5,0,0,0,7.49,28h17a7.5,7.5,0,0,0,1.32-14.88,10,10,0,0,0-7.94-7.94A10.27,10.27,0,0,0,16,5Z";
    USER_MULTIPLE = "0 0 32 32" "M30,30H28V25a5.0057,5.0057,0,0,0-5-5V18a7.0078,7.0078,0,0,1,7,7Z" "M22,30H20V25a5.0059,5.0059,0,0,0-5-5H9a5.0059,5.0059,0,0,0-5,5v5H2V25a7.0082,7.0082,0,0,1,7-7h6a7.0082,7.0082,0,0,1,7,7Z"
        "M20,2V4a5,5,0,0,1,0,10v2A7,7,0,0,0,20,2Z" "M12,4A5,5,0,1,1,7,9a5,5,0,0,1,5-5m0-2a7,7,0,1,0,7,7A7,7,0,0,0,12,2Z";
    DASHBOARD = "0 0 32 32" "M24 21H26V26H24z" "M20 16H22V26H20z" "M11,26a5.0059,5.0059,0,0,1-5-5H8a3,3,0,1,0,3-3V16a5,5,0,0,1,0,10Z"
        "M28,2H4A2.002,2.002,0,0,0,2,4V28a2.0023,2.0023,0,0,0,2,2H28a2.0027,2.0027,0,0,0,2-2V4A2.0023,2.0023,0,0,0,28,2Zm0,9H14V4H28ZM12,4v7H4V4ZM4,28V13H28.0007l.0013,15Z";
    PLAY = "0 0 32 32" "M7,28a1,1,0,0,1-1-1V5a1,1,0,0,1,1.4819-.8763l20,11a1,1,0,0,1,0,1.7525l-20,11A1.0005,1.0005,0,0,1,7,28ZM8,6.6909V25.3088L24.9248,16Z";
    ADJUST = "0 0 32 32" "M30,8h-4.1c-0.5-2.3-2.5-4-4.9-4s-4.4,1.7-4.9,4H2v2h14.1c0.5,2.3,2.5,4,4.9,4s4.4-1.7,4.9-4H30V8z M21,12c-1.7,0-3-1.3-3-3s1.3-3,3-3s3,1.3,3,3S22.7,12,21,12z"
        "M2,24h4.1c0.5,2.3,2.5,4,4.9,4s4.4-1.7,4.9-4H30v-2H15.9c-0.5-2.3-2.5-4-4.9-4s-4.4,1.7-4.9,4H2V24z M11,20c1.7,0,3,1.3,3,3s-1.3,3-3,3s-3-1.3-3-3S9.3,20,11,20z";
    RENEW = "0 0 32 32" "M12,10H6.78A11,11,0,0,1,27,16h2A13,13,0,0,0,6,7.68V4H4v8h8Z" "M20,22h5.22A11,11,0,0,1,5,16H3a13,13,0,0,0,23,8.32V28h2V20H20Z";
    ADD = "0 0 32 32" "M17 15 17 8 15 8 15 15 8 15 8 17 15 17 15 24 17 24 17 17 24 17 24 15z";
    CLOSE = "0 0 32 32" "M17.4141 16 24 9.4141 22.5859 8 16 14.5859 9.4143 8 8 9.4141 14.5859 16 8 22.5859 9.4143 24 16 17.4141 22.5859 24 24 22.5859 17.4141 16z";
    SEARCH = "0 0 16 16" "M15,14.3L10.7,10c1.9-2.3,1.6-5.8-0.7-7.7S4.2,0.7,2.3,3S0.7,8.8,3,10.7c2,1.7,5,1.7,7,0l4.3,4.3L15,14.3z M2,6.5 C2,4,4,2,6.5,2S11,4,11,6.5S9,11,6.5,11S2,9,2,6.5z";
    ARROW_UP = "0 0 32 32" "M16 4 6 14 7.41 15.41 15 7.83 15 28 17 28 17 7.83 24.59 15.41 26 14 16 4z";
    ARROWS = "0 0 32 32" "M27.6 20.6 24 24.2 24 4 22 4 22 24.2 18.4 20.6 17 22 23 28 29 22z" "M9 4 3 10 4.4 11.4 8 7.8 8 28 10 28 10 7.8 13.6 11.4 15 10z";
    SUBTRACT = "0 0 32 32" "M8 15H24V17H8z";
    LAUNCH = "0 0 16 16" "M13,14H3c-0.6,0-1-0.4-1-1V3c0-0.6,0.4-1,1-1h5v1H3v10h10V8h1v5C14,13.6,13.6,14,13,14z" "M10 1 10 2 13.3 2 9 6.3 9.7 7 14 2.7 14 6 15 6 15 1z";
    VIEW = "0 0 16 16" "M15.5,7.8C14.3,4.7,11.3,2.6,8,2.5C4.7,2.6,1.7,4.7,0.5,7.8c0,0.1,0,0.2,0,0.3c1.2,3.1,4.1,5.2,7.5,5.3 c3.3-0.1,6.3-2.2,7.5-5.3C15.5,8.1,15.5,7.9,15.5,7.8z M8,12.5c-2.7,0-5.4-2-6.5-4.5c1-2.5,3.8-4.5,6.5-4.5s5.4,2,6.5,4.5 C13.4,10.5,10.6,12.5,8,12.5z"
        "M8,5C6.3,5,5,6.3,5,8s1.3,3,3,3s3-1.3,3-3S9.7,5,8,5z M8,10c-1.1,0-2-0.9-2-2s0.9-2,2-2s2,0.9,2,2S9.1,10,8,10z";
    VIEW_OFF = "0 0 16 16" "M2.6,11.3l0.7-0.7C2.6,9.8,1.9,9,1.5,8c1-2.5,3.8-4.5,6.5-4.5c0.7,0,1.4,0.1,2,0.4l0.8-0.8C9.9,2.7,9,2.5,8,2.5 C4.7,2.6,1.7,4.7,0.5,7.8c0,0.1,0,0.2,0,0.3C1,9.3,1.7,10.4,2.6,11.3z" "M6,7.9c0.1-1,0.9-1.8,1.8-1.8l0.9-0.9C7.2,4.7,5.5,5.6,5.1,7.2C5,7.7,5,8.3,5.1,8.8L6,7.9z"
        "M15.5,7.8c-0.6-1.5-1.6-2.8-2.9-3.7L15,1.7L14.3,1L1,14.3L1.7,15l2.6-2.6c1.1,0.7,2.4,1,3.7,1.1c3.3-0.1,6.3-2.2,7.5-5.3 C15.5,8.1,15.5,7.9,15.5,7.8z M10,8c0,1.1-0.9,2-2,2c-0.3,0-0.7-0.1-1-0.3L9.7,7C9.9,7.3,10,7.6,10,8z M8,12.5c-1,0-2.1-0.3-3-0.8 l1.3-1.3c1.4,0.9,3.2,0.6,4.2-0.8c0.7-1,0.7-2.4,0-3.4l1.4-1.4c1.1,0.8,2,1.9,2.6,3.2C13.4,10.5,10.6,12.5,8,12.5z";
    ERROR_FILLED = "0 0 20 20" "M10,1c-5,0-9,4-9,9s4,9,9,9s9-4,9-9S15,1,10,1z M13.5,14.5l-8-8l1-1l8,8L13.5,14.5z";
    WARNING_FILLED = "0 0 20 20" "M10,1c-5,0-9,4-9,9s4,9,9,9s9-4,9-9S15,1,10,1z M9.2,5h1.5v7H9.2V5z M10,16c-0.6,0-1-0.4-1-1s0.4-1,1-1 s1,0.4,1,1S10.6,16,10,16z";
    CHECKMARK_FILLED = "0 0 20 20" "M10,1c-4.9,0-9,4.1-9,9s4.1,9,9,9s9-4,9-9S15,1,10,1z M8.7,13.5l-3.2-3.2l1-1l2.2,2.2l4.8-4.8l1,1L8.7,13.5z";
    INFORMATION_FILLED = "0 0 32 32" "M16,2A14,14,0,1,0,30,16,14,14,0,0,0,16,2Zm0,6a1.5,1.5,0,1,1-1.5,1.5A1.5,1.5,0,0,1,16,8Zm4,16.125H12v-2.25h2.875v-5.75H13v-2.25h4.125v8H20Z";
    WARNING_FIELD = "0 0 16 16" "M8,1C4.2,1,1,4.2,1,8s3.2,7,7,7s7-3.1,7-7S11.9,1,8,1z M7.5,4h1v5h-1C7.5,9,7.5,4,7.5,4z M8,12.2 c-0.4,0-0.8-0.4-0.8-0.8s0.3-0.8,0.8-0.8c0.4,0,0.8,0.4,0.8,0.8S8.4,12.2,8,12.2z";
    CHECKMARK = "0 0 32 32" "M13 24 4 15 5.414 13.586 13 21.171 26.586 7.586 28 9 13 24z";
}

/// A hidden picture; what it stands for is said in text next to it.
pub fn icon(icon: &Icon, size: &'static str, class: &'static str) -> Html {
    html! {
        <svg focusable="false" preserveAspectRatio="xMidYMid meet" fill="currentColor" width={size} height={size} viewBox={icon.0} aria-hidden="true" class={some(class)}>
            { for icon.1.iter().map(|path| html! { <path d={*path} /> }) }
        </svg>
    }
}

/// An attribute that stays away when there is nothing to say.
pub fn some(text: impl Into<AttrValue>) -> Option<AttrValue> {
    let text = text.into();
    (!text.is_empty()).then_some(text)
}

pub fn input_value(event: &impl AsRef<Event>) -> String {
    event.as_ref().target_unchecked_into::<HtmlInputElement>().value()
}

#[derive(Properties, PartialEq)]
pub struct ButtonProps {
    /// primary, secondary, tertiary, ghost, danger, danger--ghost or danger--tertiary.
    #[prop_or("primary")]
    pub kind: &'static str,
    /// sm or md; Carbon's own size without one.
    #[prop_or_default]
    pub size: &'static str,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub icon: Option<&'static Icon>,
    #[prop_or_default]
    pub onclick: Callback<MouseEvent>,
    #[prop_or_default]
    pub label: AttrValue,
    #[prop_or_default]
    pub node: NodeRef,
    #[prop_or("button")]
    pub r#type: &'static str,
    /// What an open dialog focuses first.
    #[prop_or_default]
    pub first: bool,
    #[prop_or_default]
    pub children: Html,
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        self.1 == other.1
    }
}

#[component]
pub fn Button(props: &ButtonProps) -> Html {
    let sized = (!props.size.is_empty()).then(|| format!("cds--btn--{0} cds--layout--size-{0}", props.size));
    html! {
        <button ref={props.node.clone()} type={props.r#type} disabled={props.disabled} aria-label={some(props.label.clone())} onclick={props.onclick.clone()}
            data-modal-primary-focus={props.first.then_some("true")}
            class={classes!("cds--btn", sized, format!("cds--btn--{}", props.kind), props.disabled.then_some("cds--btn--disabled"))}>
            { props.children.clone() }
            { props.icon.map(|picture| icon(picture, "16", "cds--btn__icon")).unwrap_or_default() }
        </button>
    }
}

pub fn tag(color: &'static str, text: impl Into<AttrValue>) -> Html {
    sized_tag(color, text, "cds--tag--sm cds--layout--size-sm")
}

pub fn tag_md(color: &'static str, text: impl Into<AttrValue>) -> Html {
    sized_tag(color, text, "")
}

fn sized_tag(color: &'static str, text: impl Into<AttrValue>, size: &'static str) -> Html {
    let text = text.into();
    html! {
        <div class={classes!("cds--tag", size, format!("cds--tag--{color}"))}>
            <span title={text.clone()} class="cds--tag__label" dir="auto">{ text }</span>
        </div>
    }
}

/// The kind is error, warning, info or success; an empty subtitle is left out.
pub fn notice(kind: &'static str, title: impl Into<AttrValue>, subtitle: impl Into<AttrValue>) -> Html {
    notice_html(kind, title, some(subtitle).map(|text| html! { text }))
}

pub fn notice_html(kind: &'static str, title: impl Into<AttrValue>, subtitle: Option<Html>) -> Html {
    let picture = match kind {
        "error" => &ERROR_FILLED,
        "success" => &CHECKMARK_FILLED,
        "info" => &INFORMATION_FILLED,
        _ => &WARNING_FILLED,
    };
    html! {
        <div role="status" class={classes!("cds--inline-notification", "cds--inline-notification--low-contrast", format!("cds--inline-notification--{kind}"), "cds--inline-notification--hide-close-button")}>
            <div class="cds--inline-notification__details">
                <svg focusable="false" preserveAspectRatio="xMidYMid meet" fill="currentColor" aria-label={format!("{kind} icon")} width="20" height="20" viewBox={picture.0} role="img" class="cds--inline-notification__icon">
                    { for picture.1.iter().map(|path| html! { <path d={*path} /> }) }
                    <title>{ format!("{kind} icon") }</title>
                </svg>
                <div class="cds--inline-notification__text-wrapper">
                    <div class="cds--inline-notification__title" dir="auto">{ title.into() }</div>
                    { subtitle.map(|subtitle| html! { <div class="cds--inline-notification__subtitle" dir="auto">{ subtitle }</div> }).unwrap_or_default() }
                </div>
            </div>
        </div>
    }
}

pub fn loading(text: impl Into<AttrValue>) -> Html {
    html! {
        <div class="cds--inline-loading" aria-live="assertive">
            <div class="cds--inline-loading__animation">
                <div aria-atomic="true" aria-live="assertive" class="cds--loading cds--loading--small">
                    <svg class="cds--loading__svg" viewBox="0 0 100 100" role="img" aria-label="loading">
                        <title>{ "loading" }</title>
                        <circle class="cds--loading__background" cx="50%" cy="50%" r="42" />
                        <circle class="cds--loading__stroke" cx="50%" cy="50%" r="42" />
                    </svg>
                </div>
            </div>
            <div class="cds--inline-loading__text">{ text.into() }</div>
        </div>
    }
}

fn helper(id: &str, text: &AttrValue, invalid: &AttrValue, disabled: bool) -> Html {
    if !invalid.is_empty() {
        html! { <div class="cds--form-requirement" id={format!("{id}-error-msg")} dir="auto">{ invalid.clone() }</div> }
    } else if !text.is_empty() {
        html! { <div id={format!("{id}-helper-text")} class={classes!("cds--form__helper-text", disabled.then_some("cds--form__helper-text--disabled"))} dir="auto">{ text.clone() }</div> }
    } else {
        Html::default()
    }
}

fn label_class(disabled: bool) -> Classes {
    classes!("cds--label", disabled.then_some("cds--label--disabled"))
}

#[derive(Properties, PartialEq)]
pub struct TextInputProps {
    pub id: AttrValue,
    pub label: AttrValue,
    pub value: AttrValue,
    pub onchange: Callback<String>,
    #[prop_or_default]
    pub placeholder: AttrValue,
    #[prop_or_default]
    pub helper: AttrValue,
    /// Why the value can't be used; empty while it can.
    #[prop_or_default]
    pub invalid: AttrValue,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub max: Option<usize>,
    #[prop_or_default]
    pub mode: &'static str,
    #[prop_or_default]
    pub first: bool,
    #[prop_or("off")]
    pub autocomplete: &'static str,
    #[prop_or_default]
    pub hide_label: bool,
    #[prop_or_default]
    pub required: bool,
}

/// Names, addresses and paths: the web view must not suggest earlier entries or correct them.
#[component]
pub fn TextInput(props: &TextInputProps) -> Html {
    let bad = !props.invalid.is_empty();
    let onchange = props.onchange.clone();
    html! {
        <div class="cds--form-item cds--text-input-wrapper">
            <div class="cds--text-input__label-wrapper">
                <label for={props.id.clone()} class={classes!(label_class(props.disabled), props.hide_label.then_some("cds--visually-hidden"))} dir="auto">{ props.label.clone() }</label>
            </div>
            <div class="cds--text-input__field-outer-wrapper">
                <div class="cds--text-input__field-wrapper" data-invalid={bad.then_some("true")}>
                    <input id={props.id.clone()} type="text" placeholder={some(props.placeholder.clone())} title={some(props.placeholder.clone())} disabled={props.disabled} required={props.required}
                        class={classes!("cds--text-input", bad.then_some("cds--text-input--invalid"))} value={props.value.clone()} maxlength={props.max.map(|max| max.to_string())}
                        autocomplete={props.autocomplete} autocorrect="off" autocapitalize="none" spellcheck="false" inputmode={some(props.mode)}
                        data-modal-primary-focus={props.first.then_some("true")} data-invalid={bad.then_some("true")} aria-invalid={bad.then_some("true")}
                        aria-errormessage={bad.then(|| format!("{}-error-msg", props.id))} aria-describedby={(!bad && !props.helper.is_empty()).then(|| format!("{}-helper-text", props.id))}
                        oninput={move |event: InputEvent| onchange.emit(input_value(&event))} />
                    if bad { { icon(&WARNING_FIELD, "16", "cds--text-input__invalid-icon") } }
                    <span class="cds--text-input__counter-alert" role="alert" aria-live="assertive" aria-atomic="true"></span>
                </div>
                { helper(&props.id, &props.helper, &props.invalid, props.disabled) }
            </div>
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct PasswordInputProps {
    pub id: AttrValue,
    pub label: AttrValue,
    pub value: AttrValue,
    pub onchange: Callback<String>,
    #[prop_or_default]
    pub helper: AttrValue,
    #[prop_or_default]
    pub invalid: AttrValue,
    #[prop_or_default]
    pub placeholder: AttrValue,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub first: bool,
    #[prop_or("off")]
    pub autocomplete: &'static str,
    #[prop_or_else(|| t("Show password"))]
    pub show: &'static str,
    #[prop_or_else(|| t("Hide password"))]
    pub hide: &'static str,
}

#[component]
pub fn PasswordInput(props: &PasswordInputProps) -> Html {
    let shown = use_d::<bool>();
    let bad = !props.invalid.is_empty();
    let onchange = props.onchange.clone();
    html! {
        <div class="cds--form-item cds--text-input-wrapper cds--password-input-wrapper">
            <label for={props.id.clone()} class={label_class(props.disabled)}>{ props.label.clone() }</label>
            <div class="cds--text-input__field-outer-wrapper">
                <div class="cds--text-input__field-wrapper" data-invalid={bad.then_some("true")}>
                    if bad { { icon(&WARNING_FIELD, "16", "cds--text-input__invalid-icon") } }
                    <input id={props.id.clone()} class={classes!("cds--text-input", "cds--password-input", bad.then_some("cds--text-input--invalid"))} autocomplete={props.autocomplete}
                        placeholder={some(props.placeholder.clone())} title={some(props.placeholder.clone())} disabled={props.disabled} data-modal-primary-focus={props.first.then_some("true")}
                        data-toggle-password-visibility={(!shown.get()).to_string()} type={if shown.get() { "text" } else { "password" }} value={props.value.clone()} spellcheck="false" autocapitalize="none"
                        data-invalid={bad.then_some("true")} aria-invalid={bad.then_some("true")} aria-errormessage={bad.then(|| format!("{}-error-msg", props.id))}
                        aria-describedby={(!bad && !props.helper.is_empty()).then(|| format!("{}-helper-text", props.id))} oninput={move |event: InputEvent| onchange.emit(input_value(&event))} />
                    <Tip class="cds--toggle-password-tooltip" align="bottom-end" label={if shown.get() { props.hide } else { props.show }} disabled={props.disabled}
                        button="cds--text-input--password__visibility__toggle cds--btn cds--tooltip__trigger cds--tooltip--a11y cds--tooltip--bottom cds--tooltip--align-end"
                        onclick={move |_| shown.set(!shown.get())}>
                        { if shown.get() { icon(&VIEW_OFF, "16", "cds--icon-visibility-off") } else { icon(&VIEW, "16", "cds--icon-visibility-on") } }
                    </Tip>
                </div>
                { helper(&props.id, &props.helper, &props.invalid, props.disabled) }
            </div>
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct TipProps {
    pub label: AttrValue,
    pub align: &'static str,
    /// Classes of the button.
    pub button: Classes,
    #[prop_or_default]
    pub class: Classes,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub named: bool,
    #[prop_or_default]
    pub node: NodeRef,
    pub onclick: Callback<MouseEvent>,
    pub children: Html,
}

/// A button with only a picture, and its name in a tooltip.
#[component]
pub fn Tip(props: &TipProps) -> Html {
    let id = use_id("tooltip");
    let open = use_d::<bool>();
    let pressed = use_d::<bool>();
    let timer = use_mut_ref(|| None);
    let later = {
        let timer = timer.clone();
        move |value: bool| *timer.borrow_mut() = Some(after(100, move || open.set(value)))
    };
    let now = move |value: bool| {
        timer.borrow_mut().take();
        if open.get() != value {
            open.set(value);
        }
    };
    {
        // Also while the focus is elsewhere and only the pointer opened it.
        let now = now.clone();
        use_effect_with(open.get(), move |open| {
            let listener = open.then(|| {
                EventListener::new(&document(), "keydown", move |event| {
                    if event.dyn_ref::<KeyboardEvent>().is_some_and(|event| event.key() == "Escape") {
                        now(false);
                    }
                })
            });
            move || drop(listener)
        });
    }
    let (enter, leave) = (later.clone(), later);
    let (focus, blur, click, escape) = (now.clone(), now.clone(), now.clone(), now);
    let onclick = props.onclick.clone();
    html! {
        <span class={classes!("cds--popover-container", "cds--popover--caret", "cds--popover--high-contrast", open.get().then_some("cds--popover--open"),
                format!("cds--popover--{}", props.align), "cds--tooltip", props.class.clone(), "cds--icon-tooltip", (props.named && props.disabled).then_some("cds--icon-tooltip--disabled"))}
            onkeydown={move |event: KeyboardEvent| if open.get() && event.key() == "Escape" { event.stop_propagation(); escape(false); }}>
            <div class="cds--tooltip-trigger__wrapper">
                <button ref={props.node.clone()} type="button" aria-label={props.named.then(|| props.label.clone())} aria-labelledby={(*id).clone()} class={props.button.clone()} disabled={props.disabled}
                    onfocus={move |_| if !pressed.get() { focus(true) }} onblur={move |_| { pressed.quiet(false); blur(false) }} onmousedown={move |_| pressed.quiet(true)}
                    onmouseenter={move |_| enter(true)} onmouseleave={move |_| leave(false)} onclick={move |event| { click(false); onclick.emit(event) }}>
                    { props.children.clone() }
                </button>
            </div>
            <span aria-hidden={(!open.get()).to_string()} id={(*id).clone()} role="tooltip" class="cds--popover">
                <span class="cds--popover-content cds--tooltip-content">{ props.label.clone() }</span>
                <span class="cds--popover-caret"></span>
            </span>
        </span>
    }
}

#[derive(Properties, PartialEq)]
pub struct NumberInputProps {
    pub id: AttrValue,
    pub label: AttrValue,
    pub value: AttrValue,
    pub min: i64,
    pub max: i64,
    pub onchange: Callback<String>,
    #[prop_or_default]
    pub helper: AttrValue,
    #[prop_or_default]
    pub invalid: AttrValue,
    #[prop_or_default]
    pub disabled: bool,
}

#[component]
pub fn NumberInput(props: &NumberInputProps) -> Html {
    let bad = !props.invalid.is_empty();
    let step = |by: i64| {
        let (value, min, max, onchange) = (props.value.trim().parse::<i64>().ok(), props.min, props.max, props.onchange.clone());
        move |_: MouseEvent| onchange.emit(value.map_or(min, |value| value.saturating_add(by).clamp(min, max)).to_string())
    };
    let onchange = props.onchange.clone();
    html! {
        <div class="cds--form-item">
            <div class="cds--number cds--number--helpertext" data-invalid={bad.then_some("true")}>
                <label for={props.id.clone()} class={label_class(props.disabled)} dir="auto">{ props.label.clone() }</label>
                <div class="cds--number__input-wrapper">
                    <input id={props.id.clone()} type="number" min={props.min.to_string()} max={props.max.to_string()} step="1" pattern="[0-9]*" inputmode="decimal" value={props.value.clone()} disabled={props.disabled}
                        data-invalid={bad.then_some("true")} aria-invalid={bad.then_some("true")}
                        aria-describedby={if bad { Some(format!("{}-error-msg", props.id)) } else { (!props.helper.is_empty()).then(|| format!("{}-helper-text", props.id)) }}
                        oninput={move |event: InputEvent| onchange.emit(input_value(&event))} />
                    if bad { { icon(&WARNING_FIELD, "16", "cds--number__invalid") } }
                    <div class="cds--number__controls">
                        <button aria-label={t("Decrement number")} class="cds--number__control-btn down-icon" tabindex="-1" title={t("Decrement number")} type="button" disabled={props.disabled} onclick={step(-1)}>{ icon(&SUBTRACT, "16", "down-icon") }</button>
                        <div class="cds--number__rule-divider"></div>
                        <button aria-label={t("Increment number")} class="cds--number__control-btn up-icon" tabindex="-1" title={t("Increment number")} type="button" disabled={props.disabled} onclick={step(1)}>{ icon(&ADD, "16", "up-icon") }</button>
                        <div class="cds--number__rule-divider"></div>
                    </div>
                </div>
                { helper(&props.id, &props.helper, &props.invalid, props.disabled) }
            </div>
        </div>
    }
}

#[derive(Clone, PartialEq)]
pub struct Choice {
    pub value: AttrValue,
    pub text: AttrValue,
    pub disabled: bool,
    /// More about it, under a radio button.
    pub detail: AttrValue,
}

pub fn choice(value: impl Into<AttrValue>, text: impl Into<AttrValue>) -> Choice {
    Choice { value: value.into(), text: text.into(), disabled: false, detail: AttrValue::default() }
}

#[derive(Properties, PartialEq)]
pub struct SelectProps {
    pub id: AttrValue,
    pub label: AttrValue,
    pub value: AttrValue,
    pub items: Vec<Choice>,
    pub onchange: Callback<String>,
    #[prop_or_default]
    pub helper: AttrValue,
    #[prop_or_default]
    pub class: Classes,
    #[prop_or_default]
    pub size: &'static str,
    #[prop_or_default]
    pub inline: bool,
    #[prop_or_default]
    pub hide_label: bool,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub first: bool,
    /// Shown for the control; else what is chosen.
    #[prop_or_default]
    pub title: AttrValue,
}

#[component]
pub fn Select(props: &SelectProps) -> Html {
    let node = use_node_ref();
    let chosen = props.items.iter().position(|item| item.value == props.value).or_else(|| props.items.iter().position(|item| !item.disabled));
    {
        // After every render: the browser shows what was picked, also when the app kept another choice.
        let node = node.clone();
        use_effect(move || {
            if let (Some(select), Some(chosen)) = (node.cast::<HtmlSelectElement>(), chosen)
                && select.selected_index() != chosen as i32
            {
                select.set_selected_index(chosen as i32);
            }
        });
    }
    let sized = (!props.size.is_empty()).then(|| format!("cds--select--{0} cds--layout--size-{0}", props.size));
    let onchange = props.onchange.clone();
    let field = html! {
        <div class="cds--select-input__wrapper">
            <select ref={node} id={props.id.clone()} class="cds--select-input" title={some(props.title.clone()).or_else(|| chosen.map(|chosen| props.items[chosen].text.clone()))} disabled={props.disabled} data-modal-primary-focus={props.first.then_some("true")}
                aria-describedby={(!props.inline && !props.helper.is_empty()).then(|| format!("{}-helper-text", props.id))}
                onchange={move |event: Event| onchange.emit(event.target_unchecked_into::<HtmlSelectElement>().value())}>
                { for props.items.iter().map(|item| html! { <option class="cds--select-option" value={item.value.clone()} disabled={item.disabled}>{ item.text.clone() }</option> }) }
            </select>
            { icon(&CHEVRON_DOWN, "16", "cds--select__arrow") }
        </div>
    };
    let help = helper(&props.id, &props.helper, &AttrValue::default(), props.disabled);
    html! {
        <div class={classes!("cds--form-item", props.class.clone())}>
            <div class={classes!("cds--select", props.inline.then_some("cds--select--inline"), props.disabled.then_some("cds--select--disabled"), sized)}>
                if !props.label.is_empty() {
                    <label for={props.id.clone()} class={classes!(label_class(props.disabled), props.hide_label.then_some("cds--visually-hidden"))} dir="auto">{ props.label.clone() }</label>
                }
                if props.inline { <div class="cds--select-input--inline__wrapper">{ field }{ help }</div> } else { { field }{ help } }
            </div>
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct CheckboxProps {
    pub id: AttrValue,
    pub label: Html,
    pub checked: bool,
    pub onchange: Callback<bool>,
    #[prop_or_default]
    pub helper: AttrValue,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub first: bool,
}

#[component]
pub fn Checkbox(props: &CheckboxProps) -> Html {
    let (onchange, checked) = (props.onchange.clone(), props.checked);
    html! {
        <div class="cds--form-item cds--checkbox-wrapper">
            <input type="checkbox" id={props.id.clone()} class="cds--checkbox" checked={props.checked} disabled={props.disabled} data-modal-primary-focus={props.first.then_some("true")}
                aria-describedby={(!props.helper.is_empty()).then(|| format!("{}-helper-text", props.id))} onchange={pressed(checked, onchange)} />
            <label for={props.id.clone()} class="cds--checkbox-label"><div class="cds--checkbox-label-text" dir="auto">{ props.label.clone() }</div></label>
            <div class="cds--checkbox__validation-msg"></div>
            { helper(&props.id, &props.helper, &AttrValue::default(), false) }
        </div>
    }
}

/// Reports a press and puts the box back, so that it shows what the app decides.
pub fn pressed(checked: bool, onchange: Callback<bool>) -> impl Fn(Event) {
    move |event: Event| {
        event.target_unchecked_into::<HtmlInputElement>().set_checked(checked);
        onchange.emit(!checked);
    }
}

#[derive(Properties, PartialEq)]
pub struct RadioGroupProps {
    pub name: AttrValue,
    pub legend: AttrValue,
    pub value: AttrValue,
    /// The id of each button, then its value and text.
    pub items: Vec<(AttrValue, Choice)>,
    pub onchange: Callback<String>,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub first: bool,
}

#[component]
pub fn RadioGroup(props: &RadioGroupProps) -> Html {
    let item = |(index, (id, item)): (usize, &(AttrValue, Choice))| {
        let (checked, value, onchange) = (item.value == props.value, item.value.to_string(), props.onchange.clone());
        let onchange = move |event: Event| {
            event.target_unchecked_into::<HtmlInputElement>().set_checked(checked);
            onchange.emit(value.clone());
        };
        let described = (!item.detail.is_empty()).then(|| format!("{id}-detail"));
        html! {
            <div class={classes!("cds--radio-button-wrapper", described.is_some().then_some("choice-detailed"))}>
                <input class="cds--radio-button" id={id.clone()} type="radio" value={item.value.clone()} {checked} name={props.name.clone()} disabled={props.disabled || item.disabled}
                    data-modal-primary-focus={(props.first && index == 0).then_some("true")} aria-describedby={described.clone()} {onchange} />
                <label for={id.clone()} class="cds--radio-button__label">
                    <span class="cds--radio-button__appearance"></span>
                    <span class="cds--radio-button__label-text" dir="auto">{ item.text.clone() }</span>
                </label>
                if described.is_some() { <p class="choice-detail" id={described}>{ item.detail.clone() }</p> }
            </div>
        }
    };
    html! {
        <div class="cds--form-item">
            <fieldset class="cds--radio-button-group cds--radio-button-group--vertical cds--radio-button-group--label-right" disabled={props.disabled}>
                <legend class={label_class(props.disabled)} dir="auto">{ props.legend.clone() }</legend>
                { for props.items.iter().enumerate().map(item) }
            </fieldset>
            <div class="cds--radio-button__validation-msg"></div>
        </div>
    }
}

#[derive(Properties, PartialEq)]
pub struct SearchProps {
    pub label: AttrValue,
    pub value: AttrValue,
    pub onchange: Callback<String>,
}

/// Whether a text has every word of a search, in any order.
pub fn matches(text: &str, wanted: &str) -> bool {
    let text = text.to_lowercase();
    wanted.to_lowercase().split_whitespace().all(|word| text.contains(word))
}

/// Narrows a table to one kind of row, next to its search; the first choice, with an empty value, shows all.
pub fn table_filter(id: &'static str, label: &'static str, value: String, items: Vec<Choice>, onchange: impl Fn(String) + 'static) -> Html {
    html! { <Select {id} {label} hide_label=true size="md" class="table-filter" {value} {items} onchange={Callback::from(onchange)} /> }
}

/// How many rows a search or filter leaves; nothing while all are shown.
pub fn shown_of(shown: usize, all: usize) -> String {
    if shown == all { String::new() } else { format!(" · showing {shown} of {all}") }
}

/// The filter above a table.
#[component]
pub fn TableSearch(props: &SearchProps) -> Html {
    let id = use_id("table-toolbar-search");
    let node = use_node_ref();
    let clear = {
        let (node, onchange) = (node.clone(), props.onchange.clone());
        move || {
            onchange.emit(String::new());
            focus(&node);
        }
    };
    let (onchange, filled, escape) = (props.onchange.clone(), !props.value.is_empty(), clear.clone());
    html! {
        <div role="search" aria-labelledby={format!("{id}-search")} class="cds--search cds--toolbar-search-container-persistent">
            <div class="cds--search-magnifier" tabindex="-1">{ icon(&SEARCH, "16", "cds--search-magnifier-icon") }</div>
            <label id={format!("{id}-search")} for={(*id).clone()} class="cds--label">{ props.label.clone() }</label>
            <input ref={node} autocomplete="off" class="cds--search-input" id={(*id).clone()} placeholder={props.label.clone()} tabindex="0" type="search" value={props.value.clone()}
                oninput={move |event: InputEvent| onchange.emit(input_value(&event))}
                onkeydown={move |event: KeyboardEvent| if event.key() == "Escape" { event.stop_propagation(); if filled { event.prevent_default(); escape(); } }} />
            <button aria-label={t("Clear search input")} class={classes!("cds--search-close", (!filled).then_some("cds--search-close--hidden"))} title={t("Clear search input")} type="button" onclick={move |_| clear()}>{ icon(&CLOSE, "16", "") }</button>
        </div>
    }
}

/// Focuses the first element one of the selectors finds.
pub fn focus_first(selectors: &[&str]) {
    let found = selectors.iter().find_map(|selector| crate::overlay::document().query_selector(selector).ok()?);
    if let Some(element) = found.and_then(|element| element.dyn_into::<HtmlElement>().ok()) {
        let _ = element.focus();
    }
}

pub fn focus(node: &NodeRef) {
    if let Some(element) = node.cast::<HtmlElement>() {
        let _ = element.focus();
    }
}

#[derive(Properties, PartialEq)]
pub struct TabsProps {
    pub label: AttrValue,
    pub titles: Vec<AttrValue>,
    pub selected: usize,
    pub onchange: Callback<usize>,
    /// One for each title; all stay in the page, so what was typed is kept.
    pub panels: Vec<Html>,
}

#[component]
pub fn Tabs(props: &TabsProps) -> Html {
    let id = use_id("ccs");
    let list = use_node_ref();
    let (count, selected, onchange) = (props.titles.len(), props.selected, props.onchange.clone());
    let onkeydown = {
        let list = list.clone();
        move |event: KeyboardEvent| {
            let next = match event.key().as_str() {
                "ArrowRight" => (selected + 1) % count,
                "ArrowLeft" => (selected + count - 1) % count,
                "Home" => 0,
                "End" => count - 1,
                _ => return,
            };
            event.prevent_default();
            onchange.emit(next);
            let tab = list.cast::<HtmlElement>().and_then(|list| list.query_selector_all("[role=tab]").ok()?.get(next as u32));
            if let Some(tab) = tab.and_then(|tab| tab.dyn_into::<HtmlElement>().ok()) {
                let _ = tab.focus();
            }
        }
    };
    let scroll = |label: &'static str, side: &'static str, picture: &Icon| {
        html! {
            <button aria-hidden="true" tabindex="-1" aria-label={label} class={classes!("cds--tab--overflow-nav-button", side, "cds--tab--overflow-nav-button--hidden")} type="button">{ icon(picture, "16", "") }</button>
        }
    };
    html! {
        <>
            <div class="cds--tabs">
                { scroll(t("Scroll left"), "cds--tab--overflow-nav-button--previous", &CHEVRON_LEFT) }
                <div ref={list} aria-label={props.label.clone()} role="tablist" class="cds--tab--list" {onkeydown}>
                    { for props.titles.iter().enumerate().map(|(index, title)| {
                        let (on, onchange) = (index == selected, props.onchange.clone());
                        html! {
                            <button key={index} aria-controls={format!("{id}-tabpanel-{index}")} aria-selected={on.to_string()} id={format!("{id}-tab-{index}")} role="tab" type="button" tabindex={if on { "0" } else { "-1" }}
                                class={classes!("cds--tabs__nav-item", "cds--tabs__nav-link", on.then_some("cds--tabs__nav-item--selected"))} onclick={move |_| onchange.emit(index)}>
                                <div class="cds--tabs__nav-item-label-wrapper"><span class="cds--tabs__nav-item-label" dir="auto">{ title.clone() }</span></div>
                            </button>
                        }
                    }) }
                </div>
                { scroll(t("Scroll right"), "cds--tab--overflow-nav-button--next", &CHEVRON_RIGHT) }
            </div>
            { for props.panels.iter().enumerate().map(|(index, panel)| html! {
                <div key={index} aria-labelledby={format!("{id}-tab-{index}")} id={format!("{id}-tabpanel-{index}")} class="cds--tab-content" role="tabpanel" hidden={index != selected}>{ panel.clone() }</div>
            }) }
        </>
    }
}

#[derive(Properties, PartialEq)]
pub struct AccordionProps {
    pub title: AttrValue,
    #[prop_or_default]
    pub open: bool,
    pub children: Html,
}

/// An accordion with one item.
#[component]
pub fn Accordion(props: &AccordionProps) -> Html {
    let id = use_id("accordion-item");
    let initially = props.open;
    let open = use_s(|| initially);
    html! {
        <ul class="cds--accordion cds--accordion--end">
            <li class={classes!("cds--accordion__item", open.get().then_some("cds--accordion__item--active"))}>
                <button type="button" aria-controls={(*id).clone()} aria-expanded={open.get().to_string()} class="cds--accordion__heading" onclick={move |_| open.set(!open.get())}
                    onkeydown={move |event: KeyboardEvent| if open.get() && event.key() == "Escape" { event.stop_propagation(); open.set(false); }}>
                    { icon(&CHEVRON_RIGHT, "16", "cds--accordion__arrow") }
                    <div class="cds--accordion__title" dir="auto">{ props.title.clone() }</div>
                </button>
                <div class="cds--accordion__wrapper"><div id={(*id).clone()} class="cds--accordion__content">{ props.children.clone() }</div></div>
            </li>
        </ul>
    }
}

#[derive(Properties, PartialEq)]
pub struct PaginationProps {
    pub total: usize,
    /// Counted from 1.
    pub page: usize,
    pub size: usize,
    pub sizes: Vec<usize>,
    /// The page and how many it shows.
    pub onchange: Callback<(usize, usize)>,
}

#[component]
pub fn Pagination(props: &PaginationProps) -> Html {
    let id = use_id("cds-pagination-select-id");
    let (back, forward) = (use_node_ref(), use_node_ref());
    let (total, page, size) = (props.total, props.page, props.size);
    let pages = total.div_ceil(size).max(1);
    let last = (page * size).min(total);
    let first = (size * (page - 1) + 1).min(total);
    let numbers = |numbers: &mut dyn Iterator<Item = usize>| numbers.map(|number| choice(number.to_string(), number.to_string())).collect::<Vec<_>>();
    let (resize, jump, previous, next) = (props.onchange.clone(), props.onchange.clone(), props.onchange.clone(), props.onchange.clone());
    let (to_back, to_forward) = (back.clone(), forward.clone());
    let turn = |side: &'static str, off: bool| classes!("cds--pagination__button", side, off.then_some("cds--pagination__button--no-index"), "cds--btn", "cds--btn--ghost", off.then_some("cds--btn--disabled"), "cds--btn--icon-only");
    html! {
        <div class="cds--pagination cds--pagination--md cds--layout--size-md">
            <div class="cds--pagination__left">
                <label id={format!("{id}-count-label")} class="cds--pagination__text" for={(*id).clone()}>{ t("Items per page:") }</label>
                <Select id={(*id).clone()} class="cds--select__item-count" label="" inline=true value={size.to_string()} items={numbers(&mut props.sizes.iter().copied())}
                    onchange={move |value: String| resize.emit((1, value.parse().unwrap_or(size)))} />
                <span class="cds--pagination__text cds--pagination__items-count">{ tr!("{0}–{1} of {2}", first, last, count_of(total, "item")) }</span>
            </div>
            <div class="cds--pagination__right">
                <Select key={page} id={format!("{id}-right")} class="cds--select__page-number" label={tr!("Page of {0}", count_of(pages, "page"))} hide_label=true inline=true value={page.to_string()}
                    items={numbers(&mut (1..=pages))} onchange={move |value: String| jump.emit((value.parse().unwrap_or(page), size))} />
                <span class="cds--pagination__text">{ tr!("of {0}", count_of(pages, "page")) }</span>
                <div class="cds--pagination__control-buttons">
                    <Tip named=true align="top" label={t("Previous page")} node={back} disabled={page == 1} button={turn("cds--pagination__button--backward", page == 1)}
                        onclick={move |_| { previous.emit((page - 1, size)); if page == 2 { focus_soon(&to_forward) } }}>{ icon(&CARET_LEFT, "16", "") }</Tip>
                    <Tip named=true align="top" label={t("Next page")} node={forward} disabled={page >= pages} button={turn("cds--pagination__button--forward", page >= pages)}
                        onclick={move |_| { next.emit((page + 1, size)); if page + 1 == pages { focus_soon(&to_back) } }}>{ icon(&CARET_RIGHT, "16", "") }</Tip>
                </div>
            </div>
        </div>
    }
}

/// Focuses once what is changing now is on screen.
pub fn focus_soon(node: &NodeRef) {
    let node = node.clone();
    after(0, move || focus(&node)).forget();
}

#[derive(Properties, PartialEq)]
pub struct RowBoxProps {
    pub id: AttrValue,
    pub name: AttrValue,
    pub label: AttrValue,
    pub checked: bool,
    #[prop_or_default]
    pub some: bool,
    #[prop_or_default]
    pub disabled: bool,
    pub onchange: Callback<bool>,
}

/// The box that selects one row, or with some all of them.
#[component]
pub fn RowBox(props: &RowBoxProps) -> Html {
    let node = use_node_ref();
    {
        let node = node.clone();
        use_effect_with(props.some, move |some| {
            if let Some(input) = node.cast::<HtmlInputElement>() {
                input.set_indeterminate(*some);
            }
        });
    }
    html! {
        <div class="cds--checkbox--inline">
            <input ref={node} class="cds--checkbox" id={props.id.clone()} type="checkbox" name={props.name.clone()} checked={props.checked} disabled={props.disabled} onchange={pressed(props.checked, props.onchange.clone())} />
            <label for={props.id.clone()} class="cds--checkbox-label"><span class="cds--visually-hidden">{ props.label.clone() }</span></label>
        </div>
    }
}

/// The heading of a column that isn't sorted.
pub fn head(text: impl Into<AttrValue>) -> Html {
    head_in("", text)
}
pub fn head_in(class: &'static str, text: impl Into<AttrValue>) -> Html {
    html! { <th scope="col" class={(!class.is_empty()).then_some(class)}><div class="cds--table-header-label">{ text.into() }<div class="cds--table-header-label--decorator-inner"></div></div></th> }
}

/// The heading of a column that sorts: down is whether it does so now, and downwards.
#[derive(Properties, PartialEq)]
pub struct SortHeadProps {
    pub text: AttrValue,
    #[prop_or_default]
    pub class: &'static str,
    pub down: Option<bool>,
    pub onclick: Callback<MouseEvent>,
}

#[component]
pub fn SortHead(props: &SortHeadProps) -> Html {
    let id = use_id("table-sort");
    let (text, order) = (&props.text, match props.down {
        None => "none",
        Some(false) => "ascending",
        Some(true) => "descending",
    });
    let next = match props.down {
        None => tr!("Click to sort rows by {0} header in ascending order", text),
        Some(false) => tr!("Click to sort rows by {0} header in descending order", text),
        Some(true) => tr!("Click to unsort rows by {0} header", text),
    };
    html! {
        <th scope="col" aria-sort={order} class={classes!(props.class, "cds--table-sort__header")}>
            <div class="cds--table-sort__description" id={(*id).clone()}>{ next }</div>
            <button type="button" aria-describedby={(*id).clone()} onclick={props.onclick.clone()}
                class={classes!(props.class, "cds--table-sort", props.down.map(|_| "cds--table-sort--active"), (props.down == Some(true)).then_some("cds--table-sort--descending"))}>
                <span class="cds--table-sort__flex"><div class="cds--table-header-label">{ text }</div>{ icon(&ARROW_UP, "20", "cds--table-sort__icon") }{ icon(&ARROWS, "20", "cds--table-sort__icon-unsorted") }</span>
            </button>
        </th>
    }
}

/// Whether a column sorts downwards now, if at all, and the order its heading asks for next.
pub fn sorting(sort: Option<(usize, bool)>, column: usize) -> (Option<bool>, Option<(usize, bool)>) {
    let down = sort.filter(|(sorted, _)| *sorted == column).map(|(_, down)| down);
    let next = match down {
        None => Some((column, false)),
        Some(false) => Some((column, true)),
        Some(true) => None,
    };
    (down, next)
}

pub fn table_toolbar(label: &'static str, children: Html) -> Html {
    html! { <section role="group" aria-label={label} class="cds--table-toolbar"><div class="cds--toolbar-content">{ children }</div></section> }
}

pub fn checkbox_group(legend: &'static str, children: Html) -> Html {
    html! { <fieldset class="cds--checkbox-group"><legend class="cds--label">{ legend }</legend>{ children }<div class="cds--checkbox-group__validation-msg"></div></fieldset> }
}

#[derive(Properties, PartialEq)]
pub struct TableContainerProps {
    pub title: AttrValue,
    #[prop_or_default]
    pub description: AttrValue,
    /// Names the table when its title is not enough.
    #[prop_or_default]
    pub label: AttrValue,
    #[prop_or("md")]
    pub size: &'static str,
    #[prop_or_default]
    pub class: &'static str,
    /// Between the title and the table.
    #[prop_or_default]
    pub toolbar: Html,
    /// Under the table.
    #[prop_or_default]
    pub footer: Html,
    /// The cells of the heading row.
    pub head: Html,
    /// The rows.
    pub children: Html,
}

#[component]
pub fn TableContainer(props: &TableContainerProps) -> Html {
    let id = use_id("tc");
    let described = !props.description.is_empty();
    html! {
        <section class="cds--data-table-container">
            <div class="cds--data-table-header"><div class="cds--data-table-header__content">
                <h2 class="cds--data-table-header__title" id={format!("{id}-title")}>{ props.title.clone() }</h2>
                if described { <p class="cds--data-table-header__description" id={format!("{id}-description")}>{ props.description.clone() }</p> }
            </div></div>
            { props.toolbar.clone() }
            <div class="cds--data-table-content">
                <table aria-labelledby={format!("{id}-title")} aria-describedby={described.then(|| format!("{id}-description"))} aria-label={some(props.label.clone())}
                    class={classes!("cds--data-table", format!("cds--data-table--{}", props.size), props.class)}>
                    <thead><tr>{ props.head.clone() }</tr></thead>
                    <tbody aria-live="polite">{ props.children.clone() }</tbody>
                </table>
            </div>
            { props.footer.clone() }
        </section>
    }
}
