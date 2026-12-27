//! Pictures of currencies and other items, from `data/assets`. The files are named after the items.

use crate::style;
use eframe::egui::{self, Atoms, IntoAtoms, Response, RichText, TextureHandle, Ui};
use poe_calc::data::Source;
use poe_calc::problem::{Consumed, ItemClass, LICH_OMENS};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Edge length next to a line of text.
pub const SMALL: f32 = style::LINE;

/// Every file is read when it is needed for the first time.
struct Icons {
    files: HashMap<String, PathBuf>,
    /// `None` if a file can't be read.
    loaded: Mutex<HashMap<String, Option<TextureHandle>>>,
}

/// Item name to file, for all folders in `dir`.
fn find(dir: &Path) -> HashMap<String, PathBuf> {
    let entries = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten();
    entries(dir)
        .flat_map(|folder| entries(&folder.path()))
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "webp"))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect()
}

fn read(path: &Path) -> Option<egui::ColorImage> {
    let picture = image::open(path).ok()?.into_rgba8();
    // Most have a wide empty border, which would make them tiny. Cut it off, but keep a square.
    let seen = picture.enumerate_pixels().filter(|(_, _, p)| p.0[3] > 40);
    let (min, max) = seen.fold(([u32::MAX; 2], [0; 2]), |(a, b), (x, y, _)| {
        ([a[0].min(x), a[1].min(y)], [b[0].max(x), b[1].max(y)])
    });
    let (w, h) = (
        (max[0] + 1).checked_sub(min[0])?,
        (max[1] + 1).checked_sub(min[1])?,
    );
    let edge = w.max(h);
    let mut square = image::RgbaImage::new(edge, edge);
    let part = image::imageops::crop_imm(&picture, min[0], min[1], w, h).to_image();
    let [x, y] = [(edge - w) / 2, (edge - h) / 2].map(i64::from);
    image::imageops::replace(&mut square, &part, x, y);
    let picture = square;
    let size = [picture.width() as usize, picture.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, &picture))
}

/// Without the folder, the app works without pictures.
pub fn setup(ctx: &egui::Context, dir: &Path) {
    let icons = Icons {
        files: find(dir),
        loaded: Mutex::default(),
    };
    ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, Arc::new(icons)));
}

fn texture(ctx: &egui::Context, name: &str) -> Option<TextureHandle> {
    let icons: Arc<Icons> = ctx.data(|d| d.get_temp(egui::Id::NULL))?;
    let mut loaded = icons.loaded.lock().unwrap();
    if let Some(t) = loaded.get(name) {
        return t.clone();
    }
    // The files are several times larger than shown, which looks rough without mipmaps.
    let options = egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
    let picture = icons.files.get(name).and_then(|p| read(p));
    let t = picture.map(|p| ctx.load_texture(name, p, options));
    loaded.insert(name.to_string(), t.clone());
    t
}

fn image(ctx: &egui::Context, name: &str, size: f32) -> Option<egui::Image<'static>> {
    let t = texture(ctx, name)?;
    let image = egui::Image::new(egui::load::SizedTexture::from_handle(&t));
    Some(image.fit_to_exact_size(egui::Vec2::splat(size)))
}

pub fn exists(ui: &Ui, name: &str) -> bool {
    texture(ui.ctx(), name).is_some()
}

/// The picture of an item, with its name as the tooltip. Nothing if there is none.
pub fn icon(ui: &mut Ui, name: &str, size: f32) -> Option<Response> {
    let image = image(ui.ctx(), name, size)?;
    Some(ui.add(image).on_hover_text(name))
}

/// Everything an action uses up.
pub fn items(ui: &mut Ui, items: &[Consumed], size: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for i in items {
            let tip = if i.count > 1 {
                format!("{} x {}", i.count, i.item)
            } else {
                i.item.clone()
            };
            if let Some(image) = image(ui.ctx(), &i.item, size) {
                ui.add(image).on_hover_text(tip);
            }
        }
    });
}

