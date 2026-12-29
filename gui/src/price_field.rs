//! A field for a price: a number, and the currency it is meant in.

use crate::icons::{self, labelled};
use eframe::egui::{self, Response, Ui};
use poe_calc::data::Prices;

const EXALTED: &str = "Exalted Orb";
/// The currencies to choose from, with their names on the trade site.
const CURRENCIES: [(&str, &str); 3] = [
    (EXALTED, "exalted"),
    ("Chaos Orb", "chaos"),
    ("Divine Orb", "divine"),
];

/// The currency of one field. The price itself belongs to the caller, who counts in Exalted Orbs.
#[derive(Clone)]
pub struct PriceField {
    item: &'static str,
    /// Its price in Exalted Orbs.
    rate: f64,
}

impl PriceField {
    pub fn exalted() -> Self {
        PriceField {
            item: EXALTED,
            rate: 1.0,
        }
    }

    pub fn divine(prices: &Prices) -> Self {
        PriceField::new("Divine Orb", prices)
    }

    /// The currency with this name on the trade site.
    pub fn of_trade_site(name: &str, prices: &Prices) -> Option<Self> {
        let (item, _) = CURRENCIES.into_iter().find(|c| c.1 == name)?;
        prices.get(item).ok()?;
        Some(PriceField::new(item, prices))
    }

    fn new(item: &'static str, prices: &Prices) -> Self {
        let rate = prices.get(item).unwrap_or(1.0);
        PriceField { item, rate }
    }

    /// So many of the currency, in Exalted Orbs.
    pub fn worth(&self, amount: f64) -> f64 {
        amount * self.rate
    }

    /// The number stays the same: "2" in another currency, or at new prices.
    fn change(&mut self, new: PriceField, price: &mut f64) {
        if new.rate != self.rate {
            *price *= new.rate / self.rate;
        }
        *self = new;
    }

    /// Shows the field. `id`: different for each field on a page. The answer is about the number.
    pub fn ui(&mut self, ui: &mut Ui, id: &str, prices: &Prices, price: &mut f64) -> Response {
        self.change(PriceField::new(self.item, prices), price);
        let mut amount = *price / self.rate;
        let field = egui::DragValue::new(&mut amount)
            .range(0.0..=1_000_000.0)
            .speed(0.1)
            .max_decimals(2);
        let number = ui.add(field);
        if number.changed() {
            *price = self.worth(amount);
        }
        if let Some(item) = self.list(ui, id, prices) {
            self.change(PriceField::new(item, prices), price);
        }
        number
    }

    /// The list of currencies. Returns a newly chosen one.
    fn list(&self, ui: &mut Ui, id: &str, prices: &Prices) -> Option<&'static str> {
        let mut chosen = None;
        let name = if icons::exists(ui, self.item) {
            ""
        } else {
            self.item
        };
        egui::ComboBox::from_id_salt(("currency", id))
            .selected_text(labelled(ui, Some(self.item), name))
            .width(30.0)
            .show_ui(ui, |ui| {
                for (item, _) in CURRENCIES {
                    if item != EXALTED && prices.get(item).is_err() {
                        continue;
                    }
                    let text = labelled(ui, Some(item), item);
                    let selected = item == self.item;
                    if ui.selectable_label(selected, text).clicked() && !selected {
                        chosen = Some(item);
                    }
                }
            })
            .response
            .on_hover_text(self.item);
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prices(divine: f64) -> Prices {
        let text = format!("name\tprice\nDivine Orb\t{divine}\n");
        Prices::from_tsv(&text).unwrap()
    }

    #[test]
    fn the_number_stays() {
        let (old, new) = (prices(300.0), prices(400.0));
        let mut field = PriceField::exalted();
        let mut price = 2.0;
        field.change(PriceField::divine(&old), &mut price);
        assert_eq!(price, 600.0);
        field.change(PriceField::divine(&new), &mut price);
        assert_eq!(price, 800.0);
        field.change(PriceField::exalted(), &mut price);
        assert_eq!(price, 2.0);
    }

    #[test]
    fn prices_from_the_trade_site() {
        let p = prices(300.0);
        let field = PriceField::of_trade_site("divine", &p).unwrap();
        assert_eq!(field.worth(2.0), 600.0);
        // Without a known price, and other currencies.
        assert!(PriceField::of_trade_site("chaos", &p).is_none());
        assert!(PriceField::of_trade_site("mirror", &p).is_none());
    }
}
