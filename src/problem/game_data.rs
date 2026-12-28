//! Item classes with everything the solver needs to know about them.

use super::texts::{numbers, plain, without_numbers};
use super::transform::Changes;
use super::transform::TRANSFORMED;
use crate::data::{
    Exclusive, Group, ModPool, ModRow, Prices, Source, Tier, UNKNOWN_WEIGHT, exclusives_from_rows,
};
use crate::moddata::{BaseItem, CatalystInfo, ClassInfo, ModData};
use crate::model::{Conversion, EXCLUSIVE_LEVEL, JEWEL_AFFIXES, NORMAL_AFFIXES};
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
        // A special mod becomes a group that no random draw can give.
        let mut add_special =
            |name: String, families: Vec<String>, source, side, level, stat: &str| {
                pool.groups.push(Group {
                    tiers: vec![Tier {
                        level,
                        weight: 0.0,
                        name: String::new(),
                        stat: stat.to_string(),
                        tags: Vec::new(),
                    }],
                    name,
                    families,
                    source,
                    side,
                    max_quality: 0,
                    more_affixes: [0, 0],
                });
                pool.groups.len() - 1
            };
        let exclusive_groups: Vec<usize> = exclusives
            .iter()
            .map(|e| {
                add_special(
                    format!("Desecrated: {}", e.stat),
                    e.families.clone(),
                    Source::Desecration(e.lich),
                    e.side,
                    EXCLUSIVE_LEVEL,
                    &e.stat,
                )
            })
            .collect();
        let mut essences = add_essences(&mut pool, normal, rows, false)?;
        // Mods that a rune like Thrud's Might adds to the pool.
        let mut pool_runes: Vec<String> = Vec::new();
        for r in rows.iter().filter(|r| r.section == "rune") {
            let known = pool_runes.iter().position(|x| *x == r.name);
            let rune = known.unwrap_or_else(|| {
                pool_runes.push(r.name.clone());
                pool_runes.len() - 1
            });
            let name = format!("{}: {}", r.name, without_numbers(&r.stat));
            let side = r.side()?;
            let group = pool.group_index(&name).unwrap_or_else(|_| {
                pool.groups.push(Group {
                    tiers: vec![],
                    name,
                    families: r.families(),
                    source: Source::Rune(rune),
                    side,
                    max_quality: 0,
                    more_affixes: [0, 0],
                });
                pool.groups.len() - 1
            });
            pool.groups[group].tiers.push(Tier {
                level: r.level,
                weight: if r.weight <= 1.0 {
                    UNKNOWN_WEIGHT
                } else {
                    r.weight
                },
                name: String::new(),
                stat: r.stat.clone(),
                tags: r.tags.clone(),
            });
            pool.groups[group].tiers.sort_by_key(|t| t.level);
        }
        // Chaos mods that only Betrayal of Aldur makes, one per kind of elemental mod.
        let changes = Changes::new(equivalents);
        if category.ends_with("Weapons") {
            for g in 0..normal {
                let tiers = &pool.groups[g].tiers;
                let stats = tiers.iter().map(|t| changes.after(&t.stat, 3));
                let Some(stats) = stats.collect::<Option<Vec<&str>>>() else {
                    continue;
                };
                let name = format!("{TRANSFORMED}{}", without_numbers(stats[0]));
                let has = |x: &Group| x.tiers.iter().any(|t| plain(&t.stat) == plain(stats[0]));
                let known = |x: &Group| x.name == name || x.source == Source::Normal && has(x);
                if pool.groups.iter().any(known) {
                    continue;
                }
                let mut new = pool.groups[g].clone();
                new.families = vec![name.clone()];
                new.name = name;
                new.source = Source::Transformed;
                for (t, stat) in new.tiers.iter_mut().zip(stats) {
                    t.weight = 0.0;
                    t.stat = stat.to_string();
                }
                pool.groups.push(new);
            }
        }
        let conversions = [0, 1, 2, 3].map(|e| changes.conversions(&pool, e));
        let mut bloodvials: Vec<Bloodvial> = Vec::new();
        for r in rows.iter().filter(|r| r.section == "bloodforged") {
            let name = format!("Bloodforged: {}", r.stat);
            let side = r.side()?;
            let group = pool.group_index(&name).unwrap_or_else(|_| {
                pool.groups.push(Group {
                    tiers: vec![Tier {
                        level: r.level,
                        weight: 0.0,
                        name: String::new(),
                        stat: r.stat.clone(),
                        tags: r.tags.clone(),
                    }],
                    name,
                    families: r.families(),
                    source: Source::Bloodforged,
                    side,
                    max_quality: 0,
                    more_affixes: [0, 0],
                });
                pool.groups.len() - 1
            });
            match bloodvials.iter_mut().find(|v| v.name == r.name) {
                Some(v) => v.groups.push(group),
                None => bloodvials.push(Bloodvial {
                    name: r.name.clone(),
                    groups: vec![group],
                }),
            }
        }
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

