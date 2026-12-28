//! The base item: its type, item level and price.

use super::{TargetScreen, empty};
use crate::overview::trade_button;
use crate::paste;
use crate::style::{self, muted};
use eframe::egui::{self, RichText, Ui};
use poe_calc::moddata::BaseItem;
use poe_calc::model::Rarity;
use poe_calc::problem::{GameData, ItemClass, NORMAL_QUALITY};
use poe_calc::tr;
use poe_calc::trade;

impl TargetScreen {
    pub(super) fn base(&mut self, ui: &mut Ui, data: &GameData, league: &str) {
        style::row(ui, |ui| {
            style::title(ui, tr!("target.base_item"));
            style::from_right(ui, |ui| paste::button(ui, tr!("target.paste_item_tip")));
        });
        style::row_wrapped(ui, |ui| self.base_item(ui, data));
        style::row_wrapped(ui, |ui| {
            let class = data.class(&self.problem.class).ok();
            if !class.is_some_and(ItemClass::is_jewel) {
                ui.label(tr!("target.item_level"));
                ui.add(egui::DragValue::new(&mut self.problem.ilvl).range(65..=100));
            }
            if let Some(class) = class {
                self.enough_level(ui, class);
            }
            if !class.is_some_and(ItemClass::is_jewel) {
                ui.add_space(12.0);
            }
            self.base_price(ui, data, class);
            if let Some(class) = class {
                let link = trade::base_link(class, &self.problem, league);
                trade_button(ui, false, league, link);
            }
        });
        self.rising(ui, data);
        let Ok(class) = data.class(&self.problem.class) else {
            return;
        };
        let mut bases = class.bases.iter();
        let base = bases.find(|b| Some(&b.name) == self.problem.base.as_ref());
        if let Some(facts) = base.map(|b| facts(class, b))
            && !facts.is_empty()
        {
            muted(ui, facts.join("; "));
        }
        // Without a choice, warn if no base of the type is supported.
        let supported = class.bases.iter().any(|b| b.unsupported.is_none());
        let warning = match base {
            Some(b) => b.unsupported.as_ref(),
            None if supported => None,
            None => class.bases.first().and_then(|b| b.unsupported.as_ref()),
        };
        if let Some(why) = warning {
            let text = tr!("target.base_unsupported", reason = why);
            ui.label(RichText::new(text).color(style::BAD));
        }
    }

    /// What kind of item it is.
    fn base_item(&mut self, ui: &mut Ui, data: &GameData) {
        if let Some(id) = class_picker(ui, data, &self.problem.class) {
            if data.class(&id).is_ok_and(ItemClass::is_jewel) {
                // Not shown: every item level is enough.
                self.problem.ilvl = empty().ilvl;
            }
            self.problem.class = id;
            self.problem.base = None;
            self.problem.lines.clear();
            self.notes.clear();
        }
        if let Ok(class) = data.class(&self.problem.class)
            && !class.bases.is_empty()
            && !class.is_jewel()
        {
            let search = &mut self.base_search;
            base_picker(ui, class, None, search, &mut self.problem.base);
        }
    }

    /// A warning if the item level is too low for the wanted mods.
    fn enough_level(&mut self, ui: &mut Ui, class: &ItemClass) {
        if self.problem.lines.is_empty() {
            return;
        }
        let min = self.problem.min_ilvl(class);
        if self.problem.ilvl < min {
            ui.label(RichText::new(tr!("target.needs_level", min = min)).color(style::BAD));
            if ui.button(tr!("target.use_level", min = min)).clicked() {
                self.problem.ilvl = min;
            }
        }
    }

    fn base_price(&mut self, ui: &mut Ui, data: &GameData, class: Option<&ItemClass>) {
        let start = class.and_then(|c| self.problem.start_rarity(c).ok());
        let start = start.unwrap_or(Rarity::Normal);
        ui.label(tr!("target.base_price", rarity = format!("{:?}", start)));
        let (p, currency) = (&mut self.problem, &mut self.base_currency);
        let later = p.rising.as_mut().map(|r| &mut r.later);
        currency.refresh(data, [Some(&mut p.base_price), later]);
        currency.price(ui, &mut p.base_price);
        let later = p.rising.as_mut().map(|r| &mut r.later);
        currency.choose(ui, data, [Some(&mut p.base_price), later]);
        let special = match start {
            Rarity::Normal => "",
            Rarity::Magic => tr!("target.base_price_magic_tip"),
            Rarity::Rare => tr!("target.base_price_rare_tip"),
        };
        style::info(ui, &tr!("target.base_price_tip", special = special));
    }
}

/// What a base gives, and where it differs from others.
fn facts(class: &ItemClass, b: &BaseItem) -> Vec<String> {
    let mut facts = b.implicits.clone();
    if b.max_quality != NORMAL_QUALITY {
        facts.push(tr!("target.max_quality", percent = b.max_quality));
    }
    let [prefixes, suffixes] = b.max_affixes();
    if [prefixes, suffixes] != class.normal_affixes() {
        let [p, s] = [prefixes, suffixes].map(|n| n.saturating_sub(2));
        facts.push(if b.rare_only {
            tr!(
                "target.max_affixes_rare",
                prefixes = prefixes,
                suffixes = suffixes
            )
        } else {
            tr!(
                "target.max_affixes",
                magic_prefixes = p,
                magic_suffixes = s,
                prefixes = prefixes,
                suffixes = suffixes
            )
        });
    }
    facts
}

