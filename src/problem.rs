//! General setup: from a target item and the allowed methods to a solved model.
//!
//! This replaces the hand-written setups of the samples (`src/bin/crossbow.rs`, `boots_str.rs`):
//! essences, bones, Forgemarks and the shortcuts that keep the model small are chosen from the
//! modifier database.

use crate::data::{
    Exclusive, Group, ModPool, ModRow, Prices, Side, Source, Tier, UNKNOWN_WEIGHT,
    exclusives_from_rows,
};
use crate::lock::LockRule;
use crate::moddata::{BaseItem, CatalystInfo, ClassInfo, ModData};
use crate::model::{
    Action, Catalyst, Conversion, EXCLUSIVE_LEVEL, JEWEL_AFFIXES, LevelFilter, MARK_GRADES,
    Markable, Marks, Model, ModelOptions, NORMAL_AFFIXES, Op, POOL_RUNE, QUALITY_CAP, Rarity,
    Requirement, SUFFIX_RUNE, State, TargetMod,
};
use crate::prices::PriceSet;
use crate::rising::{Plans, Rising};
use crate::solve::{Back, Control, Cycle, Mdp, Policy, Progress};
use crate::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Goes into the cache key: increase it when a change to the model or solver changes results.
pub const SOLVER_VERSION: u32 = 2;

/// Highest item level on which the normal Forgemark material (Crimson Iron, Scarlet Hide, Vermilion
/// Gold) can be used. The Greater and Perfect ones have no limit.
pub const FORGEMARK_MAX_ILVL: u32 = 64;

// ----- game data -----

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