/// The mods of all essences and liquid emotions, or of all alloys. A mod that is not a tier of one of
/// the `normal` groups becomes a group of its own.
fn add_essences(
    pool: &mut ModPool,
    normal: usize,
    rows: &[ModRow],
    alloys: bool,
) -> Result<Vec<EssenceMod>, String> {
    let mut out: Vec<EssenceMod> = Vec::new();
    for r in rows
        .iter()
        .filter(|r| r.section == "essence" || r.section == "perfect_essence")
        .filter(|r| is_alloy(&r.name) == alloys)
    {
        // "Strength, Dexterity or Intelligence" gives a random one of three. The Mark is a step on
        // the way, not a mod to keep.
        if r.stat.contains(" or ") || r.family == "EssenceAbyss" {
            continue;
        }
        // The same stat can have another modifier level than when it rolls.
        let known = pool.groups[..normal]
            .iter()
            .position(|g| g.name == r.family);
        let tier_like = |g: usize| {
            let tiers = &pool.groups[g].tiers;
            let same = |t: &Tier| numbers(&t.stat) == numbers(&r.stat);
            tiers
                .iter()
                .position(|t| t.level == r.level && same(t))
                .or_else(|| {
                    let text = without_numbers(&r.stat);
                    tiers
                        .iter()
                        .position(|t| same(t) && without_numbers(&t.stat) == text)
                })
        };
        let (group, tier) = match known.and_then(|g| Some((g, tier_like(g)?))) {
            Some(x) => x,
            None => {
                let name = format!("{}: {}", r.name, r.stat);
                let side = r.side()?;
                let group = pool.group_index(&name).unwrap_or_else(|_| {
                    pool.groups.push(Group {
                        tiers: vec![Tier {
                            level: r.level,
                            weight: 0.0,
                            name: String::new(),
                            stat: r.stat.clone(),
                            tags: r.tags.clone(),
                        }],
                        name,
                        families: r.families(),
                        source: Source::Essence,
                        side,
                        max_quality: quality_bonus(&r.stat),
                        more_affixes: affix_bonus(&r.stat),
                    });
                    pool.groups.len() - 1
                });
                (group, 0)
            }
        };
        if !out.iter().any(|e| e.currency == r.name && e.group == group) {
            out.push(EssenceMod {
                currency: r.name.clone(),
                perfect: r.section == "perfect_essence",
                group,
                tier,
            });
        }
    }
    Ok(out)
}

/// Alloys work like Perfect Essences.
pub fn is_alloy(currency: &str) -> bool {
    currency.ends_with(" Alloy")
}

/// 20 for "+20% to Maximum Quality", 0 for all other mods.
fn quality_bonus(stat: &str) -> u32 {
    stat.strip_suffix("% to Maximum Quality")
        .and_then(|x| x.trim_start_matches('+').parse().ok())
        .unwrap_or(0)
}

/// Prefixes and suffixes for which a mod like "+1 Suffix Modifier allowed" makes room.
fn affix_bonus(stat: &str) -> [usize; 2] {
    ["Prefix", "Suffix"].map(|side| {
        stat.strip_suffix(&format!(" {side} Modifier allowed"))
            .and_then(|x| x.trim_start_matches('+').parse().ok())
            .unwrap_or(0)
    })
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
