//! Items from the clipboard.

use eframe::egui::{self, Ui};
use poe_calc::import::is_item;
use poe_calc::tr;

/// The text that was pasted just now, if it is meant for the page and not for a text field.
pub fn pasted(ui: &Ui) -> Option<String> {
    let text = ui.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Paste(text) => Some(text.clone()),
            _ => None,
        })
    });
    let typing = ui.ctx().egui_wants_keyboard_input();
    text.filter(|t| is_item(t) || !typing)
}

/// The button that does the same as Ctrl+V: the text comes back from `pasted`.
pub fn button(ui: &mut Ui, tip: &str) {
    if ui
        .button(tr!("common.paste_item"))
        .on_hover_text(tip)
        .clicked()
    {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }
}