/// Text without its numbers: "+(41—45)% to Fire Resistance" gives "to Fire Resistance".
fn without_numbers(stat: &str) -> String {
    let text: String = stat
        .chars()
        .filter(|c| !(c.is_ascii_digit() || "()—–-+%.".contains(*c)))
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Only the numbers of a stat, e.g. "41 45".
fn numbers(stat: &str) -> String {
    let text: String = stat
        .chars()
        .map(|c| if c.is_ascii_digit() { c } else { ' ' })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The stat with X for every range: "+(41—45)% to Fire Resistance" gives "+X% to Fire Resistance".
fn with_x(stat: &str) -> String {
    let mut out = String::new();
    let mut rest = stat;
    while let Some((before, after)) = rest.split_once('(') {
        out += before;
        rest = match after.split_once(')') {
            Some((range, tail))
                if range
                    .chars()
                    .all(|c| c.is_ascii_digit() || "—–-.".contains(c)) =>
            {
                out.push('X');
                tail
            }
            _ => {
                out.push('(');
                after
            }
        };
    }
    out + rest
}

/// Readable name of a mod group, e.g. "Fire Resistance".
pub fn group_label(g: &Group) -> String {
    if g.source == Source::Transformed {
        return g.name[TRANSFORMED.len()..].to_string();
    }
    if g.source != Source::Normal {
        return with_x(&g.tiers[0].stat);
    }
    let parts: Vec<String> =
        without_numbers(&g.tiers.last().map_or(String::new(), |t| t.stat.clone()))
            .split(',')
            .map(|p| {
                p.trim()
                    .trim_start_matches("to ")
                    .replace("Adds to ", "Adds ")
            })
            .collect();
    parts.join(", ").replace(" ,", ",")
}

/// Does the group contain different mods (e.g. ignite, chill and shock duration)?
pub fn is_mixed_group(g: &Group) -> bool {
    g.tiers
        .iter()
        .any(|t| without_numbers(&t.stat) != without_numbers(&g.tiers[0].stat))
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
    fn other_mod(&self, e: &EssenceMod) -> Option<&EssenceMod> {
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

/// FNV-1a, stable across Rust versions.
pub fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Maximum quality of ordinary base items, in percent.
pub const NORMAL_QUALITY: u32 = 20;

/// Catalysts needed for this much quality on a Rare item. Each adds a random 1 to 5%, depending on the
/// item level: about 16 for 20% at high item levels (Ben).
pub fn catalyst_count(quality: u32) -> usize {
    (quality * 4).div_ceil(5) as usize
}

/// Factor on the weights of the enhanced mods when an Omen of Catalysing Exaltation uses up this
/// much quality (20% or more). 5 at 20% and 7.5 at 40% are confirmed; the line through them for
/// other values is a guess.
pub fn catalyst_factor(quality: u32) -> f64 {
    5.0 + 0.125 * (f64::from(quality) - 20.0)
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

/// The four fluxes and the group of the resistance they give.
pub const FLUXES: [(&str, &str); 4] = [
    ("Blazing Flux", "FireResistance"),
    ("Chilling Flux", "ColdResistance"),
    ("Crackling Flux", "LightningResistance"),
    ("Void Flux", "ChaosResistance"),
];

pub const ELEMENTS: [&str; 4] = ["Fire", "Cold", "Lightning", "Chaos"];
/// The runes that transform mods into those of each of the `ELEMENTS`.
pub const ALDUR_RUNES: [&str; 4] = [
    "Passion of Aldur",
    "Breath of Aldur",
    "Ire of Aldur",
    "Betrayal of Aldur",
];
/// Groups of the normal mods that a rune of Aldur can make.
const ELEMENTAL: [&str; 6] = [
    "FireDamage",
    "ColdDamage",
    "LightningDamage",
    "IgniteChanceIncrease",
    "FreezeDamageIncrease",
    "ShockChanceIncrease",
];
/// Start of the names of groups with `Source::Transformed`.
const TRANSFORMED: &str = "Transformed: ";
pub const SUFFIX_RUNE_ITEM: &str = "Serle's Triumph";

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

/// Looks up which mods are equivalent.
struct Changes<'a> {
    /// Fire, cold and lightning stats, with their line in the list.
    index: HashMap<String, Vec<(usize, usize)>>,
    rows: &'a [[String; 4]],
}

/// A stat without spaces and punctuation, to compare texts from different sources.
fn plain(stat: &str) -> String {
    let keep = stat
        .chars()
        .filter(|c| c.is_alphanumeric() || "%+".contains(*c));
    keep.collect::<String>().to_lowercase()
}

impl<'a> Changes<'a> {
    fn new(rows: &'a [[String; 4]]) -> Self {
        let mut index: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (i, row) in rows.iter().enumerate() {
            for (e, stat) in row[..3].iter().enumerate().filter(|x| !x.1.is_empty()) {
                index.entry(plain(stat)).or_default().push((i, e));
            }
        }
        Changes { index, rows }
    }

    /// The stat that a mod turns into; `None` if this element does not change it.
    fn after(&self, stat: &str, element: usize) -> Option<&'a str> {
        let found = self.index.get(&plain(stat))?;
        let new = found
            .iter()
            .find(|(i, e)| *e != element && !self.rows[*i][element].is_empty())?;
        Some(&self.rows[new.0][element])
    }

    /// All pairs of groups where every tier of one turns into a tier of the other.
    fn conversions(&self, pool: &ModPool, element: usize) -> Vec<Conversion> {
        let rank = |g: &Group| match g.source {
            Source::Normal => 0,
            Source::Transformed => 1,
            Source::Desecration(_) => 2,
            _ => 3,
        };
        let mut order: Vec<usize> = (0..pool.groups.len()).collect();
        order.retain(|&g| rank(&pool.groups[g]) < 3);
        order.sort_by_key(|&g| rank(&pool.groups[g]));
        let mut places: HashMap<String, (usize, usize)> = HashMap::new();
        for &g in &order {
            for (k, t) in pool.groups[g].tiers.iter().enumerate() {
                places.entry(plain(&t.stat)).or_insert((g, k));
            }
        }
        let convert = |&from: &usize| {
            let tiers = pool.groups[from].tiers.iter();
            let new = tiers.map(|t| places.get(&plain(self.after(&t.stat, element)?)).copied());
            let new = new.collect::<Option<Vec<_>>>()?;
            let to = new.first()?.0;
            new.iter().all(|x| x.0 == to).then(|| Conversion {
                from,
                to,
                tiers: new.iter().map(|x| x.1).collect(),
            })
        };
        order.iter().filter_map(convert).collect()
    }
}

// ----- the problem -----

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
    pub methods: Methods,
    pub detail: Detail,
}

/// Part of the key of solutions that only count similar mods. Older ones tell them apart.
pub const SIMILAR_RULE: &str = "similar mods are counted\n";
/// The same for `Tuning::split_by_side`.
pub const SIDE_RULE: &str = "catalysts split unwanted mods by side\n";
/// The same for `Detail::Fine` with `PREFIX_SETS`.
pub const SETS_RULE: &str = "sets of unwanted prefixes\n";
/// More sets change the cost by about 0.02%, and need many times the states.
const PREFIX_SETS: usize = 4;
/// With more combinations of mods than this (`Model::mod_kinds`), there are fewer sets.
const MAX_KINDS: usize = 3000;

/// Modelling choices that follow from the problem. Tests change them to repeat older results.
#[derive(Clone, Debug)]
pub struct Tuning {
    pub lump_prefix: bool,
    pub lump_suffix: bool,
    /// Every desecration-only mod blocks its family. Otherwise only those that block a target do.
    pub all_families: bool,
    /// Pick reveal options by expected cost instead of the fixed rule.
    pub refine_picks: bool,
    /// Only count similar mods of a line, although their weights differ, until there are at most this
    /// many combinations of wanted mods.
    pub max_kinds: Option<usize>,
    /// See `ModelOptions::split_by_side`.
    pub split_by_side: bool,
    /// See `ModelOptions::prefix_sets`.
    pub prefix_sets: Option<usize>,
    /// Leave out actions that cost more than giving up the item. The result is the same.
    pub skip_expensive: bool,
    /// Use only these essences.
    pub only_essences: Option<Vec<&'static str>>,
}

impl Problem {
    /// Same problem, same text: lines and mods in a fixed order.
    pub fn normalized(&self) -> Problem {
        let mut p = self.clone();
        p.methods.catalysts &= takes_catalysts(&self.class);
        let families = || self.lines.iter().flat_map(|l| &l.mods).map(|w| &w.group);
        p.methods.fluxes &= families().any(|f| FLUXES.iter().any(|x| x.1 == f));
        p.methods.aldur &=
            families().any(|f| f.starts_with(TRANSFORMED) || ELEMENTAL.iter().any(|e| f == e));
        let key = |w: &Wanted| (w.group.clone(), w.min_level);
        for l in &mut p.lines {
            l.mods.sort_by_key(key);
        }
        p.lines
            .sort_by_key(|l| (l.count, l.mods.iter().map(key).collect::<Vec<_>>()));
        p
    }

    /// The bases for which the solution is the same, `None` for any ordinary one. A base that
    /// crafts differently from what the solver assumes only counts if it is the chosen one.
    pub fn equal_bases(&self, data: &GameData) -> Result<Vec<Option<String>>, String> {
        let own = self.key(data)?;
        let bases = &data.class(&self.class)?.bases;
        let known = bases
            .iter()
            .filter(|b| b.unsupported.is_none() || self.base.as_ref() == Some(&b.name))
            .map(|b| Some(b.name.clone()));
        let same = |base: &Option<String>| {
            let p = Problem {
                base: base.clone(),
                ..self.clone()
            };
            p.key(data).is_ok_and(|k| k == own)
        };
        Ok(std::iter::once(None).chain(known).filter(same).collect())
    }

    /// Everything a solution depends on. Two problems with the same key have the same solution.
    pub fn key(&self, data: &GameData) -> Result<String, String> {
        let class = data.class(&self.class)?;
        let used = self.recipes(data)?;
        let mut prices: Vec<String> = used
            .iter()
            .flat_map(|r| r.items.iter().map(|i| format!("{}={}", i.item, i.price)))
            .collect();
        prices.sort();
        prices.dedup();
        // Of the base item only the affix limits and the rarity matter, and with catalysts the maximum quality.
        let quality = match self.max_quality(class)? {
            q if q != NORMAL_QUALITY && !self.catalysts(data, class).is_empty() => {
                format!("maximum quality {q}\n")
            }
            _ => String::new(),
        };
        let [prefixes, suffixes] = self.max_affixes(class)?;
        let affixes = if [prefixes, suffixes] != NORMAL_AFFIXES {
            format!("affixes {prefixes} {suffixes}\n")
        } else {
            String::new()
        };
        let start = match self.start_rarity(class)? {
            Rarity::Normal => "",
            Rarity::Magic => "Magic base\n",
            Rarity::Rare => "Rare base\n",
        };
        // Solutions from before this limit was known are out of date.
        let limit =
            if self.methods.forgemarks && class.forgemarks.len() > self.forgemarks(class).len() {
                "no normal Forgemarks\n"
            } else {
                ""
            };
        // Solutions from before these rules were known.
        let mut rules = String::new();
        let two_mods = |r: &Recipe| matches!(r.action.op, Op::Exalt { count: 2, .. });
        if used.iter().any(two_mods) {
            rules += "Greater Exaltation uses one orb\n";
        }
        if used
            .iter()
            .any(|r| matches!(&r.action.op, Op::Exalt { filter, .. } if filter.catalyst.is_some()))
        {
            rules += "16 catalysts per 20%\n";
        }
        if used
            .iter()
            .any(|r| matches!(r.action.op, Op::Forgemark { .. }))
        {
            rules += "crafting with Forgemarks on the item\n";
        }
        if self.methods.lock {
            rules += "Chaos shows one new mod\n";
        }
        if !self
            .target_setup(data, &self.tuning(class))?
            .similar
            .is_empty()
        {
            rules += SIMILAR_RULE;
        }
        if !self.catalysts(data, class).is_empty() {
            rules += SIDE_RULE;
        }
        if self.detail == Detail::Fine {
            rules += SETS_RULE;
        }
        // Older solutions only know what to do with a bought fractured item if they could make one.
        let fractured = if self.makes_fractured(class) {
            ""
        } else {
            "fractured starts\n"
        };
        // The fingerprint leaves these out, so that adding them kept all other solutions valid.
        let bloodmarks: String = self
            .bloodvials(class)
            .iter()
            .map(|v| {
                let mods = v.groups.iter().map(|&g| &class.pool.groups[g]);
                let mods: Vec<String> = mods
                    .map(|g| format!("{} {}", g.families.join("+"), g.name))
                    .collect();
                format!("{}: {}\n", v.name, mods.join("; "))
            })
            .collect();
        // The same goes for the mods of runes.
        let mut runes = String::new();
        let pool_runes = self.pool_runes(class);
        for g in &class.pool.groups {
            if !matches!(g.source, Source::Rune(r) if pool_runes.contains(&r)) {
                continue;
            }
            let tiers = g.tiers.iter().map(|t| format!("{} {}", t.level, t.weight));
            let tiers = tiers.collect::<Vec<_>>().join(", ");
            runes += &format!(
                "{} {:?} {}: {tiers}\n",
                g.families.join("+"),
                g.side,
                g.name
            );
        }
        // And for what turns into what.
        let normalized = self.normalized();
        if normalized.methods.fluxes || normalized.methods.aldur {
            let text = format!("{:?}", class.conversions);
            runes += &format!("conversions {:016x}\n", fingerprint(&text));
        }
        let mut problem = normalized;
        problem.base = None;
        let problem = serde_json::to_string(&problem).map_err(|e| e.to_string())?;
        Ok(format!(
            "solver {SOLVER_VERSION}\nmods {:016x}\n{problem}\n{quality}{affixes}{start}{limit}{rules}{fractured}{bloodmarks}{runes}{}",
            class.fingerprint,
            prices.join("\n")
        ))
    }

    /// Can the allowed methods lead to an item with any one mod fractured?
    fn makes_fractured(&self, class: &ItemClass) -> bool {
        self.methods.fracturing || self.methods.forgemarks && !class.forgemarks.is_empty()
    }

    /// Bloodvials that can give a wanted mod.
    fn bloodvials<'a>(&self, class: &'a ItemClass) -> Vec<&'a Bloodvial> {
        let wanted = |g: &usize| {
            let name = &class.pool.groups[*g].name;
            let mut mods = self.lines.iter().flat_map(|l| &l.mods);
            mods.any(|w| w.group == *name)
        };
        let vials = class.bloodvials.iter();
        vials.filter(|v| v.groups.iter().any(wanted)).collect()
    }

    /// The Forgemark material that works on this item level, with its minimum modifier level. The one
    /// for jewels has no known limit.
    pub fn forgemarks<'a>(&self, class: &'a ItemClass) -> Vec<(&'a str, u32)> {
        let all = class.forgemarks.iter().map(String::as_str).zip([0, 35, 50]);
        all.filter(|x| x.1 > 0 || class.is_jewel() || self.takes_normal_forgemarks())
            .collect()
    }

    /// Is the item level low enough for the normal Forgemark material?
    pub fn takes_normal_forgemarks(&self) -> bool {
        self.ilvl <= FORGEMARK_MAX_ILVL
    }

    /// Short file name for a key.
    pub fn file_stem(&self, key: &str) -> String {
        format!("{}_{:016x}", self.class, fingerprint(key))
    }

    /// Problems that make the target impossible or that the solver can't handle.
    pub fn check(&self, data: &GameData) -> Result<(), String> {
        let class = data.class(&self.class)?;
        if self.lines.is_empty() {
            return Err(tr!("error.no_lines").into());
        }
        self.max_quality(class)?;
        if !(self.base_price >= 0.0 && self.base_price.is_finite()) {
            return Err(tr!("error.base_price").into());
        }
        if let Some(r) = &self.rising {
            r.check(self.base_price)?;
        }
        let mut needed = [0; 2];
        let mut seen = Vec::new();
        for (l, most) in self.lines.iter().zip(self.most_per_line(class)) {
            if l.mods.is_empty() {
                return Err(tr!("error.empty_line").into());
            }
            if l.count == 0 || l.count > most.max(1) {
                return Err(tr!(
                    "error.line_count",
                    count = l.count,
                    mods = l.mods.len()
                ));
            }
            let first = class.pool.group_index(&l.mods[0].group)?;
            for w in &l.mods {
                let g = &class.pool.groups[class.pool.group_index(&w.group)?];
                if g.side != class.pool.groups[first].side {
                    return Err(tr!("error.mixed_sides").into());
                }
                if seen.contains(&&w.group) {
                    return Err(tr!("error.used_twice", mod = group_label(g)));
                }
                let priced = |e: &EssenceMod| data.prices.get(&e.currency).is_ok();
                let from_essence = g.source == Source::Essence || self.gives(class, w).any(priced);
                if self.needs_essence(class, w) && !from_essence {
                    return Err(tr!("error.needs_level", mod = group_label(g)));
                }
                match g.source {
                    Source::Desecration(_) if !self.methods.desecration => {
                        return Err(tr!("error.needs_desecration", mod = group_label(g)));
                    }
                    Source::Essence => {
                        let e = &class
                            .only_essence(class.pool.group_index(&w.group)?)
                            .ok_or("unknown essence")?
                            .currency;
                        if !self.methods.essences {
                            return Err(
                                tr!("error.needs_essences", item = e, mod = group_label(g)),
                            );
                        }
                        data.prices
                            .get(e)
                            .map_err(|_| tr!("error.no_price", item = e, mod = group_label(g)))?;
                    }
                    Source::Bloodforged => {
                        let group = class.pool.group_index(&w.group)?;
                        let mut vials = class.bloodvials_for(group);
                        if !vials.any(|v| data.prices.get(&v.name).is_ok()) {
                            return Err(tr!("error.no_price_bloodvial", mod = group_label(g)));
                        }
                    }
                    Source::Rune(r) => {
                        let rune = &class.pool_runes[r];
                        data.prices.get(rune).map_err(
                            |_| tr!("error.no_price_rune", rune = rune, mod = group_label(g)),
                        )?;
                    }
                    Source::Transformed if self.aldur(class)? != Some(3) => {
                        return Err(
                            tr!("error.needs_aldur", rune = ALDUR_RUNES[3], mod = group_label(g)),
                        );
                    }
                    _ => {}
                }
                seen.push(&w.group);
            }
            needed[class.pool.groups[first].side as usize] += l.count;
        }
        let max = self.max_affixes(class)?;
        let contempt = self.contempt(class)?;
        for (i, side) in ["prefixes", "suffixes"].into_iter().enumerate() {
            let more = i == 1 && sockets(&class.category, &class.id) > 0;
            let mut room = max[i] + usize::from(more);
            if needed[i] > room
                && let Some(e) = contempt
            {
                self.check_contempt(data, class, e, needed, i)?;
                room += 1;
            }
            if needed[i] > room {
                return Err(tr!(
                    "error.no_room",
                    needed = needed[i],
                    side = side,
                    room = room
                ));
            }
        }
        let sockets = sockets(&class.category, &class.id);
        if self.needed_runes(class)? > sockets {
            return Err(tr!(
                "error.runes",
                needed = self.needed_runes(class)?,
                sockets = sockets
            ));
        }
        if !self.can_exist(class, 6, 6, 6)? {
            return Err(tr!("error.family").into());
        }
        if !self.can_exist(class, 1, 6, 6)? {
            return Err(tr!("error.two_desecrated").into());
        }
        if !self.can_exist(class, 1, 6, 1)? {
            return Err(tr!("error.two_bloodforged").into());
        }
        if class.is_jewel() && !self.can_exist(class, 1, 1, 1)? {
            return Err(tr!("error.two_emotions").into());
        }
        if !self.can_exist(class, 1, 1, 1)? {
            if !self.can_exist(class, 1, 2, 1)? {
                return Err(tr!("error.three_essences").into());
            }
            if !self.methods.rune {
                return Err(tr!("error.two_essences").into());
            }
            if self.methods.essences
                && self.crafted_sources(class, &self.essences(data, &self.tuning(class))?)? != 2
            {
                return Err(tr!("error.too_many_essences").into());
            }
        }
        Ok(())
    }

    /// Wanted prefixes and suffixes.
    fn needed(&self, class: &ItemClass) -> Result<[usize; 2], String> {
        let mut needed = [0; 2];
        for l in self.lines.iter().filter(|l| !l.mods.is_empty()) {
            let group = class.pool.group_index(&l.mods[0].group)?;
            needed[class.pool.groups[group].side as usize] += l.count;
        }
        Ok(needed)
    }

    /// Potent Liquid Contempt, if the target needs more mods on a side than normally fit, or asks
    /// for one of its mods. Otherwise it is not offered, because it takes a slot itself.
    fn contempt<'a>(&self, class: &'a ItemClass) -> Result<Option<&'a EssenceMod>, String> {
        let group = |e: &EssenceMod| &class.pool.groups[e.group];
        let gives_room = |e: &&EssenceMod| group(e).more_affixes != [0, 0];
        let all: Vec<&EssenceMod> = class.essences.iter().filter(gives_room).collect();
        let (needed, max) = (self.needed(class)?, self.max_affixes(class)?);
        let offered = needed[0] > max[0]
            || needed[1] > max[1]
            || all.iter().any(|e| self.wanted(&group(e).name));
        Ok(all.first().copied().filter(|_| offered))
    }

    /// Can Potent Liquid Contempt make room for one more mod on the side `full`?
    fn check_contempt(
        &self,
        data: &GameData,
        class: &ItemClass,
        contempt: &EssenceMod,
        needed: [usize; 2],
        full: usize,
    ) -> Result<(), String> {
        let name = &contempt.currency;
        let sides = ["prefix", "suffix"];
        if !self.methods.essences || data.prices.get(name).is_err() {
            return Err(tr!(
                "error.contempt_missing",
                side = sides[full],
                name = name
            ));
        }
        let mods = std::iter::once(contempt).chain(class.other_mod(contempt));
        let mut groups = mods.map(|e| &class.pool.groups[e.group]);
        let g = groups
            .find(|g| g.more_affixes[full] > 0)
            .ok_or("no mod makes room on this side")?;
        let own = g.side as usize;
        let more = usize::from(!self.wanted(&g.name));
        if needed[own] + more > self.max_affixes(class)?[own] {
            return Err(tr!(
                "error.contempt_no_room",
                side = sides[full],
                name = name,
                own = sides[own]
            ));
        }
        if more > 0 && !self.can_exist(class, 1, 0, 1)? {
            return Err(tr!(
                "error.contempt_emotion",
                side = sides[full],
                name = name
            ));
        }
        Ok(())
    }

    /// Is there an item that meets all lines, with at most this many mods that only desecration
    /// and only essences and only Bloodmarks give, and no two of one family?
    fn can_exist(
        &self,
        class: &ItemClass,
        desecrated: usize,
        crafted: usize,
        bloodforged: usize,
    ) -> Result<bool, String> {
        // All mods in a row, each taken or not.
        fn go(
            lines: &[(usize, Vec<(&Group, bool)>)],
            taken: &mut Vec<Group>,
            left: [usize; 3],
        ) -> bool {
            let Some((&(count, ref mods), rest)) = lines.split_first() else {
                return true;
            };
            if count == 0 {
                return go(rest, taken, left);
            }
            if mods.len() < count {
                return false;
            }
            let ((g, from_essence), others) = (mods[0], mods[1..].to_vec());
            let uses = match g.source {
                Source::Normal if from_essence => [0, 1, 0],
                Source::Desecration(_) => [1, 0, 0],
                Source::Essence => [0, 1, 0],
                Source::Bloodforged => [0, 0, 1],
                Source::Normal | Source::Rune(_) => [0, 0, 0],
                Source::Transformed => [usize::MAX; 3],
            };
            let mut next = vec![(count, others.clone())];
            next.extend_from_slice(rest);
            if (0..3).all(|k| uses[k] <= left[k])
                && !taken.iter().any(|t| t.shares_family(&g.families))
            {
                next[0].0 = count - 1;
                taken.push(g.clone());
                let ok = go(&next, taken, [0, 1, 2].map(|k| left[k] - uses[k]));
                taken.pop();
                if ok {
                    return true;
                }
                next[0].0 = count;
            }
            go(&next, taken, left)
        }
        let group = |w: &Wanted| {
            let g = &class.pool.groups[class.pool.group_index(&w.group)?];
            Ok((g, self.needs_essence(class, w)))
        };
        let lines = self
            .with_equivalents(class)?
            .iter()
            .map(|l| {
                Ok((
                    l.count,
                    l.mods
                        .iter()
                        .map(group)
                        .collect::<Result<Vec<_>, String>>()?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(go(
            &lines,
            &mut Vec::new(),
            [desecrated, crafted, bloodforged],
        ))
    }

    /// How the rune of Aldur for this element makes mods of `group`.
    fn equivalents<'a>(
        &self,
        class: &'a ItemClass,
        group: usize,
        element: usize,
    ) -> impl Iterator<Item = &'a Conversion> {
        let normal = |c: &&Conversion| class.pool.groups[c.from].source == Source::Normal;
        let mut all = class.conversions[element].iter().filter(normal);
        std::iter::from_fn(move || all.find(|c| c.to == group))
    }

    /// The rune of Aldur to offer as the last step, as an index into `ELEMENTS`: the first that turns
    /// other mods into a wanted one, and leaves enough mods for every line.
    fn aldur(&self, class: &ItemClass) -> Result<Option<usize>, String> {
        let other_runes = self.pool_runes(class).len() + usize::from(self.needs_suffix(class)?);
        if !self.methods.aldur
            || !class.category.ends_with("Weapons")
            || other_runes >= sockets(&class.category, &class.id)
        {
            return Ok(None);
        }
        // Cheapest first.
        for e in [2, 1, 0, 3] {
            let mut gains = false;
            let mut enough = true;
            for l in &self.lines {
                let mut left = 0;
                for w in &l.mods {
                    let group = class.pool.group_index(&w.group)?;
                    let new = |c: &&Conversion| !self.wanted(&class.pool.groups[c.from].name);
                    let new = self.equivalents(class, group, e).filter(new).count();
                    let stays = class.pool.groups[group].source != Source::Transformed
                        && !class.changed_by[group][e];
                    gains |= new > 0;
                    left += new + usize::from(stays);
                }
                enough &= left >= l.count;
            }
            if gains && enough {
                return Ok(Some(e));
            }
        }
        Ok(None)
    }

    /// The rune of Aldur that is offered.
    pub fn aldur_rune(&self, class: &ItemClass) -> Option<&'static str> {
        Some(ALDUR_RUNES[self.aldur(class).ok()??])
    }

    /// Per line, how many of its mods one item can have at most. A rune of Aldur can make several of
    /// the same kind.
    pub fn most_per_line(&self, class: &ItemClass) -> Vec<usize> {
        let lines = self.with_equivalents(class);
        let real = |w: &&Wanted| !w.group.starts_with(TRANSFORMED);
        let count = |l: &Line| l.mods.iter().filter(real).count();
        lines.unwrap_or_default().iter().map(count).collect()
    }

    fn wanted(&self, group: &str) -> bool {
        let mut mods = self.lines.iter().flat_map(|l| &l.mods);
        mods.any(|w| w.group == group)
    }

    /// The runes like Thrud's Might whose mods are wanted, as indices into `ItemClass::pool_runes`.
    fn pool_runes(&self, class: &ItemClass) -> Vec<usize> {
        let groups = class.pool.groups.iter().filter(|g| self.wanted(&g.name));
        let runes = groups.filter_map(|g| match g.source {
            Source::Rune(r) => Some(r),
            _ => None,
        });
        let mut runes: Vec<usize> = runes.collect();
        runes.sort_unstable();
        runes.dedup();
        runes
    }

    /// Does the target need more suffixes than the base has room for?
    fn needs_suffix(&self, class: &ItemClass) -> Result<bool, String> {
        let sockets = sockets(&class.category, &class.id);
        Ok(sockets > 0 && self.needed(class)?[1] > self.max_affixes(class)?[1])
    }

    /// Is Serle's Triumph offered?
    fn suffix_rune(&self, class: &ItemClass) -> Result<bool, String> {
        let sockets = sockets(&class.category, &class.id);
        Ok(self.needs_suffix(class)?
            || self.methods.extra_suffix && self.needed_runes(class)? < sockets)
    }

    /// Runes without which the target is impossible.
    fn needed_runes(&self, class: &ItemClass) -> Result<usize, String> {
        let mut transformed = false;
        for l in &self.lines {
            transformed |=
                l.count > l.mods.len() || (l.mods.iter()).any(|w| w.group.starts_with(TRANSFORMED));
        }
        Ok(self.pool_runes(class).len()
            + usize::from(self.needs_suffix(class)?)
            + usize::from(transformed)
            + usize::from(self.methods.rune && !self.can_exist(class, 1, 1, 1)?))
    }

    /// The lines, each with the mods that a rune of Aldur turns into a wanted one as alternatives.
    /// Those come after the mods of the line.
    fn with_equivalents(&self, class: &ItemClass) -> Result<Vec<Line>, String> {
        let mut lines = self.lines.clone();
        let Some(element) = self.aldur(class)? else {
            return Ok(lines);
        };
        let mut used: Vec<usize> = Vec::new();
        for l in &mut lines {
            for w in l.mods.clone() {
                let group = class.pool.group_index(&w.group)?;
                let tiers = &class.pool.groups[group].tiers;
                for c in self.equivalents(class, group, element) {
                    let good = |k: &usize| tiers[*k].level >= w.min_level;
                    let Some(tier) = c.tiers.iter().position(|k| good(k)) else {
                        continue;
                    };
                    let x = &class.pool.groups[c.from];
                    if !used.contains(&c.from) && !self.wanted(&x.name) {
                        used.push(c.from);
                        l.mods.push(Wanted {
                            group: x.name.clone(),
                            min_level: x.tiers[tier].level,
                        });
                    }
                }
            }
        }
        Ok(lines)
    }

    /// Fluxes worth offering, each with what it does: those that can turn a resistance into a wanted
    /// one of another line.
    fn fluxes(
        &self,
        data: &GameData,
        class: &ItemClass,
    ) -> Result<Vec<(&'static str, Vec<Conversion>)>, String> {
        let mut out = Vec::new();
        if !self.methods.fluxes {
            return Ok(out);
        }
        for (e, (flux, family)) in FLUXES.into_iter().enumerate() {
            let line = |f: &str| {
                let has = |l: &Line| l.mods.iter().any(|w| w.group == f);
                self.lines.iter().position(has)
            };
            let Some(own) = line(family) else { continue };
            // Resistances that only desecration gives count too.
            let usable = |c: &&Conversion| {
                class.pool.groups[c.to].name == family
                    && (self.methods.desecration
                        || class.pool.groups[c.from].source == Source::Normal)
            };
            let conversions: Vec<Conversion> = class.conversions[e]
                .iter()
                .filter(usable)
                .cloned()
                .collect();
            // Within a line, all of its resistances are equally welcome.
            let useful = |c: &Conversion| line(&class.pool.groups[c.from].name) != Some(own);
            if data.prices.get(flux).is_ok() && conversions.iter().any(useful) {
                out.push((flux, conversions));
            }
        }
        Ok(out)
    }

    /// Unwanted resistances that a flux can use, from the lowest tier that gives a wanted one.
    fn flux_helpers(&self, class: &ItemClass, fluxes: &[(&str, Vec<Conversion>)]) -> Vec<Wanted> {
        let mut out: Vec<Wanted> = Vec::new();
        for c in fluxes.iter().flat_map(|f| &f.1) {
            let [from, to] = [c.from, c.to].map(|g| &class.pool.groups[g]);
            let mut mods = self.lines.iter().flat_map(|l| &l.mods);
            let min = mods.find(|w| w.group == to.name).map_or(0, |w| w.min_level);
            let good = |t: &usize| to.tiers[c.tiers[*t]].level >= min;
            let level = (0..from.tiers.len())
                .find(good)
                .map(|t| from.tiers[t].level);
            let min_level = level.unwrap_or(u32::MAX);
            match out.iter_mut().find(|w| w.group == from.name) {
                Some(w) => w.min_level = w.min_level.min(min_level),
                None if self.wanted(&from.name) => {}
                None => out.push(Wanted {
                    group: from.name.clone(),
                    min_level,
                }),
            }
        }
        out
    }

    /// Different crafted mods one item could get from these essences: at most one from those for
    /// Magic items, and one per family from the others.
    fn crafted_sources(&self, class: &ItemClass, essences: &[EssenceMod]) -> Result<usize, String> {
        let mut families: Vec<&Group> = Vec::new();
        for g in essences
            .iter()
            .filter(|e| e.perfect)
            .map(|e| &class.pool.groups[e.group])
        {
            if !families.iter().any(|f| f.shares_family(&g.families)) {
                families.push(g);
            }
        }
        Ok(usize::from(essences.iter().any(|e| !e.perfect)) + families.len())
    }

    /// The allowed essences that give a wanted mod at a good tier.
    fn gives<'a>(
        &'a self,
        class: &'a ItemClass,
        w: &'a Wanted,
    ) -> impl Iterator<Item = &'a EssenceMod> {
        // Normal essences are only for Magic items.
        let magic = self.start_rarity(class).is_ok_and(|r| r != Rarity::Rare);
        class.essences.iter().filter(move |e| {
            let g = &class.pool.groups[e.group];
            self.methods.essences
                && g.name == w.group
                && g.tiers[e.tier].level >= w.min_level
                && (e.perfect || magic)
        })
    }

    /// Is the mod too good to roll at this item level, or can it never roll? An essence gives its mod
    /// at any item level.
    fn needs_essence(&self, class: &ItemClass, w: &Wanted) -> bool {
        class.pool.groups.iter().any(|g| {
            g.name == w.group
                && (g.source == Source::Essence || !g.has_tier(w.min_level, self.ilvl))
        })
    }

    /// Lowest item level on which every wanted mod can have its lowest accepted tier.
    pub fn min_ilvl(&self, class: &ItemClass) -> u32 {
        let lowest = |w: &Wanted| {
            if self.gives(class, w).next().is_some() {
                return None;
            }
            let g = class.pool.groups.iter().find(|g| g.name == w.group)?;
            g.tiers.iter().map(|t| t.level).find(|&l| l >= w.min_level)
        };
        self.lines
            .iter()
            .flat_map(|l| &l.mods)
            .filter_map(lowest)
            .max()
            .unwrap_or(1)
    }

    pub fn tuning(&self, class: &ItemClass) -> Tuning {
        // With one or two unwanted families on a side, counting them together saves nothing.
        let lines = self.with_equivalents(class).unwrap_or_default();
        let unwanted = |side: Side| {
            let wanted = |g: &Group| {
                lines
                    .iter()
                    .any(|l| l.mods.iter().any(|w| w.group == g.name))
            };
            class
                .pool
                .groups
                .iter()
                .filter(|g| g.side == side && g.source == Source::Normal && !wanted(g))
                .count()
        };
        Tuning {
            lump_prefix: self.detail == Detail::Fast && unwanted(Side::Prefix) > 2,
            lump_suffix: unwanted(Side::Suffix) > 2,
            // It changes the cost by about 0.001%.
            all_families: false,
            max_kinds: Some(match self.detail {
                Detail::Fast => 400,
                Detail::Fine => 3000,
            }),
            split_by_side: true,
            prefix_sets: Some(PREFIX_SETS),
            skip_expensive: true,
            refine_picks: true,
            only_essences: None,
        }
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

    /// The base item; `None` for any ordinary one.
    fn base_item<'a>(&self, class: &'a ItemClass) -> Result<Option<&'a BaseItem>, String> {
        let Some(name) = &self.base else {
            return Ok(None);
        };
        let base = class.bases.iter().find(|b| b.name == *name);
        base.map(Some)
            .ok_or_else(|| tr!("error.unknown_base", class = class.name, name = name))
    }

    /// The Essence of the Breach, if it can help: it raises the maximum quality for the Omen of
    /// Catalysing Exaltation, but takes a prefix and the place of the crafted mod.
    fn breach<'a>(
        &self,
        data: &GameData,
        class: &'a ItemClass,
    ) -> Result<Option<&'a EssenceMod>, String> {
        let raises = |e: &&EssenceMod| class.pool.groups[e.group].max_quality > 0;
        let Some(e) = class.essences.iter().find(raises) else {
            return Ok(None);
        };
        let g = &class.pool.groups[e.group];
        let mut needed = 0;
        for l in &self.lines {
            needed += match l.mods.first() {
                Some(w) if class.pool.groups[class.pool.group_index(&w.group)?].side == g.side => {
                    l.count
                }
                _ => 0,
            };
        }
        let wanted = self
            .lines
            .iter()
            .flat_map(|l| &l.mods)
            .any(|w| w.group == g.name);
        let useful = self.methods.essences
            && !self.catalysts(data, class).is_empty()
            && self.max_quality(class)? < QUALITY_CAP
            && !wanted
            && needed < self.max_affixes(class)?[g.side as usize]
            && self.can_exist(class, 1, 0, 1)?
            && data.prices.get(&e.currency).is_ok();
        Ok(useful.then_some(e))
    }

    /// Catalysts worth offering, each with the qualities worth reaching.
    fn catalyst_uses(
        &self,
        data: &GameData,
        class: &ItemClass,
    ) -> Result<Vec<(String, Catalyst)>, String> {
        let base = self.max_quality(class)?;
        // Less than the maximum is cheaper. 40% has a known factor, too.
        let mut qualities = vec![NORMAL_QUALITY, 40, base];
        let target_raises = self.lines.iter().flat_map(|l| &l.mods).any(|w| {
            let mut groups = class.pool.groups.iter();
            groups.any(|g| g.name == w.group && g.max_quality > 0)
        });
        if target_raises || self.breach(data, class)?.is_some() {
            qualities.push((base + 20).min(QUALITY_CAP));
        }
        let top = qualities[3..].first().copied().unwrap_or(base);
        qualities.retain(|&q| q <= top);
        qualities.sort_unstable();
        qualities.dedup();
        let catalysts = self.catalysts(data, class);
        let all = catalysts.iter().flat_map(|c| {
            qualities.iter().map(|&quality| {
                let use_of = Catalyst {
                    tag: c.tag.clone(),
                    quality,
                    factor: catalyst_factor(quality),
                };
                (c.name.clone(), use_of)
            })
        });
        Ok(all.collect())
    }

    /// Catalysts worth offering: those that enhance a wanted mod. If several enhance the same ones,
    /// only the cheapest. The unwanted mods that they enhance differ, but that matters little, and
    /// each catalyst splits the unwanted mods further.
    pub fn catalysts<'a>(&self, data: &GameData, class: &'a ItemClass) -> Vec<&'a CatalystInfo> {
        if !self.methods.catalysts {
            return Vec::new();
        }
        let wanted = |g: &&Group| {
            let mut mods = self.lines.iter().flat_map(|l| &l.mods);
            g.source == Source::Normal && mods.any(|w| w.group == g.name)
        };
        let groups = class.pool.groups.iter().filter(wanted);
        let tiers: Vec<&Tier> = groups.flat_map(|g| &g.tiers).collect();
        let price = |c: &CatalystInfo| data.prices.get(&c.name).unwrap_or(f64::INFINITY);
        let mut out: Vec<(Vec<bool>, &CatalystInfo)> = Vec::new();
        for c in &class.catalysts {
            let enhanced: Vec<bool> = tiers.iter().map(|t| t.tags.contains(&c.tag)).collect();
            match out.iter_mut().find(|x| x.0 == enhanced) {
                _ if !enhanced.contains(&true) => {}
                Some(same) if price(c) < price(same.1) => same.1 = c,
                Some(_) => {}
                None => out.push((enhanced, c)),
            }
        }
        out.into_iter().map(|x| x.1).collect()
    }

    /// The wanted mods for the model, and which of them it doesn't tell apart.
    fn target_setup(&self, data: &GameData, tuning: &Tuning) -> Result<TargetSetup, String> {
        let class = data.class(&self.class)?;
        let essences = if self.methods.essences {
            self.essences(data, tuning)?
        } else {
            Vec::new()
        };
        let mut pool = class.pool.clone();
        let mut targets: Vec<TargetMod> = Vec::new();
        let mut requirements = Vec::new();
        let mut twins: Vec<Vec<usize>> = Vec::new();
        let fluxes = self.fluxes(data, class)?;
        let mut before_aldur = Vec::new();
        let mut lines = self.with_equivalents(class)?;
        // Resistances that nobody wants, but a flux can use, make a line of their own.
        let helpers = Line {
            count: 0,
            mods: self.flux_helpers(class, &fluxes),
        };
        let wanted_lines = lines.len();
        lines.extend((!helpers.mods.is_empty()).then_some(helpers));
        for (k, l) in lines.iter().enumerate() {
            let first = targets.len();
            for (n, w) in l.mods.iter().enumerate() {
                let group = pool.group_index(&w.group)?;
                if pool.groups[group].source == Source::Transformed {
                    continue;
                }
                if k < wanted_lines && n >= self.lines[k].mods.len() {
                    before_aldur.push(targets.len());
                }
                targets.push(TargetMod {
                    group,
                    min_level: w.min_level,
                    label: group_label(&class.pool.groups[group]),
                });
            }
            let members: Vec<usize> = (first..targets.len()).collect();
            let mut left = members.clone();
            while let Some(a) = left.first().copied() {
                let same: Vec<usize> = left
                    .iter()
                    .copied()
                    .filter(|&b| {
                        self.interchangeable(data, class, &pool, &targets[a], &targets[b])
                            && same_essences(
                                &essences,
                                &data.prices,
                                targets[a].group,
                                targets[b].group,
                            )
                            && before_aldur.contains(&a) == before_aldur.contains(&b)
                            && same_flux(&fluxes, &data.prices, targets[a].group, targets[b].group)
                    })
                    .collect();
                left.retain(|x| !same.contains(x));
                if same.len() > 1 {
                    // Give all of them the lowest level of each tier.
                    for k in 0..pool.groups[targets[a].group].tiers.len() {
                        let level = same
                            .iter()
                            .map(|&i| pool.groups[targets[i].group].tiers[k].level)
                            .min()
                            .unwrap();
                        same.iter()
                            .for_each(|&i| pool.groups[targets[i].group].tiers[k].level = level);
                    }
                    let min_level = same
                        .iter()
                        .map(|&i| lowest_good_level(&class.pool, &targets[i]))
                        .min()
                        .unwrap();
                    same.iter().for_each(|&i| targets[i].min_level = min_level);
                    twins.push(same);
                }
            }
            if k < wanted_lines {
                requirements.push(Requirement {
                    members,
                    count: l.count,
                });
            }
        }
        // Those that share a family with a special mod have to be told apart.
        let special = |g: &Group| g.source != Source::Normal;
        let clash = |i: &usize| {
            let g = &pool.groups[targets[*i].group];
            let unwanted = |e: usize| !targets.iter().any(|t| t.group == class.exclusive_groups[e]);
            let mut exclusives = class.exclusives.iter().enumerate();
            special(g)
                || exclusives.any(|(k, e)| unwanted(k) && g.shares_family(&e.families))
                || targets.iter().any(|t| {
                    let other = &pool.groups[t.group];
                    special(other) && g.shares_family(&other.families)
                })
        };
        twins.retain(|set| !set.iter().any(clash));
        let mut setup = TargetSetup {
            pool,
            targets,
            requirements,
            twins,
            similar: Vec::new(),
            before_aldur,
            essences,
            fluxes,
        };
        if let Some(most) = tuning.max_kinds {
            self.merge_similar(data, class, tuning, &mut setup, most)?;
        }
        Ok(setup)
    }

    /// Find the mods of a line that are similar enough to only be counted: merge sets of them until an
    /// item can have at most `most` combinations of wanted mods.
    fn merge_similar(
        &self,
        data: &GameData,
        class: &ItemClass,
        tuning: &Tuning,
        setup: &mut TargetSetup,
        most: usize,
    ) -> Result<(), String> {
        let (pool, targets, requirements) = (&setup.pool, &setup.targets, &setup.requirements);
        let group = |i: usize| &pool.groups[targets[i].group];
        // Mods that need a name in the model: those with a source or a family of their own.
        let named = |i: usize| {
            let own = targets[i].group;
            let flux =
                |f: &(&str, Vec<Conversion>)| f.1.iter().any(|c| c.from == own || c.to == own);
            let related = |o: &TargetMod| {
                o.group != own && group(i).shares_family(&pool.groups[o.group].families)
            };
            let blocks = |e: &Exclusive| group(i).shares_family(&e.families);
            group(i).source != Source::Normal
                || setup.fluxes.iter().any(flux)
                || targets.iter().any(related)
                || tuning.all_families && class.exclusives.iter().any(blocks)
        };
        let line = |i: usize| requirements.iter().find(|r| r.members.contains(&i));
        let catalysts = self.catalysts(data, class);
        let enhanced = |i: usize| -> Vec<bool> {
            let any = |c: &&CatalystInfo| group(i).tiers.iter().any(|t| t.tags.contains(&c.tag));
            catalysts.iter().map(any).collect()
        };
        let alike = |a: usize, b: usize| {
            let [x, y] = [a, b].map(|i| targets[i].group);
            // If all mods of a line are needed, it always matters which are missing.
            line(a).is_some_and(|r| r.members.contains(&b) && r.members.len() > r.count)
                && same_essences(&setup.essences, &data.prices, x, y)
                && enhanced(a) == enhanced(b)
                && setup.before_aldur.contains(&a) == setup.before_aldur.contains(&b)
        };
        // Weight of the good tiers.
        let weight = |i: usize| -> f64 {
            let good = |t: &&Tier| (targets[i].min_level..=self.ilvl).contains(&t.level);
            let tiers = group(i).tiers.iter().filter(good);
            tiers.map(|t| t.weight).sum()
        };
        // How much it matters which mods of a line are on the item: not much if one is enough, or
        // if many others can still complete the line.
        let importance = |i: usize| {
            line(i).map_or(0.0, |r| {
                (r.count as f64 - 0.5) / (r.members.len() - r.count + 1) as f64
            })
        };
        let mut max = self.max_affixes(class)?;
        max[1] += usize::from(self.suffix_rune(class)?);
        let kinds = |sets: &[Vec<usize>]| {
            let sets = sets.iter().map(|x| (group(x[0]).side as usize, x.len()));
            target_kinds(sets, max)
        };
        let single = |i: &usize| !setup.twins.iter().any(|t| t.contains(i));
        let mut sets = setup.twins.clone();
        sets.extend((0..targets.len()).filter(single).map(|i| vec![i]));
        // Merge two sets at a time, those with the lowest loss for what it saves.
        while kinds(&sets) > most {
            let before = kinds(&sets) as f64;
            let merge = |a: usize, b: usize| -> Option<(f64, Vec<Vec<usize>>)> {
                let mut new = sets.clone();
                let other = new.remove(b);
                new[a].extend(other);
                new[a].sort_unstable();
                let weights = || new[a].iter().map(|&i| weight(i));
                let low = weights().fold(f64::INFINITY, f64::min);
                let high = weights().fold(0.0, f64::max);
                if new[a].iter().any(|&i| named(i)) || !alike(sets[a][0], sets[b][0]) || low <= 0.0
                {
                    return None;
                }
                let saved = (before / kinds(&new) as f64).ln();
                let loss = (high / low).ln() * importance(new[a][0]);
                (saved > 0.0).then(|| (loss / saved, new))
            };
            let pairs = (0..sets.len()).flat_map(|b| (0..b).map(move |a| (a, b)));
            let best = pairs.filter_map(|(a, b)| merge(a, b));
            let Some(best) = best.min_by(|x, y| x.0.total_cmp(&y.0)) else {
                break;
            };
            sets = best.1;
        }
        sets.retain(|x| x.len() > 1 && !setup.twins.contains(x));
        setup
            .twins
            .retain(|t| !sets.iter().any(|x| x.contains(&t[0])));
        setup.similar = sets;
        Ok(())
    }

    pub fn build_model(&self, data: &GameData, tuning: &Tuning) -> Result<Model, String> {
        let mut tuning = tuning.clone();
        loop {
            let model = self.build_exactly(data, &tuning)?;
            // Tell fewer unwanted prefixes apart if there would be too many states.
            match tuning.prefix_sets {
                Some(n) if n > 1 && !tuning.lump_prefix && model.mod_kinds() > MAX_KINDS => {
                    tuning.prefix_sets = Some(n - 1);
                }
                _ => return Ok(model),
            }
        }
    }

    /// `build_model`, however many states it leads to.
    fn build_exactly(&self, data: &GameData, tuning: &Tuning) -> Result<Model, String> {
        let class = data.class(&self.class)?;
        let TargetSetup {
            pool,
            targets,
            requirements,
            twins,
            similar,
            before_aldur,
            essences,
            fluxes,
        } = self.target_setup(data, tuning)?;
        // Desecration-only mods that share a family with a target always count as blocking it.
        // For targets that are only counted, this is left out.
        // Those that are targets themselves are not among the unwanted ones.
        let unwanted = class
            .exclusives
            .iter()
            .zip(&class.exclusive_groups)
            .filter(|(_, g)| !targets.iter().any(|t| t.group == **g));
        let mut exclusives: Vec<Exclusive> = unwanted.map(|(e, _)| e.clone()).collect();
        if !tuning.all_families {
            for e in &mut exclusives {
                e.families.retain(|f| {
                    let mut named =
                        (0..targets.len()).filter(|i| !similar.iter().any(|x| x.contains(i)));
                    named.any(|i| pool.groups[targets[i].group].families.contains(f))
                });
            }
        }
        let count = |side| {
            [0, 1, 2].map(|l| {
                exclusives
                    .iter()
                    .filter(|e| e.side == side && e.lich_slot() == l)
                    .count()
            })
        };
        let options = ModelOptions {
            lump_suffix_junk: tuning.lump_suffix,
            lump_prefix_junk: tuning.lump_prefix,
            exclusive_prefix: count(Side::Prefix),
            exclusive_suffix: count(Side::Suffix),
            // As likely as the mods of a jewel, which all have the same weight.
            exclusive_weight: match class.pool.groups.first() {
                Some(g) if class.is_jewel() => g.tiers[0].weight,
                _ => 1000.0,
            },
            level_cuts: vec![],
            catalysts: (self.catalyst_uses(data, class)?.into_iter())
                .map(|c| c.1)
                .collect(),
            split_by_side: tuning.split_by_side,
            prefix_sets: tuning.prefix_sets,
            max_quality: self.max_quality(class)?,
            max_affixes: self.max_affixes(class)?,
            jewel: class.is_jewel(),
        };
        // Mods that nobody wants, but that are useful, or that an emotion can give instead.
        let mut unwanted: Vec<usize> = self.breach(data, class)?.iter().map(|e| e.group).collect();
        if self.methods.essences {
            for e in essences.iter().chain(self.contempt(class)?) {
                let other = class.other_mod(e).map(|x| x.group);
                unwanted.extend(
                    [Some(e.group).filter(|_| other.is_some()), other]
                        .into_iter()
                        .flatten(),
                );
            }
        }
        let lost = self.aldur(class)?.map_or(vec![], |e| {
            let lost =
                |i: &usize| !before_aldur.contains(i) && class.changed_by[targets[*i].group][e];
            (0..targets.len()).filter(lost).collect()
        });
        let mut model = Model::with_essences(pool, self.ilvl, targets, options, &unwanted);
        if self.methods.desecration {
            model = model.with_exclusive_families(&exclusives)?;
        }
        let conversions: Vec<Conversion> = fluxes.into_iter().flat_map(|f| f.1).collect();
        if !conversions.is_empty() {
            model = model.with_fluxes(&conversions)?;
        }
        if self.suffix_rune(class)? {
            model = model.with_suffix_rune();
        }
        model = model.with_requirements(requirements)?;
        model = model.with_aldur_rune(before_aldur, lost);
        for set in twins {
            model = model.with_interchangeable(set)?;
        }
        for set in similar {
            model = model.with_similar(set)?;
        }
        let reforges = self.methods.forgemarks || !self.bloodvials(class).is_empty();
        if reforges && model.junk_can_be_fatal() {
            model = model.with_merged_dead_states()?;
        }
        if self.methods.desecration && tuning.refine_picks {
            model = model.with_explored_picks();
        }
        Ok(model)
    }

    /// Are the two targets the same up to their name, e.g. fire and cold resistance? Tier levels may
    /// differ by up to 2 (fire 48, cold 50), which is a tiny approximation (0.5% on the boots).
    fn interchangeable(
        &self,
        data: &GameData,
        class: &ItemClass,
        pool: &ModPool,
        a: &TargetMod,
        b: &TargetMod,
    ) -> bool {
        let (ta, tb) = (&pool.groups[a.group].tiers, &pool.groups[b.group].tiers);
        let catalysts = self.catalysts(data, class);
        let enhanced = |t: &Tier| -> Vec<bool> {
            let tags = catalysts.iter().map(|c| t.tags.contains(&c.tag));
            tags.collect()
        };
        a.group == b.group
            || ta.len() == tb.len()
                && ta.iter().zip(tb).all(|(x, y)| {
                    x.weight == y.weight
                        && x.level.abs_diff(y.level) <= 2
                        && enhanced(x) == enhanced(y)
                        && (x.level >= a.min_level) == (y.level >= b.min_level)
                        && (x.level <= self.ilvl) == (y.level <= self.ilvl)
                })
    }

    /// All actions the solver may use.
    pub fn recipes(&self, data: &GameData) -> Result<Vec<Recipe>, String> {
        self.recipes_with(data, &self.tuning(data.class(&self.class)?))
    }

    pub fn recipes_with(&self, data: &GameData, tuning: &Tuning) -> Result<Vec<Recipe>, String> {
        let class = data.class(&self.class)?;
        let start = self.start_rarity(class)?;
        let mut r = Recipes {
            prices: &data.prices,
            list: Vec::new(),
        };
        let f = |lvl| LevelFilter::min(lvl, false);
        let sides = [None, Some(Side::Prefix), Some(Side::Suffix)];
        let catalysts = self.catalyst_uses(data, class)?;
        // The omen for a side, or nothing.
        let omen = |side: Option<Side>, kind: &str| -> Vec<String> {
            side.iter()
                .map(|&s| {
                    format!(
                        "Omen of {} {kind}",
                        if s == Side::Prefix {
                            "Sinistral"
                        } else {
                            "Dextral"
                        }
                    )
                })
                .collect()
        };
        let s = |x: &str| vec![x.to_string()];
        for (pre, t_lvl, r_lvl) in [("", 0, 0), ("Greater ", 44, 35), ("Perfect ", 70, 50)] {
            if class.is_jewel() && r_lvl > 0 {
                continue; // usable, but no better: all of its mods have level 1
            }
            if start == Rarity::Normal {
                r.add(
                    format!("{pre}Transmute"),
                    Op::Transmute(f(t_lvl)),
                    s(&format!("{pre}Orb of Transmutation")),
                )?;
            }
            if start != Rarity::Rare {
                r.add(
                    format!("{pre}Augment"),
                    Op::Augment(f(t_lvl)),
                    s(&format!("{pre}Orb of Augmentation")),
                )?;
                r.add(
                    format!("{pre}Regal"),
                    Op::Regal(f(r_lvl)),
                    s(&format!("{pre}Regal Orb")),
                )?;
            }
            for side in sides {
                let ex = format!("{pre}Exalted Orb");
                let o = omen(side, "Exaltation");
                for catalyst in std::iter::once(None).chain((0..catalysts.len()).map(Some)) {
                    // The omen uses up all quality, so each time costs a full set of catalysts.
                    let name = catalyst.map_or("Exalt".into(), |c| {
                        format!("Exalt + {}% {}", catalysts[c].1.quality, catalysts[c].0)
                    });
                    let quality = catalyst.map_or(vec![], |c| {
                        // 1% each.
                        vec![catalysts[c].0.clone(); catalyst_count(catalysts[c].1.quality)]
                    });
                    let o = [
                        catalyst.map_or(vec![], |_| s("Omen of Catalysing Exaltation")),
                        o.clone(),
                    ]
                    .concat();
                    for count in [1, 2] {
                        let greater = if count == 2 {
                            s("Omen of Greater Exaltation")
                        } else {
                            vec![]
                        };
                        r.add_omens(
                            &format!("{pre}{name}"),
                            Op::Exalt {
                                filter: f(r_lvl).with_catalyst(catalyst),
                                side,
                                count: count as u8,
                            },
                            [vec![ex.clone()], quality.clone()].concat(),
                            [greater, o.clone()].concat(),
                        )?;
                    }
                }
                r.add_omens(
                    &format!("{pre}Chaos"),
                    Op::Chaos {
                        filter: f(r_lvl),
                        side,
                        whittle: false,
                    },
                    s(&format!("{pre}Chaos Orb")),
                    omen(side, "Erasure"),
                )?;
            }
        }
        // Without a Normal base, the Normal state stands for the next item, which a Restart has
        // already paid for.
        if start == Rarity::Magic {
            r.add(BUY_MAGIC.into(), Op::Transmute(LevelFilter::NONE), vec![])?;
        }
        if start == Rarity::Rare {
            r.add(BUY_RARE.into(), Op::Alchemy, vec![])?;
        } else {
            r.add("Alchemy".into(), Op::Alchemy, s("Orb of Alchemy"))?;
        }
        r.list.push(Recipe {
            action: Action {
                name: "Restart".into(),
                op: Op::Restart,
                cost: self.base_price,
            },
            items: vec![Consumed {
                item: base_item(start).into(),
                count: 1,
                price: self.base_price,
            }],
        });
        for side in sides {
            r.add_omens(
                "Annul",
                Op::Annul {
                    side,
                    desecrated_only: false,
                },
                s("Orb of Annulment"),
                omen(side, "Annulment"),
            )?;
        }
        if self.methods.fracturing {
            r.add("Fracturing Orb".into(), Op::Fracture, s("Fracturing Orb"))?;
        }
        // Different crafted mods an item could get; the Abyssal Mark is one, too.
        let mut crafted = usize::from(self.methods.desecration);
        let two_needed =
            self.methods.essences && self.methods.rune && !self.can_exist(class, 1, 1, 1)?;
        if self.methods.essences {
            let chosen = self.essences(data, tuning)?;
            crafted += self.crafted_sources(class, &chosen)?;
            let breach = self.breach(data, class)?.cloned();
            crafted += usize::from(breach.is_some());
            let contempt = self.contempt(class)?.cloned();
            let mut done: Vec<String> = Vec::new();
            for e in chosen.into_iter().chain(breach).chain(contempt) {
                let level = class.pool.groups[e.group].tiers[e.tier].level;
                let or = class.other_mod(&e).map(|x| x.group);
                if done.contains(&e.currency) {
                    continue; // both of its mods are wanted
                }
                if or.is_some() {
                    done.push(e.currency.clone());
                }
                if e.perfect {
                    // The omens only name alloys and essences.
                    for &side in &sides[..if class.is_jewel() { 1 } else { 3 }] {
                        r.add_omens(
                            &e.currency,
                            Op::PerfectEssence {
                                group: e.group,
                                or,
                                level,
                                side,
                            },
                            s(&e.currency),
                            omen(side, "Crystallisation"),
                        )?;
                    }
                } else {
                    r.add(
                        e.currency.clone(),
                        Op::Essence {
                            group: e.group,
                            level,
                        },
                        s(&e.currency),
                    )?;
                }
            }
        }
        let fluxes = self.fluxes(data, class)?;
        let helpers = self.flux_helpers(class, &fluxes);
        for (flux, conversions) in fluxes {
            // It could transform one of these instead.
            let e = FLUXES.iter().position(|f| f.0 == flux).unwrap_or_default();
            let mut not_with = Vec::new();
            for w in self.lines.iter().flat_map(|l| &l.mods).chain(&helpers) {
                let g = class.pool.group_index(&w.group)?;
                if class.changed_by[g][e] && !conversions.iter().any(|c| c.from == g) {
                    not_with.push(g);
                }
            }
            let op = Op::Flux {
                conversions,
                not_with,
            };
            r.add(flux.into(), op, s(flux))?;
        }
        let mut free = sockets(&class.category, &class.id);
        for i in self.pool_runes(class) {
            let rune = &class.pool_runes[i];
            r.add(rune.clone(), Op::PoolRune, s(rune))?;
            free = free.saturating_sub(1);
        }
        if self.suffix_rune(class)? {
            r.add(SUFFIX_RUNE_ITEM.into(), Op::SuffixRune, s(SUFFIX_RUNE_ITEM))?;
            free = free.saturating_sub(1);
        }
        if let Some(e) = self.aldur(class)? {
            r.add(ALDUR_RUNES[e].into(), Op::AldurRune, s(ALDUR_RUNES[e]))?;
            free = free.saturating_sub(1);
        }
        // The model of the rune is only exact for up to two different crafted mods. If the target
        // needs two, `essences` keeps only those, and there is no room for the Mark.
        if self.methods.rune && (crafted == 2 && free > 0 || two_needed) {
            r.add(
                "Astrid's Creativity".into(),
                Op::CraftedRune,
                s("Astrid's Creativity"),
            )?;
        }
        if self.methods.desecration {
            r.add_omens(
                "Annul",
                Op::Annul {
                    side: None,
                    desecrated_only: true,
                },
                s("Orb of Annulment"),
                s("Omen of Light"),
            )?;
            let liches = self.lich_omens(class, &data.prices)?;
            for side in sides {
                if !two_needed && !class.is_jewel() {
                    r.add_omens(
                        "Essence of the Abyss",
                        Op::EssenceOfAbyss { side },
                        s("Essence of the Abyss"),
                        omen(side, "Crystallisation"),
                    )?;
                }
                for (bone, min_level) in class.bones.iter().zip([0, 40]) {
                    for echoes in [false, true] {
                        for lich in std::iter::once(None).chain(liches.iter().copied().map(Some)) {
                            let mut omens = omen(side, "Necromancy");
                            omens.extend(echoes.then(|| "Omen of Abyssal Echoes".to_string()));
                            omens.extend(lich.map(|l| LICH_OMENS[l].to_string()));
                            r.add_omens(
                                bone,
                                Op::Desecrate {
                                    min_level,
                                    side,
                                    echoes,
                                    lich,
                                },
                                s(bone),
                                omens,
                            )?;
                        }
                    }
                }
            }
        }
        if self.methods.forgemarks {
            // Forgemarks that wait for the reforge only help if the mod that gets one is in the way.
            let mut marked: Vec<(String, Markable)> = Vec::new();
            for w in self.lines.iter().flat_map(|l| &l.mods) {
                let group = class.pool.group_index(&w.group)?;
                let g = &class.pool.groups[group];
                let too_low = |t: &Tier| t.level < w.min_level && t.weight > 0.0;
                let on = Markable::LowTier(group);
                if g.source == Source::Normal
                    && g.tiers.iter().any(too_low)
                    && !marked.iter().any(|x| x.1 == on)
                {
                    marked.push((format!("low tier {}", group_label(g)), on));
                }
            }
            if self.methods.desecration {
                marked.push(("the desecrated mod".into(), Markable::Desecrated));
            }
            if self.methods.essences {
                marked.push(("the crafted mod".into(), Markable::Crafted));
            }
            // The lowest grade is cheap enough to use often. The others never made a difference of more
            // than 0.1%, but up to twice as many states.
            let grades = match self.detail {
                Detail::Fast => 1,
                Detail::Fine => MARK_GRADES.len(),
            };
            for (item, min_level) in self.forgemarks(class).into_iter().take(grades) {
                for (what, on) in &marked {
                    let (on, name) = (*on, format!("{item} on {what}"));
                    r.add(name, Op::Forgemark { on, min_level }, s(item))?;
                }
            }
            let op = Op::Reforge {
                prefix: Marks::NONE,
                suffix: Marks::NONE,
                bloodmark: vec![],
            };
            r.add("Reforge (what is marked)".into(), op, vec![])?;
        }
        // Bloodmarks are offered whenever a bloodforged mod is wanted, alone or with Forgemarks.
        let vials = self.bloodvials(class).into_iter();
        let vials: Vec<_> = vials.filter(|v| data.prices.get(&v.name).is_ok()).collect();
        if self.methods.forgemarks || !vials.is_empty() {
            // One grade per side. A new mod is fractured, so it has to hit the target once the side
            // has no slot to spare; more than 3 such hits at once are hopeless.
            let mut needed = [0usize; 2];
            for l in &self.lines {
                needed
                    [class.pool.groups[class.pool.group_index(&l.mods[0].group)?].side as usize] +=
                    l.count;
            }
            let mut max = self.max_affixes(class)?;
            max[1] += usize::from(self.suffix_rune(class)?);
            let contempt = self.contempt(class)?.is_some();
            let mut marks = vec![(Marks::NONE, String::new())];
            for (item, min_level) in self.forgemarks(class) {
                if !self.methods.forgemarks {
                    continue;
                }
                marks.extend(
                    (1..=max[0].max(max[1]) as u8)
                        .map(|count| (Marks { count, min_level }, item.to_string())),
                );
            }
            // Slots that Potent Liquid Contempt can still add afterwards.
            let later = [0, 1].map(|i| usize::from(contempt && needed[i] > max[i]));
            for vial in std::iter::once(None).chain(vials.into_iter().map(Some)) {
                let blood = usize::from(vial.is_some());
                for (prefix, pi) in &marks {
                    for (suffix, si) in &marks {
                        let (np, ns) = (prefix.count as usize, suffix.count as usize);
                        let hits = (np + needed[0]).saturating_sub(max[0] + later[0])
                            + (ns + blood + needed[1]).saturating_sub(max[1] + later[1]);
                        if np + ns + blood == 0 || np > max[0] || ns + blood > max[1] || hits > 3 {
                            continue;
                        }
                        let mut parts: Vec<String> = [(np, pi, "prefix"), (ns, si, "suffix")]
                            .iter()
                            .filter(|x| x.0 > 0)
                            .map(|x| format!("{} {} on {}", x.0, x.1, x.2))
                            .collect();
                        let mut items = [vec![pi.clone(); np], vec![si.clone(); ns]].concat();
                        if let Some(v) = vial {
                            parts.push(format!("{} on suffix", v.name));
                            items.push(v.name.clone());
                        }
                        r.add(
                            format!("Reforge ({})", parts.join(", ")),
                            Op::Reforge {
                                prefix: *prefix,
                                suffix: *suffix,
                                bloodmark: vial.map_or(vec![], |v| v.groups.clone()),
                            },
                            items,
                        )?;
                    }
                }
            }
        }
        if self.methods.lock {
            r.add(LOCK.into(), Op::Lock, s(LOCK))?;
            r.add(
                "Divine Orb to clear the foresight".into(),
                Op::ClearForesight,
                s(CLEAR_FORESIGHT),
            )?;
        }
        Ok(r.list)
    }

    /// Per target, the cheapest normal and the cheapest perfect essence that gives a good tier.
    /// Essences without a price are left out. If the target needs two essence mods, only essences
    /// for mods that nothing else gives are used, so that the rune can be modelled.
    fn essences(&self, data: &GameData, tuning: &Tuning) -> Result<Vec<EssenceMod>, String> {
        let class = data.class(&self.class)?;
        let mut out = Vec::new();
        let two_needed = self.methods.rune && !self.can_exist(class, 1, 1, 1)?;
        let rare_only = self.start_rarity(class)? == Rarity::Rare;
        let lines = self.with_equivalents(class)?;
        for w in lines.iter().flat_map(|l| &l.mods) {
            let group = class.pool.group_index(&w.group)?;
            if two_needed && !self.needs_essence(class, w) {
                continue;
            }
            for perfect in [false, true] {
                if rare_only && !perfect {
                    continue; // only for Magic items
                }
                let price = |e: &EssenceMod| data.prices.get(&e.currency).ok();
                out.extend(
                    class
                        .essences
                        .iter()
                        .filter(|e| {
                            e.group == group
                                && e.perfect == perfect
                                && class.pool.groups[group].tiers[e.tier].level >= w.min_level
                        })
                        .filter(|e| {
                            price(e).is_some()
                                && tuning
                                    .only_essences
                                    .as_ref()
                                    .is_none_or(|o| o.contains(&e.currency.as_str()))
                        })
                        .min_by(|a, b| price(a).partial_cmp(&price(b)).unwrap())
                        .cloned(),
                );
            }
        }
        Ok(out)
    }

    /// Lich omens worth offering: of Liches with equally many mods, only the one with the cheapest omen.
    fn lich_omens(&self, class: &ItemClass, prices: &Prices) -> Result<Vec<usize>, String> {
        let count = |l: usize, side| {
            class
                .exclusives
                .iter()
                .filter(|e| e.lich == Some(l) && e.side == side)
                .count()
        };
        // Mods that are wanted or share a family with a wanted one make a Lich different from the others.
        let wanted: Vec<&Group> = class
            .pool
            .groups
            .iter()
            .filter(|g| {
                self.lines
                    .iter()
                    .any(|l| l.mods.iter().any(|w| w.group == g.name))
            })
            .collect();
        let shares = |l: usize| {
            class
                .exclusives
                .iter()
                .any(|e| e.lich == Some(l) && wanted.iter().any(|g| g.shares_family(&e.families)))
        };
        let mut out: Vec<usize> = Vec::new();
        let mut order = [0, 1, 2].map(|l| prices.get(LICH_OMENS[l]).map(|p| (p, l)));
        for o in &order {
            o.as_ref().map_err(String::clone)?;
        }
        order.sort_by(|a, b| a.as_ref().unwrap().0.total_cmp(&b.as_ref().unwrap().0));
        for (_, l) in order.into_iter().flatten() {
            let twin = |&o: &usize| {
                !shares(o)
                    && !shares(l)
                    && [Side::Prefix, Side::Suffix]
                        .iter()
                        .all(|&s| count(o, s) == count(l, s))
            };
            if !out.iter().any(twin) && count(l, Side::Prefix) + count(l, Side::Suffix) > 0 {
                out.push(l);
            }
        }
        out.sort_unstable();
        Ok(out)
    }
}