/// Text for a button, checkbox or list entry, with the picture of an item in front.
pub fn labelled(ui: &Ui, item: Option<&str>, text: impl IntoAtoms<'static>) -> Atoms<'static> {
    let mut atoms = text.into_atoms();
    if let Some(image) = item.and_then(|i| image(ui.ctx(), i, 18.0)) {
        atoms.push_left(image);
    }
    atoms
}

/// An amount of money with the picture of its currency instead of the word. `before` is a text in
/// front of it, e.g. "below ".
pub fn price(
    ui: &mut Ui,
    before: &str,
    ex: f64,
    divine: f64,
    look: impl Fn(RichText) -> RichText,
) -> Response {
    let (amount, currency) = style::amount(ex, divine);
    let text = look(RichText::new(format!("{before}{amount}")));
    let height: f32 = ui.fonts_mut(|f| text.font_height(f, ui.style()));
    let Some(image) = image(ui.ctx(), currency, height.max(18.0)) else {
        let whole = format!("{before}{}", style::money(ex, divine));
        return ui.label(look(RichText::new(whole)));
    };
    // A group of widgets doesn't move to the next line by itself.
    if ui.layout().main_wrap() {
        let mode = Some(egui::TextWrapMode::Extend);
        let label = egui::WidgetText::from(text.clone());
        let label = label.into_galley(ui, mode, f32::INFINITY, egui::TextStyle::Body);
        let width = label.size().x + 3.0 + height.max(18.0);
        if width > ui.available_size_before_wrap().x {
            ui.end_row();
        }
    }
    // The order stays the same in a layout that starts at the right.
    let from_right = ui.layout().prefer_right_to_left();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        if from_right {
            ui.add(image) | ui.label(text)
        } else {
            ui.label(text) | ui.add(image)
        }
    })
    .inner
}

/// The item that gives a mod which is not in the normal pool.
pub fn mod_item(class: &ItemClass, group: usize) -> Option<&str> {
    match class.pool.groups[group].source {
        Source::Normal => None,
        // The bones look alike, the omens show which Lich it is.
        Source::Desecration(Some(lich)) => Some(LICH_OMENS[lich]),
        // On jewels, the Liches make no difference.
        Source::Desecration(None) => class.bones.first().map(String::as_str),
        Source::Essence => class.only_essence(group).map(|e| e.currency.as_str()),
        Source::Bloodforged => class.bloodvials_for(group).next().map(|v| v.name.as_str()),
        Source::Rune(r) => class.pool_runes.get(r).map(String::as_str),
        Source::Transformed => Some("Betrayal of Aldur"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poe_calc::prices::PriceSet;
    use poe_calc::problem::GameData;

    fn data_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../data")
    }

    /// The app only knows the pictures by the names of the items.
    #[test]
    fn everything_the_solver_uses_has_a_picture() {
        let files = find(&data_dir().join("assets"));
        let prices = PriceSet::built_in();
        let named = prices.prices.iter().map(|p| p.0);
        for name in named.filter(|n| !n.starts_with("Base:")) {
            assert!(files.contains_key(name), "{name}");
        }
        let data = GameData::load(&data_dir().join("mods.sqlite"), &prices).unwrap();
        for class in &data.classes {
            let mods = (0..class.pool.groups.len()).filter_map(|g| mod_item(class, g));
            let materials = [&class.bones, &class.forgemarks, &class.pool_runes];
            let materials = materials.into_iter().flatten().map(String::as_str);
            let essences = class.essences.iter().map(|e| e.currency.as_str());
            let vials = class.bloodvials.iter().map(|v| v.name.as_str());
            let catalysts = class.catalysts.iter().map(|c| c.name.as_str());
            for item in mods
                .chain(materials)
                .chain(essences)
                .chain(vials)
                .chain(catalysts)
            {
                assert!(files.contains_key(item), "{}: {item}", class.id);
            }
        }
    }

    #[test]
    fn pictures_can_be_read() {
        let files = find(&data_dir().join("assets"));
        for name in ["Divine Orb", "Exalted Orb", "Orb of Annulment"] {
            assert!(read(&files[name]).is_some_and(|p| p.width() > 0), "{name}");
        }
    }
}
