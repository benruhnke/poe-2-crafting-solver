//! The league, and the age of its prices.

use super::Request;
use crate::market::Market;
use crate::style::{self, muted};
use eframe::egui::{self, RichText, Ui};
use poe_calc::prices::MIN_AGE;
use poe_calc::tr;

/// The league, and where its prices come from.
pub(super) fn prices(ui: &mut Ui, market: &Market) -> Option<Request> {
    let set = &market.set;
    let mut request = None;
    style::row_wrapped(ui, |ui| {
        style::title(ui, tr!("prices.title"));
        ui.add_enabled_ui(market.downloading().is_none(), |ui| {
            request = leagues(ui, market).map(Request::League);
        });
        let hours = set.age().as_secs() / 3600;
        let age = match hours {
            0 => tr!("prices.age_new").to_string(),
            1 => tr!("prices.age_hour").to_string(),
            2..48 => tr!("prices.age_hours", hours = hours),
            _ => tr!("prices.age_days", days = hours / 24),
        };
        ui.label(age).on_hover_text(set.label());
        if let Some(league) = market.downloading() {
            ui.spinner();
            muted(ui, tr!("prices.asking", league = league));
        } else {
            let button = egui::Button::new(tr!("prices.get_new"));
            let button = ui
                .add_enabled(set.age() >= MIN_AGE, button)
                .on_disabled_hover_text(tr!("prices.get_new_disabled_tip"));
            if button.clicked() {
                request = Some(Request::Prices);
            }
        }
        if !set.old.is_empty() {
            style::info(ui, &tr!("prices.old_tip", items = set.old.join(", ")));
        }
    });
    if let Some(e) = &market.error {
        ui.label(RichText::new(tr!("prices.not_saved", reason = e)).color(style::LOW));
    }
    request
}

/// Returns a newly chosen league.
fn leagues(ui: &mut Ui, market: &Market) -> Option<String> {
    let mut chosen = None;
    let current = &market.set.league;
    egui::ComboBox::from_id_salt("league")
        .selected_text(current)
        .width(230.0)
        .show_ui(ui, |ui| {
            for (i, league) in market.leagues.iter().enumerate() {
                let name = if i == 0 {
                    RichText::new(tr!("prices.league_current", league = league))
                } else {
                    RichText::new(league)
                };
                let selected = league == current;
                if ui.selectable_label(selected, name).clicked() && !selected {
                    chosen = Some(league.clone());
                }
            }
        })
        .response
        .on_hover_text(tr!("prices.league_tip"));
    chosen
}