/// Can fluxes make both groups, at nearly the same price, or neither of them?
fn same_flux(fluxes: &[(&str, Vec<Conversion>)], prices: &Prices, a: usize, b: usize) -> bool {
    let price = |group: usize| {
        let flux = fluxes.iter().find(|f| f.1[0].to == group)?;
        prices.get(flux.0).ok()
    };
    match (price(a), price(b)) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() <= 5.0,
        _ => false,
    }
}

/// Can the same be done with essences for both groups, at nearly the same price? The solver then
/// uses one name for both, so prices may only differ by a few Exalted Orbs.
fn same_essences(essences: &[EssenceMod], prices: &Prices, a: usize, b: usize) -> bool {
    let price = |group: usize, perfect: bool| {
        essences
            .iter()
            .find(|e| e.group == group && e.perfect == perfect)
            .map(|e| prices.get(&e.currency).unwrap_or(0.0))
    };
    [false, true]
        .iter()
        .all(|&perfect| match (price(a, perfect), price(b, perfect)) {
            (None, None) => true,
            (Some(x), Some(y)) => (x - y).abs() <= 5.0,
            _ => false,
        })
}

/// See `Problem::target_setup`.
struct TargetSetup {
    pool: ModPool,
    targets: Vec<TargetMod>,
    requirements: Vec<Requirement>,
    /// Sets of targets that are the same up to their name.
    twins: Vec<Vec<usize>>,
    /// Sets of targets that are only counted although their weights differ, see `Tuning::max_kinds`.
    similar: Vec<Vec<usize>>,
    before_aldur: Vec<usize>,
    essences: Vec<EssenceMod>,
    fluxes: Vec<(&'static str, Vec<Conversion>)>,
}

/// Combinations of wanted mods that an item can have, each at a good or at a too low tier. `sets`: the
/// side and the size of each set of mods that are only counted. `max`: affix slots per side.
fn target_kinds(sets: impl Iterator<Item = (usize, usize)>, max: [usize; 2]) -> usize {
    // Per side: combinations by number of mods.
    let mut kinds = max.map(|m| [vec![1], vec![0; m]].concat());
    for (side, size) in sets {
        let old = kinds[side].clone();
        for (n, k) in kinds[side].iter_mut().enumerate() {
            *k = (0..=n.min(size)).map(|x| (x + 1) * old[n - x]).sum();
        }
    }
    kinds.iter().map(|k| k.iter().sum::<usize>()).product()
}

/// Level of the worst tier that still counts.
fn lowest_good_level(pool: &ModPool, t: &TargetMod) -> u32 {
    pool.groups[t.group]
        .tiers
        .iter()
        .map(|x| x.level)
        .find(|&l| l >= t.min_level)
        .unwrap_or(t.min_level)
}

/// Name of the base in `Consumed::item`.
pub const BASE_ITEM: &str = "Normal base";
/// The same for a base that is only found as a Rare item.
pub const RARE_BASE_ITEM: &str = "Rare base";
/// The same for jewels, which are never Normal.
pub const MAGIC_BASE_ITEM: &str = "Magic base";
/// The first action with such a base: see which mods it has.
pub const BUY_RARE: &str = "Buy a Rare base";
pub const BUY_MAGIC: &str = "Buy a Magic base";
pub const LOCK: &str = "Hinekora's Lock";
/// Changes only the values of the mods, so it takes the foresight away at no other loss.
pub const CLEAR_FORESIGHT: &str = "Divine Orb";
/// Amanamu, Ulaman, Kurgal.
pub const LICH_OMENS: [&str; 3] = [
    "Omen of the Liege",
    "Omen of the Sovereign",
    "Omen of the Blackblooded",
];

/// An action with everything it consumes.
#[derive(Clone, Debug)]
pub struct Recipe {
    pub action: Action,
    pub items: Vec<Consumed>,
}

/// Name of a base that is found with this rarity in `Consumed::item`.
pub fn base_item(start: Rarity) -> &'static str {
    match start {
        Rarity::Normal => BASE_ITEM,
        Rarity::Magic => MAGIC_BASE_ITEM,
        Rarity::Rare => RARE_BASE_ITEM,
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

impl Recipe {
    /// What the player pays now.
    pub fn price(&self) -> f64 {
        self.items
            .iter()
            .map(|i| i.price * f64::from(i.count))
            .sum()
    }
}

#[derive(Clone, Debug)]
pub struct Consumed {
    pub item: String,
    pub count: u32,
    /// Price of one, in Exalted Orbs.
    pub price: f64,
}

struct Recipes<'a> {
    prices: &'a Prices,
    list: Vec<Recipe>,
}

impl Recipes<'_> {
    fn add(&mut self, name: String, op: Op, consumed: Vec<String>) -> Result<(), String> {
        let mut items: Vec<Consumed> = Vec::new();
        for c in consumed {
            match items.iter_mut().find(|i| i.item == c) {
                Some(i) => i.count += 1,
                None => items.push(Consumed {
                    price: self.prices.get(&c)?,
                    item: c,
                    count: 1,
                }),
            }
        }
        let cost = items.iter().map(|i| i.price * f64::from(i.count)).sum();
        self.list.push(Recipe {
            action: Action { name, op, cost },
            items,
        });
        Ok(())
    }

