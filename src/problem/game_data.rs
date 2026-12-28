//! Item classes with everything the solver needs to know about them.

use super::special_mods::{
    add_bloodvials, add_essences, add_exclusives, add_rune_mods, add_transformed,
};
use super::transform::Changes;
use crate::data::{Exclusive, Group, ModPool, ModRow, Prices, Source, exclusives_from_rows};
use crate::moddata::{BaseItem, CatalystInfo, ClassInfo, ModData};
use crate::model::{Conversion, JEWEL_AFFIXES, NORMAL_AFFIXES};
use crate::prices::PriceSet;
use std::path::Path;

/// An essence or alloy that adds a fixed mod, or a liquid emotion for jewels.
#[derive(Clone, Debug)]
pub struct EssenceMod {
    pub currency: String,
    /// Perfect and Corrupted Essences and liquid emotions: used on a Rare, replace a mod.
    pub perfect: bool,
    pub group: usize,
    pub tier: usize,
}

/// Currency that puts a Bloodmark in place of a suffix.
#[derive(Clone, Debug)]
pub struct Bloodvial {
    pub name: String,
    /// Groups of the bloodforged mods it can give.
    pub groups: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct ItemClass {
    pub id: String,
    pub name: String,
    /// Normal groups first, then one group per special mod (desecration-only, essence-only or
    /// bloodforged).
    pub pool: ModPool,
    pub exclusives: Vec<Exclusive>,
    /// Group of each of the `exclusives`.
    pub exclusive_groups: Vec<usize>,
    pub essences: Vec<EssenceMod>,
    /// To group the classes, e.g. "Boots".
    pub category: String,
    /// Preserved and Ancient bone. Empty if there is none for the class.
    pub bones: Vec<String>,
    /// Forgemark material: basic, Greater, Perfect. Empty if there is none for the class.
    pub forgemarks: Vec<String>,
    /// Empty if there is none for the class, or if no modifiers are known.
    pub bloodvials: Vec<Bloodvial>,
    /// The runes that add the mods of `Source::Rune`.
    pub pool_runes: Vec<String>,
    /// What a flux or a rune of Aldur for each of the `ELEMENTS` makes of the mods, for each pair of
    /// groups.
    pub conversions: [Vec<Conversion>; 4],
    /// For each group: which of the `ELEMENTS` change at least one of its tiers.
    pub changed_by: Vec<[bool; 4]>,
    /// Empty for everything but rings and amulets.
    pub catalysts: Vec<CatalystInfo>,
    /// Enchantments that a Vaal Orb can add: modifier level and text.
    pub corruptions: Vec<(u32, String)>,
    /// The base items the player can choose from.
    pub bases: Vec<BaseItem>,
    /// Changes when any mod data of the class changes.
    pub fingerprint: u64,
}

#[derive(Clone)]
pub struct GameData {
    pub classes: Vec<ItemClass>,
    pub prices: Prices,
    /// Where the prices come from, for display.
    pub price_label: String,
}

impl GameData {
    /// Every class of the modifier database that the solver offers.
    pub fn load(db: &Path, prices: &PriceSet) -> Result<GameData, String> {
        let db = ModData::open(db)?;
        let equivalents = db.equivalents()?;
        let classes = db
            .solver_classes()?
            .into_iter()
            .map(|c| {
                let rows = db.rows(&c.id)?;
                let mut class = ItemClass::from_rows(c, &rows, &equivalents)?;
                class.bases = db.bases(&class.id)?;
                if takes_catalysts(&class.id) {
                    class.catalysts = db.catalysts()?;
                }
                Ok(class)
            })
            .collect::<Result<_, String>>()?;
        Ok(GameData {
            classes,
            prices: prices.prices.clone(),
            price_label: prices.label(),
        })
    }

    pub fn with_prices(&self, prices: Prices, label: String) -> GameData {
        GameData {
            classes: self.classes.clone(),
            prices,
            price_label: label,
        }
    }

    pub fn class(&self, id: &str) -> Result<&ItemClass, String> {
        self.classes
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("unknown item class '{id}'"))
    }
}

