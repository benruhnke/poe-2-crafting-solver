//! Searching in lists.

use eframe::egui::{self, Ui};

pub fn field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(width),
    )
}

/// Does the text contain every word of the search?
pub fn matches(text: &str, search: &str) -> bool {
    let (text, search) = (text.to_lowercase(), search.to_lowercase());
    search.split_whitespace().all(|w| text.contains(w))
}