    /// Name = currency + the omens without "Omen of (the)".
    fn add_omens(
        &mut self,
        name: &str,
        op: Op,
        currency: Vec<String>,
        omens: Vec<String>,
    ) -> Result<(), String> {
        let mut full = name.to_string();
        for o in &omens {
            let short = o.trim_start_matches("Omen of ").trim_start_matches("the ");
            full += if short == "Light" {
                " + Omen of Light".into()
            } else {
                format!(" + {short}")
            }
            .as_str();
        }
        self.add(full, op, [currency, omens].concat())
    }
}

// ----- solving -----

pub struct Solved {
    pub problem: Problem,
    pub model: Model,
    pub recipes: Vec<Recipe>,
    pub mdp: Mdp,
    pub policy: Policy,
    /// Expected remaining cost per state.
    pub values: Vec<f64>,
    /// Chance to finish the item without a Restart, per state.
    pub finish: Vec<f64>,
    /// Expected cost after each round of reveal picks.
    pub rounds: Vec<f64>,
    /// With a rising base price: what to do after how many bases. `policy` and `values` are those
    /// for the first base then.
    pub plans: Option<Plans>,
}

impl Solved {
    pub fn cost(&self) -> f64 {
        self.values[self.mdp.start]
    }

    /// What giving up the item and starting over costs at most.
    fn give_up(&self) -> f64 {
        let last = |p: &Plans| p.best.iter().map(|b| b.back).fold(0.0, f64::max);
        self.problem.base_price + self.plans.as_ref().map_or(self.cost(), last)
    }
}

