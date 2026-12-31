//! The languages of the interface. Its English texts are the keys of one file for each other language; a text without
//! an entry stays English, as does what the core writes: reviews, steps, errors and logs.
use std::collections::HashMap;
use std::sync::LazyLock;

/// The tag for the document, the name in the menu and the texts.
pub static LANGUAGES: [(&str, &str, &str); 2] = [("en", "English", "{}"), ("bn-Latn", "Bangla (Latin letters)", include_str!("../languages/bn-Latn.json"))];

const LANGUAGE: &str = "grm.language";

type Texts = HashMap<String, String>;

static CHOSEN: LazyLock<(&str, Texts)> = LazyLock::new(|| {
    let (tag, _, texts) = LANGUAGES.iter().find(|(tag, ..)| stored().as_deref() == Some(*tag)).unwrap_or(&LANGUAGES[0]);
    (tag, serde_json::from_str(texts).unwrap_or_default())
});

fn storage() -> Option<web_sys::Storage> {
    if cfg!(target_arch = "wasm32") { web_sys::window()?.local_storage().ok()? } else { None } // tests have no window
}

fn stored() -> Option<String> {
    storage()?.get_item(LANGUAGE).ok()?
}

pub fn language() -> &'static str {
    CHOSEN.0
}

/// Starts the interface again in this language; what the app is doing goes on.
pub fn choose(tag: &str) {
    if let (Some(storage), Some(window)) = (storage(), web_sys::window())
        && storage.set_item(LANGUAGE, tag).is_ok()
    {
        let _ = window.location().reload();
    }
}

/// The text in the chosen language.
pub fn t(text: &'static str) -> &'static str {
    CHOSEN.1.get(text).map_or(text, String::as_str)
}

/// Puts the values where {0}, {1} and so on stand. What a value contains is left alone.
pub fn fill(text: &str, values: &[&dyn std::fmt::Display]) -> String {
    let mut parts = text.split('{');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let value = part.split_once('}').and_then(|(number, rest)| Some((values.get(number.parse::<usize>().ok()?)?, rest)));
        match value {
            Some((value, rest)) => out += &format!("{value}{rest}"),
            None => out.extend(["{", part]),
        }
    }
    out
}

/// Like format!, in the chosen language; the places are numbered so a translation can change their order.
macro_rules! tr {
    ($text:literal $(, $value:expr)* $(,)?) => { $crate::i18n::fill($crate::i18n::t($text), &[$(&$value as &dyn std::fmt::Display),*]) };
}
pub(crate) use tr;

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;
    use std::collections::BTreeSet;

    fn found(pattern: &str, text: &str) -> BTreeSet<String> {
        Regex::new(pattern).unwrap().captures_iter(text).map(|c| c[1].to_owned()).collect()
    }

    /// Every text in the code. Those of the tables are looked up where they are shown.
    fn texts() -> BTreeSet<String> {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut all = BTreeSet::from(["change", "item", "other runner", "page", "run", "runner"].map(str::to_owned)); // count_of
        for file in std::fs::read_dir(folder).unwrap() {
            let path = file.unwrap().path();
            if !path.ends_with("i18n.rs") {
                let code = std::fs::read_to_string(path).unwrap();
                let found = found(r#"\b(?:t\(|tr!\(\s*)("(?:[^"\\]|\\.)*")"#, &code);
                all.extend(found.iter().map(|text| serde_json::from_str::<String>(text).unwrap()));
            }
        }
        all.extend(crate::VIEWS.iter().flat_map(|view| [view.group, view.title, view.description]).map(str::to_owned));
        all.extend(crate::dialogs::VERBS.iter().flat_map(|verb| [verb.title, verb.button, verb.done, verb.several]).map(str::to_owned));
        all.extend(crate::tools::ROLES.iter().flat_map(|(_, name, does)| [name, does]).map(|text| (*text).to_owned()));
        all.extend(crate::tools::TOOL_ACTIONS.iter().map(|(_, text, _)| (*text).to_owned()));
        let pairs = [&crate::THEMES[..], &crate::runners::STATES, &crate::workflows::STATES];
        all.extend(pairs.into_iter().flatten().map(|(_, text)| (*text).to_owned()));
        all.extend(crate::inventory::COLUMNS.iter().map(|(text, _)| (*text).to_owned()));
        all
    }

    #[test]
    fn every_text_is_translated_with_its_values() {
        for (tag, _, file) in &LANGUAGES[1..] {
            let have: Texts = serde_json::from_str(file).unwrap();
            let missing: Vec<_> = texts().into_iter().filter(|text| !have.contains_key(text)).collect();
            assert!(missing.is_empty(), "{tag} lacks {}: {missing:#?}", missing.len());
            for (text, own) in &have {
                assert_eq!(found(r"\{(\d+)\}", text), found(r"\{(\d+)\}", own), "{tag}: {text}");
                assert_eq!((text.starts_with(' '), text.ends_with(' ')), (own.starts_with(' '), own.ends_with(' ')), "{tag}: {text:?}");
                assert!(own.chars().all(|c| !('\u{980}'..='\u{9ff}').contains(&c)), "{tag}: {text}");
            }
        }
    }

    #[test]
    fn values_are_put_in_place_once() {
        assert_eq!(fill("{1} of {0}, {2} {x} {", &[&"{1}", &"b"]), "b of {1}, {2} {x} {");
        assert_eq!(tr!("{0} left", 3), "3 left");
    }
}
