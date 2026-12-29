//! General setup: from a target item and the allowed methods to a solved model.
//!
//! This replaces the hand-written setups of the samples (`src/bin/crossbow.rs`, `boots_str.rs`):
//! essences, bones, Forgemarks and the shortcuts that keep the model small are chosen from the
//! modifier database.

mod build;
mod check;
mod first_policy;
mod game_data;
mod key;
mod offers;
mod older;
mod recipes;
mod solve;
mod special_mods;
mod targets;
mod texts;
mod transform;

pub use build::Tuning;
pub use game_data::{
    Bloodvial, EssenceMod, GameData, ItemClass, is_alloy, sockets, takes_catalysts,
};
pub use key::{BEST_TIER_RULE, SETS_RULE, SIDE_RULE, SIMILAR_RULE, SOLVER_VERSION, fingerprint};
pub use offers::{FORGEMARK_MAX_ILVL, NORMAL_QUALITY, catalyst_count, catalyst_factor};
pub use recipes::{
    BASE_ITEM, BUY_MAGIC, BUY_RARE, CLEAR_FORESIGHT, Consumed, LICH_OMENS, LOCK, MAGIC_BASE_ITEM,
    RARE_BASE_ITEM, Recipe, base_item,
};
pub use solve::{Solved, solve, solve_with};
pub use texts::{group_label, label_with_side};
pub use transform::{ALDUR_RUNES, ELEMENTS, FLUXES, SUFFIX_RUNE_ITEM};

use crate::moddata::BaseItem;
use crate::model::Rarity;
use crate::rising::Rising;
use serde::{Deserialize, Serialize};

/// A mod that counts for a target line, at a modifier level of at least `min_level`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wanted {
    /// Name of the group. Saved solutions call it "family".
    #[serde(rename = "family")]
    pub group: String,
    pub min_level: u32,
}

/// "At least `count` of these mods". All are prefixes or all are suffixes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub count: usize,
    pub mods: Vec<Wanted>,
}

/// Which crafting methods the solver may use, on top of the basic currencies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Methods {
    pub essences: bool,
    /// Bones with their omens, and Essence of the Abyss.
    pub desecration: bool,
    pub forgemarks: bool,
    pub fracturing: bool,
    /// Astrid's Creativity: a second crafted mod.
    pub rune: bool,
    /// Fluxes: turn an elemental resistance into another one or into chaos resistance.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fluxes: bool,
    /// The runes of Aldur as the last step on a weapon: they transform its elemental mods.
    #[serde(default, skip_serializing_if = "is_false")]
    pub aldur: bool,
    /// Serle's Triumph, room for one more suffix. Always allowed if the target needs it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub extra_suffix: bool,
    /// Catalysts with the Omen of Catalysing Exaltation; only for rings and amulets.
    #[serde(default, skip_serializing_if = "is_false")]
    pub catalysts: bool,
    /// Hinekora's Lock.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lock: bool,
}

/// Leaves these methods out of the cache key where it has no effect, so that solutions from before
/// it existed stay valid.
fn is_false(x: &bool) -> bool {
    !x
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Detail {
    /// Unwanted mods are only counted per side.
    Fast,
    /// Unwanted prefixes are told apart, and a desecration-only mod blocks its whole family.
    Fine,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub class: String,
    pub ilvl: u32,
    /// Name of the base item; None = any ordinary one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Price of a fresh base in Exalted Orbs: a Normal one, or a Rare one if there are no others.
    pub base_price: f64,
    /// How that price rises with every base bought; None = it doesn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rising: Option<Rising>,
    pub lines: Vec<Line>,
    /// Prefixes and suffixes that the finished item must still have room for, at least.
    #[serde(default, skip_serializing_if = "nothing_open")]
    pub open: [usize; 2],
    pub methods: Methods,
    pub detail: Detail,
}

/// Leaves `Problem::open` out, so that older saved targets keep their keys.
fn nothing_open(open: &[usize; 2]) -> bool {
    *open == [0; 2]
}

impl Problem {
    fn wanted(&self, group: &str) -> bool {
        let mut mods = self.lines.iter().flat_map(|l| &l.mods);
        mods.any(|w| w.group == group)
    }

    /// Maximum quality of the base item, in percent.
    pub fn max_quality(&self, class: &ItemClass) -> Result<u32, String> {
        let base = self.base_item(class)?;
        Ok(base.map_or(NORMAL_QUALITY, |b| b.max_quality))
    }

    /// Prefixes and suffixes a Rare item has room for.
    pub fn max_affixes(&self, class: &ItemClass) -> Result<[usize; 2], String> {
        let base = self.base_item(class)?;
        Ok(base.map_or(class.normal_affixes(), BaseItem::max_affixes))
    }

    /// How the base is found at best. Some can only be bought as a Rare item. The solver assumes that
    /// it then has 4 random mods, like after an Orb of Alchemy. Jewels are never Normal: a Magic one
    /// is assumed to have 1 random mod, like after an Orb of Transmutation.
    pub fn start_rarity(&self, class: &ItemClass) -> Result<Rarity, String> {
        Ok(if self.base_item(class)?.is_some_and(|b| b.rare_only) {
            Rarity::Rare
        } else if class.is_jewel() {
            Rarity::Magic
        } else {
            Rarity::Normal
        })
    }
}

/// The rarity of the base that a plan with these actions starts from.
pub fn start_rarity<'a>(actions: impl IntoIterator<Item = &'a str>) -> Rarity {
    let mut start = Rarity::Normal;
    for name in actions {
        match name {
            BUY_MAGIC => start = Rarity::Magic,
            BUY_RARE => start = Rarity::Rare,
            _ => {}
        }
    }
    start
}