pub fn solve(data: &GameData, problem: &Problem, control: Arc<Control>) -> Result<Solved, String> {
    solve_with(
        data,
        problem,
        &problem.tuning(data.class(&problem.class)?),
        control,
    )
}

pub fn solve_with(
    data: &GameData,
    problem: &Problem,
    tuning: &Tuning,
    control: Arc<Control>,
) -> Result<Solved, String> {
    problem.check(data)?;
    // Giving up an item and making the next one never costs more than this, so an action with a
    // higher price is never worth it. The estimate is only a guess, but the result proves it.
    let mut most = f64::INFINITY;
    if tuning.skip_expensive {
        if let Some(cost) = estimate(data, problem, control.clone())? {
            most = MARGIN * cost;
        }
        control.update(|p| *p = Progress::default());
    }
    loop {
        let solved = solve_below(data, problem, tuning, most, control.clone())?;
        let give_up = solved.give_up();
        let missing = |r: &Recipe| r.action.cost > most && r.action.cost < give_up;
        if !solved.recipes.iter().any(missing) {
            return Ok(solved);
        }
        most = give_up;
    }
}

/// Room for the errors of a simpler model.
const MARGIN: f64 = 1.05;

/// About what giving up an item costs at most, from a quick solve without the methods that need many
/// states. `None` if they are needed.
fn estimate(
    data: &GameData,
    problem: &Problem,
    control: Arc<Control>,
) -> Result<Option<f64>, String> {
    let mut simple = problem.clone();
    simple.detail = Detail::Fast;
    let m = &mut simple.methods;
    (m.forgemarks, m.fracturing, m.catalysts, m.lock) = (false, false, false, false);
    let last = |r: &Rising| r.prices(problem.base_price).last().copied();
    if let Some(price) = problem.rising.as_ref().and_then(last) {
        (simple.base_price, simple.rising) = (price, None);
    }
    let tuning = Tuning {
        max_kinds: Some(100),
        refine_picks: false,
        ..simple.tuning(data.class(&problem.class)?)
    };
    let solved = solve_below(data, &simple, &tuning, f64::INFINITY, control.clone());
    control.check()?;
    Ok(solved.ok().map(|s| s.give_up()))
}