/// The category, then the item types in it. Returns a newly chosen type.
fn class_picker(ui: &mut Ui, data: &GameData, current: &str) -> Option<String> {
    let class = data.class(current).ok();
    let category = class.map_or("", |c| c.category.as_str());
    let mut chosen = None;
    egui::ComboBox::from_id_salt("category")
        .selected_text(category)
        .width(170.0)
        .height(520.0)
        .show_ui(ui, |ui| {
            // Classes of one category are next to each other. A category starts with its first one.
            for group in data.classes.chunk_by(|a, b| a.category == b.category) {
                let first = &group[0];
                let selected = first.category == category;
                if ui.selectable_label(selected, &first.category).clicked() && !selected {
                    chosen = Some(first.id.clone());
                }
            }
        });
    egui::ComboBox::from_id_salt("class")
        .selected_text(class.map_or("", |c| c.name.as_str()))
        .width(250.0)
        .height(520.0)
        .show_ui(ui, |ui| {
            for c in data.classes.iter().filter(|c| c.category == category) {
                let selected = c.id == current;
                if ui.selectable_label(selected, &c.name).clicked() && !selected {
                    chosen = Some(c.id.clone());
                }
            }
        });
    chosen
}

/// The base items of a type, or `only` some of them, with a search field.
pub fn base_picker(
    ui: &mut Ui,
    class: &ItemClass,
    only: Option<&[Option<String>]>,
    search: &mut String,
    base: &mut Option<String>,
) {
    let offered =
        |base: Option<&String>| only.is_none_or(|only| only.iter().any(|b| b.as_ref() == base));
    let any = tr!("target.any_base");
    let list = egui::ComboBox::from_id_salt("base")
        .selected_text(base.as_deref().unwrap_or(any))
        .width(230.0)
        .height(520.0)
        .truncate()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            search_field(ui, search, tr!("target.search_base"));
            let mut chosen = None;
            if offered(None)
                && search.trim().is_empty()
                && ui.selectable_label(base.is_none(), any).clicked()
            {
                chosen = Some(None);
            }
            for b in class.bases.iter().filter(|b| offered(Some(&b.name))) {
                if matches(&format!("{} {}", b.name, b.implicits.join(" ")), search)
                    && base_entry(ui, class, b, base.as_deref() == Some(&b.name))
                {
                    chosen = Some(Some(b.name.clone()));
                }
            }
            if let Some(b) = chosen {
                *base = b;
                ui.close();
            }
        });
    if list.inner.is_none() {
        search.clear();
    }
}

/// A base in the list. Returns whether it was clicked.
fn base_entry(ui: &mut Ui, class: &ItemClass, b: &BaseItem, selected: bool) -> bool {
    // A few names are very long, because they hold the implicits.
    let short: String = b.name.chars().take(60).collect();
    let cut = short.len() < b.name.len();
    let mut label = RichText::new(if cut { short + "..." } else { short });
    if b.unsupported.is_some() {
        label = label.color(style::LOW);
    }
    ui.horizontal(|ui| {
        let r = ui.selectable_label(selected, label);
        muted(ui, base_notes(class, b).join(", "));
        let r = if b.implicits.is_empty() {
            r
        } else {
            r.on_hover_text(format!("{}\n{}", b.name, b.implicits.join("\n")))
        };
        r.clicked()
    })
    .inner
}

/// The same as `facts` in a few words, with the level.
fn base_notes(class: &ItemClass, b: &BaseItem) -> Vec<String> {
    let mut notes = vec![tr!("target.base_level", level = b.level)];
    if b.max_quality != NORMAL_QUALITY {
        notes.push(tr!("target.base_quality", percent = b.max_quality));
    }
    if b.max_affixes() != class.normal_affixes() {
        let [prefixes, suffixes] = b.max_affixes();
        notes.push(tr!(
            "target.base_affixes",
            prefixes = prefixes,
            suffixes = suffixes
        ));
    }
    if b.rare_only {
        notes.push(tr!("target.base_rare_only").into());
    }
    if b.unsupported.is_some() {
        notes.push(tr!("target.base_not_supported").into());
    }
    notes
}

/// Search field at the top of an open list, always ready for typing.
fn search_field(ui: &mut Ui, search: &mut String, hint: &str) {
    let r = ui.add(
        egui::TextEdit::singleline(search)
            .hint_text(hint)
            .desired_width(320.0),
    );
    if !r.has_focus() {
        r.request_focus();
    }
}

/// Does the text contain every word of the search?
fn matches(text: &str, search: &str) -> bool {
    let (text, search) = (text.to_lowercase(), search.to_lowercase());
    search.split_whitespace().all(|w| text.contains(w))
}
