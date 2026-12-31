//! The icon on Linux that keeps the app running while its window is closed.
use crate::NAME;
use crate::app::{Ask, ICON, picture, state};
use anyhow::Result;
use ksni::menu::StandardItem;
use ksni::{Handle, Icon, MenuItem, ToolTip, TrayMethods};
use tokio::runtime::Runtime;

pub struct Tray(Handle<Item>);

struct Item {
    send: Box<dyn Fn(Ask) + Send>,
    icon: Icon,
    /// What the menu says about the runners.
    state: String,
    tooltip: String,
}

impl Tray {
    pub fn open(runtime: &Runtime, send: impl Fn(Ask) + Send + 'static) -> Result<Tray> {
        let item = Item { send: Box::new(send), icon: icon(), state: state(&[]), tooltip: NAME.into() };
        // The desktop may start showing icons only later.
        Ok(Tray(runtime.block_on(item.assume_sni_available(true).spawn())?))
    }

    pub fn tell(&self, runtime: &Runtime, text: &str) {
        let (state, tooltip) = (text.to_owned(), format!("{NAME}: {text}"));
        runtime.block_on(self.0.update(move |item| (item.state, item.tooltip) = (state, tooltip)));
    }
}

fn icon() -> Icon {
    let (mut data, width, height) = picture(ICON);
    data.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.rotate_right(1)); // RGBA to ARGB
    Icon { width: width as i32, height: height as i32, data }
}

/// A menu takes a single underscore as the mark of a shortcut key.
fn label(text: &str) -> String {
    text.replace('_', "__")
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "ghrunner-desktop".into()
    }

    fn title(&self) -> String {
        NAME.into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { icon_pixmap: self.icon_pixmap(), title: NAME.into(), description: self.tooltip.clone(), ..ToolTip::default() }
    }

    fn activate(&mut self, _: i32, _: i32, token: Option<String>) {
        (self.send)(Ask::Show(token.filter(|token| !token.is_empty())));
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let open = |item: &mut Self, token: Option<String>| ksni::Tray::activate(item, 0, 0, token);
        vec![
            StandardItem { label: label(&self.state), enabled: false, ..StandardItem::default() }.into(),
            MenuItem::Separator,
            StandardItem { label: format!("Open {NAME}"), activate: Box::new(open), ..StandardItem::default() }.into(),
            MenuItem::Separator,
            StandardItem { label: format!("Quit {NAME}"), activate: Box::new(|item: &mut Self, _| (item.send)(Ask::Quit)), ..StandardItem::default() }.into(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn the_menu_says_opens_and_quits() {
        let (send, asked) = mpsc::channel();
        let mut item = Item { send: Box::new(move |ask| send.send(ask).unwrap()), icon: icon(), state: "a_b: stopped".into(), tooltip: String::new() };
        let mut entries = vec![];
        for entry in ksni::Tray::menu(&item) {
            if let MenuItem::Standard(entry) = entry {
                entries.push((entry.label, entry.enabled));
                (entry.activate)(&mut item, Some(String::new()));
            }
        }
        assert_eq!(entries, [("a__b: stopped".into(), false), (format!("Open {NAME}"), true), (format!("Quit {NAME}"), true)]);
        assert!(matches!(asked.try_iter().collect::<Vec<_>>()[..], [Ask::Show(None), Ask::Quit]));
        assert_eq!(item.icon.data.len(), (item.icon.width * item.icon.height * 4) as usize);
    }
}