/// `solve_with`, without the actions that cost more than `most`.
fn solve_below(
    data: &GameData,
    problem: &Problem,
    tuning: &Tuning,
    most: f64,
    control: Arc<Control>,
) -> Result<Solved, String> {
    let problem = problem.normalized();
    let mut model = problem.build_model(data, tuning)?;
    let recipes = problem.recipes_with(data, tuning)?;
    let actions: Vec<Action> = recipes.iter().map(|r| r.action.clone()).collect();
    control.update(|p| p.phase = tr!("progress.states_phase").into());
    // For `Bench::fractured_starts`.
    let useful = |i: &usize| !model.is_helper(*i) && !model.is_before_aldur(*i);
    let bought = (0..model.targets.len()).filter(useful);
    let bought = bought.filter_map(|i| model.fractured_start(i, [0, 0]));
    let bought: Vec<State> = bought.flatten().map(|(s, _)| s).collect();
    let mut mdp = Mdp::build_from(&model, &actions, most, &bought, control.clone())?;
    control.update(|p| {
        (p.states, p.queued, p.transitions) = (mdp.states.len(), 0, mdp.n_transitions());
        p.phase = tr!("progress.plan_phase").into();
        p.round = 1;
    });
    let lock = LockRule::new(&actions);
    let optimize_from = |mdp: &mut Mdp,
                         model: &Model,
                         init: Policy,
                         guess: Option<Cycle>,
                         back: Back| match &lock {
        Some(rule) => mdp.optimize_with_lock(init, guess, rule, model, back),
        None => mdp.optimize_from(init, guess, back),
    };
    let optimize = |mdp: &mut Mdp, model: &Model, init: Policy, guess: Option<Cycle>| {
        let best = optimize_from(mdp, model, init, guess, Back::Same(0.0))?;
        Ok::<_, String>((best.policy, best.values, best.cycle))
    };
    let init = initial_policy(&model, &mdp, &actions)?;
    let (mut policy, mut values, mut cycle) = optimize(&mut mdp, &model, init, None)?;
    let mut rounds = vec![values[mdp.start]];
    // Let reveals pick the option with the lowest remaining cost and solve again, until the cost
    // stops changing (policy iteration over the picks).
    if problem.methods.desecration && tuning.refine_picks {
        loop {
            if rounds.len() > 8 {
                return Err("the reveal choices did not settle".into());
            }
            control.update(|p| {
                p.phase = tr!("progress.reveals_phase").into();
                p.round += 1;
            });
            model.set_pick_values(
                mdp.states
                    .iter()
                    .cloned()
                    .zip(values.iter().copied())
                    .collect(),
            );
            mdp.refresh(&model, &actions, |a| matches!(a.op, Op::Desecrate { .. }))?;
            (policy, values, cycle) = optimize(&mut mdp, &model, policy, Some(cycle))?;
            rounds.push(values[mdp.start]);
            let n = rounds.len();
            if (rounds[n - 2] - rounds[n - 1]).abs() < 1e-6 * rounds[n - 1] {
                break;
            }
        }
    }
    let mut finish = cycle.y.iter().map(|y| 1.0 - y).collect();
    let mut plans = None;
    if let Some(rising) = &problem.rising {
        let prices = rising.prices(problem.base_price);
        loop {
            let found = Plans::find(
                &prices,
                (policy.clone(), cycle.clone()),
                plans.take(),
                mdp.start,
                |(init, guess), back, n| {
                    control.update(|p| {
                        p.phase = tr!("progress.rising_phase", number = n);
                    });
                    optimize_from(&mut mdp, &model, init, Some(guess), back)
                },
            )?;
            (policy, values, finish) = found.first(&mdp);
            let last = rounds.last().copied().unwrap_or(f64::INFINITY);
            rounds.push(values[mdp.start]);
            plans = Some(found);
            // The choices at the Well of Souls depend on the costs, too.
            let settled = (last - values[mdp.start]).abs() < 1e-4 * last;
            if settled || !model.uses_pick_values() || rounds.len() > 12 {
                break;
            }
            model.set_pick_values(
                mdp.states
                    .iter()
                    .cloned()
                    .zip(values.iter().copied())
                    .collect(),
            );
            mdp.refresh(&model, &actions, |a| matches!(a.op, Op::Desecrate { .. }))?;
        }
    }
    Ok(Solved {
        problem,
        model,
        recipes,
        mdp,
        policy,
        values,
        finish,
        rounds,
        plans,
    })
}