impl ItemClass {
    /// `equivalents`: see `ModData::equivalents`.
    pub fn from_rows(
        info: ClassInfo,
        rows: &[ModRow],
        equivalents: &[[String; 4]],
    ) -> Result<Self, String> {
        let ClassInfo {
            id,
            name,
            category,
            bones,
            forgemarks,
            fingerprint,
        } = info;
        let pool = if category == JEWELS {
            ModPool::without_tiers(rows)
        } else {
            ModPool::from_rows(rows)
        };
        let mut pool = pool.map_err(|e| format!("{id}: {e}"))?;
        let normal = pool.groups.len();
        let exclusives = exclusives_from_rows(rows).map_err(|e| format!("{id}: {e}"))?;
        let exclusive_groups = add_exclusives(&mut pool, &exclusives);
        let mut essences = add_essences(&mut pool, normal, rows, false)?;
        let pool_runes = add_rune_mods(&mut pool, rows)?;
        let changes = Changes::new(equivalents);
        if category.ends_with("Weapons") {
            add_transformed(&mut pool, normal, &changes);
        }
        let conversions = [0, 1, 2, 3].map(|e| changes.conversions(&pool, e));
        let bloodvials = add_bloodvials(&mut pool, rows)?;
        // Last, so that the groups before them keep their numbers in saved crafts.
        essences.extend(add_essences(&mut pool, normal, rows, true)?);
        let changed =
            |g: &Group, e: usize| g.tiers.iter().any(|t| changes.after(&t.stat, e).is_some());
        let changed_by = (pool.groups.iter()).map(|g| [0, 1, 2, 3].map(|e| changed(g, e)));
        let changed_by = changed_by.collect();
        Ok(ItemClass {
            id,
            name,
            pool,
            exclusives,
            exclusive_groups,
            essences,
            category,
            bones,
            forgemarks,
            bloodvials,
            pool_runes,
            conversions,
            changed_by,
            catalysts: Vec::new(),
            corruptions: rows
                .iter()
                .filter(|r| r.section == "corrupted")
                .map(|r| (r.level, r.stat.clone()))
                .collect(),
            bases: Vec::new(),
            fingerprint,
        })
    }

    /// Jewels follow a few rules of their own: `03_systems.md`, "Jewels".
    pub fn is_jewel(&self) -> bool {
        self.category == JEWELS
    }

    /// Prefixes and suffixes a Rare item has room for, unless its base changes that.
    pub fn normal_affixes(&self) -> [usize; 2] {
        if self.is_jewel() {
            JEWEL_AFFIXES
        } else {
            NORMAL_AFFIXES
        }
    }

    /// The other mod that a liquid emotion can give: Potent Liquid Ferocity and Contempt have a
    /// prefix and a suffix.
    pub(super) fn other_mod(&self, e: &EssenceMod) -> Option<&EssenceMod> {
        let other = |x: &&EssenceMod| x.currency == e.currency && x.group != e.group;
        self.essences.iter().find(other).filter(|_| self.is_jewel())
    }

    /// Tiers that can roll at this item level, best first, as (index, number: T1, T2, ...). T1 is
    /// the best tier of the group, whether or not the item level allows it.
    pub fn tiers(&self, group: usize, ilvl: u32) -> Vec<(usize, usize)> {
        let t = &self.pool.groups[group].tiers;
        (0..t.len())
            .rev()
            .filter(|&i| t[i].level <= ilvl)
            .map(|i| (i, t.len() - i))
            .collect()
    }

    /// The Bloodvials that can give the mod of a group.
    pub fn bloodvials_for(&self, group: usize) -> impl Iterator<Item = &Bloodvial> {
        self.bloodvials
            .iter()
            .filter(move |v| v.groups.contains(&group))
    }

    /// The essence that alone gives the mod of a group, for `Source::Essence`.
    pub fn only_essence(&self, group: usize) -> Option<&EssenceMod> {
        self.essences
            .iter()
            .find(|e| e.group == group && self.pool.groups[group].source == Source::Essence)
    }
}

/// Alloys work like Perfect Essences.
pub fn is_alloy(currency: &str) -> bool {
    currency.ends_with(" Alloy")
}

/// Category of the jewels.
const JEWELS: &str = "Jewels";

/// Rings, amulets and the body armour that rolls ring mods.
pub fn takes_catalysts(class: &str) -> bool {
    ["amulet", "ring", "grasping_mail"].contains(&class)
}

/// Augment sockets of a class without special bases. Runes that change crafting can't be removed
/// or replaced, so each needs one.
pub fn sockets(category: &str, class: &str) -> usize {
    match category {
        _ if class == "quiver" => 0,
        "Jewellery" | JEWELS => 0,
        "Two-Handed Weapons" | "Body Armours" => 2,
        _ => 1,
    }
}