/// A proper policy to start policy iteration from: exalt until full, then use what gives the
/// missing special mods, then restart.
fn initial_policy(model: &Model, mdp: &Mdp, actions: &[Action]) -> Result<Policy, String> {
    let source = |i: usize| {
        let t = &model.targets[i];
        match &model.pool.groups[t.group] {
            // Only an essence gives a tier that needs a higher item level.
            g if g.source == Source::Normal && !g.has_tier(t.min_level, model.ilvl) => {
                Source::Essence
            }
            g => g.source,
        }
    };
    let from_essence = |group: usize| match model.target_of_group(group) {
        Some(i) => source(i) == Source::Essence,
        None => model.pool.groups[group].source == Source::Essence,
    };
    let choose = |s: &State| -> Vec<&'static str> {
        // Special targets that are still useful.
        let missing = |wanted: fn(Source) -> bool| {
            model
                .requirements
                .iter()
                .filter(|r| model.good_count(s, r) < r.count)
                .flat_map(|r| &r.members)
                .any(|&i| s.tgt[i] == 0 && wanted(source(i)))
        };
        let slots = [Side::Prefix, Side::Suffix].map(|x| model.slots(s, x));
        let room: usize = slots.iter().sum();
        let rune = missing(|s| matches!(s, Source::Rune(_))) && s.runes & POOL_RUNE == 0;
        let mut needed = [0; 2];
        for r in &model.requirements {
            needed[model.target_side(r.members[0]) as usize] += r.count;
        }
        let max = model.options.max_affixes;
        let suffix = model.most_affixes(Side::Suffix) > max[1]
            && needed[1] > max[1]
            && s.runes & SUFFIX_RUNE == 0;
        // Potent Liquid Contempt makes room on a jewel.
        let contempt = s.rarity == Rarity::Rare && (0..2).any(|i| needed[i] > slots[i]);
        let essence = contempt || missing(|s| s == Source::Essence);
        let bone = missing(|s| matches!(s, Source::Desecration(_)));
        let blood = missing(|s| s == Source::Bloodforged);
        if model.is_dead(s) {
            return vec!["restart"];
        }
        if model.aldur_finishes(s) {
            return vec!["aldur"];
        }
        if rune {
            return vec!["pool rune"];
        }
        if suffix {
            return vec!["suffix rune"];
        }
        match s.rarity {
            // On some bases a Magic item has no room for mods.
            Rarity::Normal => vec!["transmute", "alchemy"],
            Rarity::Magic if essence => vec!["essence", "regal"],
            Rarity::Magic => vec!["regal"],
            Rarity::Rare if model.total_mods(s) < room => vec!["exalt", "restart"],
            Rarity::Rare if essence => vec![
                "perfect essence",
                "rune",
                if bone { "bone" } else { "restart" },
                "restart",
            ],
            Rarity::Rare if bone => vec!["bone", "restart"],
            // Last, because the others may remove a suffix that is still needed.
            Rarity::Rare if blood => vec!["bloodmark", "restart"],
            Rarity::Rare => vec!["restart"],
        }
    };
    let kind = |op: &Op| match *op {
        Op::Restart => "restart",
        Op::Reforge {
            prefix: Marks::NONE,
            suffix: Marks::NONE,
            ref bloodmark,
        } if !bloodmark.is_empty() => "bloodmark",
        Op::Transmute(f) if f.min_level == 0 => "transmute",
        Op::Alchemy => "alchemy",
        Op::Regal(f) if f.min_level == 0 => "regal",
        Op::Exalt {
            filter,
            side: None,
            count: 1,
        } if filter.min_level == 0 && filter.catalyst.is_none() => "exalt",
        Op::Essence { group, .. } if from_essence(group) => "essence",
        Op::PerfectEssence {
            group, side: None, ..
        } if from_essence(group) => "perfect essence",
        Op::CraftedRune => "rune",
        Op::PoolRune => "pool rune",
        Op::SuffixRune => "suffix rune",
        Op::AldurRune => "aldur",
        Op::Desecrate {
            min_level: 0,
            side: None,
            echoes: false,
            lich: None,
        } => "bone",
        _ => "",
    };
    let kinds: Vec<&str> = actions.iter().map(|a| kind(&a.op)).collect();
    let mut policy = vec![0; mdp.states.len()];
    for (si, s) in mdp
        .states
        .iter()
        .enumerate()
        .filter(|&(si, _)| !mdp.terminal[si])
    {
        // Among several essences, first the one whose line has the fewest alternatives: with room
        // for one crafted mod, another could block the only essence of a line for good.
        let alternatives = |a: usize| {
            let (Op::Essence { group, .. } | Op::PerfectEssence { group, .. }) = actions[a].op
            else {
                return 0;
            };
            let open = model
                .requirements
                .iter()
                .filter(|r| model.good_count(s, r) < r.count);
            open.filter(|r| r.members.iter().any(|&i| model.targets[i].group == group))
                .map(|r| r.members.len())
                .min()
                .unwrap_or(usize::MAX)
        };
        let find = |k: &str| {
            (0..mdp.choices[si].len())
                .filter(|&i| kinds[mdp.choices[si][i].action] == k)
                .min_by_key(|&i| alternatives(mdp.choices[si][i].action))
        };
        policy[si] = choose(s)
            .into_iter()
            .find_map(find)
            .ok_or_else(|| format!("no first action for state {s:?}"))?;
    }
    Ok(policy)
}
