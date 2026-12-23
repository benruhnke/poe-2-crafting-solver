//! General setup: from a target item and the allowed methods to a solved model.
//!
//! This replaces the hand-written setups of the samples (`src/bin/crossbow.rs`, `boots_str.rs`):
//! essences, bones, Forgemarks and the shortcuts that keep the model small are chosen from the
//! item class data in `resources/`.

use crate::data::{Exclusive, Group, ModPool, Prices, Side, Source, Tier, exclusives_from_tsv};
use crate::model::{
    Action, EXCLUSIVE_LEVEL, LevelFilter, Marks, Model, ModelOptions, Op, Rarity, Requirement,
    State, TargetMod,
};
use crate::solve::{Control, Mdp, Policy};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;

/// Goes into the cache key: increase it when a change to the model or solver changes results.
pub const SOLVER_VERSION: u32 = 2;

// ----- game data -----

/// An essence that adds a fixed mod.
#[derive(Clone, Debug)]
pub struct EssenceMod {
    pub currency: String,
    /// Perfect and Corrupted Essences: used on a Rare, replace a mod.
    pub perfect: bool,
    pub group: usize,
    pub tier: usize,
}

#[derive(Clone, Debug)]
pub struct ItemClass {
    pub id: String,
    pub name: String,
    /// Normal groups first, then one group per special mod (desecration-only or essence-only).
    pub pool: ModPool,
    pub exclusives: Vec<Exclusive>,
    /// Group of each of the `exclusives`.
    pub exclusive_groups: Vec<usize>,
    pub essences: Vec<EssenceMod>,
    /// Preserved and Ancient bone.
    pub bones: [String; 2],
    /// Forgemark material: basic, Greater, Perfect.
    pub forgemarks: [String; 3],
    /// Changes when any mod data of the class changes.
    pub fingerprint: u64,
}

pub struct GameData {
    pub classes: Vec<ItemClass>,
    pub prices: Prices,
    /// File name of the price snapshot.
    pub price_file: String,
}

impl GameData {
    /// Load every class of `item_classes.tsv` and the newest price snapshot from `resources/`.
    pub fn load(resources: &Path) -> Result<GameData, String> {
        let read = |name: &str| {
            std::fs::read_to_string(resources.join(name))
                .map_err(|e| format!("{}: {e}", resources.join(name).display()))
        };
        let mut classes = Vec::new();
        for line in read("item_classes.tsv")?
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .skip(1)
        {
            let c: Vec<String> = line
                .trim_end_matches('\r')
                .split('\t')
                .map(String::from)
                .collect();
            let [id, name, b0, b1, f0, f1, f2] = <[String; 7]>::try_from(c)
                .map_err(|_| format!("item_classes.tsv: expected 7 columns in '{line}'"))?;
            let mods = read(&format!("{id}_mods_poe2db.tsv"))?;
            let special = read(&format!("{id}_special_mods_poe2db.tsv"))?;
            classes.push(ItemClass::from_tsv(
                id,
                name,
                [b0, b1],
                [f0, f1, f2],
                &mods,
                &special,
            )?);
        }
        let mut files: Vec<String> = std::fs::read_dir(resources)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.starts_with("prices_") && n.ends_with(".tsv"))
            .collect();
        files.sort();
        let price_file = files
            .pop()
            .ok_or("no price file (prices_*.tsv) in resources")?;
        Ok(GameData {
            classes,
            prices: Prices::from_tsv(&read(&price_file)?)?,
            price_file,
        })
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

/// Readable name of a mod family, e.g. "Fire Resistance".
pub fn group_label(g: &Group) -> String {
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

/// Does the family contain different mods (e.g. ignite, chill and shock duration)?
pub fn is_mixed_family(g: &Group) -> bool {
    g.tiers
        .iter()
        .any(|t| without_numbers(&t.stat) != without_numbers(&g.tiers[0].stat))
}

impl ItemClass {
    pub fn from_tsv(
        id: String,
        name: String,
        bones: [String; 2],
        forgemarks: [String; 3],
        mods: &str,
        special: &str,
    ) -> Result<Self, String> {
        let mut pool = ModPool::from_tsv(mods)?;
        let normal = pool.groups.len();
        let exclusives = exclusives_from_tsv(special)?;
        // A special mod becomes a group that no random draw can give.
        let mut add_special =
            |name: String, families: Vec<String>, source, side, level, stat: &str| {
                pool.groups.push(Group {
                    tiers: vec![Tier {
                        level,
                        weight: 0.0,
                        name: String::new(),
                        stat: stat.to_string(),
                    }],
                    name,
                    families,
                    source,
                    side,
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
        let mut essences: Vec<EssenceMod> = Vec::new();
        for line in special
            .lines()
            .filter(|l| l.starts_with("essence\t") || l.starts_with("perfect_essence\t"))
        {
            let c: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
            if c.len() < 7 {
                return Err(format!("{id}: expected 7 columns in '{line}'"));
            }
            // "Strength, Dexterity or Intelligence" gives a random one of three. Alloys belong to an
            // earlier league. The Mark is a step on the way, not a mod to keep.
            if c[6].contains(" or ") || c[5].contains("Alloy") || c[2] == "EssenceAbyss" {
                continue;
            }
            let level: u32 = c[3]
                .parse()
                .map_err(|e| format!("{id}: level in '{line}': {e}"))?;
            // The mod is one tier of a normal family, or one that only the essence gives.
            let known = pool.groups[..normal].iter().position(|g| g.name == c[2]);
            let same = |g: usize| {
                pool.groups[g]
                    .tiers
                    .iter()
                    .position(|t| t.level == level && numbers(&t.stat) == numbers(c[6]))
            };
            let (group, tier) = match known.and_then(|g| Some((g, same(g)?))) {
                Some(x) => x,
                None => {
                    let name = format!("{}: {}", c[5], c[6]);
                    let side = if c[1] == "prefix" {
                        Side::Prefix
                    } else {
                        Side::Suffix
                    };
                    let group = pool.group_index(&name).unwrap_or_else(|_| {
                        pool.groups.push(Group {
                            tiers: vec![Tier {
                                level,
                                weight: 0.0,
                                name: String::new(),
                                stat: c[6].to_string(),
                            }],
                            name,
                            families: c[2].split('+').map(String::from).collect(),
                            source: Source::Essence,
                            side,
                        });
                        pool.groups.len() - 1
                    });
                    (group, 0)
                }
            };
            if !essences
                .iter()
                .any(|e| e.currency == c[5] && e.group == group)
            {
                essences.push(EssenceMod {
                    currency: c[5].to_string(),
                    perfect: c[0] == "perfect_essence",
                    group,
                    tier,
                });
            }
        }
        let fingerprint = fingerprint(&format!("{mods}\n{special}").replace('\r', ""));
        Ok(ItemClass {
            id,
            name,
            pool,
            exclusives,
            exclusive_groups,
            essences,
            bones,
            forgemarks,
            fingerprint,
        })
    }

    /// Tiers that can roll at this item level, best first, as (index, number: T1, T2, ...). T1 is
    /// the best tier of the family, whether or not the item level allows it.
    pub fn tiers(&self, group: usize, ilvl: u32) -> Vec<(usize, usize)> {
        let t = &self.pool.groups[group].tiers;
        (0..t.len())
            .rev()
            .filter(|&i| t[i].level <= ilvl)
            .map(|i| (i, t.len() - i))
            .collect()
    }

    /// The essence that alone gives the mod of a group, for `Source::Essence`.
    pub fn only_essence(&self, group: usize) -> Option<&EssenceMod> {
        self.essences
            .iter()
            .find(|e| e.group == group && self.pool.groups[group].source == Source::Essence)
    }
}

/// FNV-1a, stable across Rust versions.
fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

// ----- the problem -----

/// A mod that counts for a target line, at a modifier level of at least `min_level`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wanted {
    /// Name of the group.
    pub family: String,
    pub min_level: u32,
    /// Price of a Magic item with this mod, if buying one is an option.
    #[serde(default)]
    pub buy: Option<f64>,
}

/// "At least `count` of these mods". All are prefixes or all are suffixes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub count: usize,
    pub mods: Vec<Wanted>,
}

/// Which crafting methods the solver may use, on top of the basic currencies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Methods {
    pub essences: bool,
    /// Bones with their omens, and Essence of the Abyss.
    pub desecration: bool,
    pub forgemarks: bool,
    pub fracturing: bool,
    /// Astrid's Creativity: a second crafted mod.
    pub rune: bool,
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
    /// Price of a fresh Normal base in Exalted Orbs.
    pub base_price: f64,
    pub lines: Vec<Line>,
    pub methods: Methods,
    pub detail: Detail,
}

/// Modelling choices that follow from the problem. Tests change them to repeat older results.
#[derive(Clone, Debug)]
pub struct Tuning {
    pub lump_prefix: bool,
    pub lump_suffix: bool,
    /// Every desecration-only mod blocks its family. Otherwise only those that block a target do.
    pub all_families: bool,
    /// Pick reveal options by expected cost instead of the fixed rule.
    pub refine_picks: bool,
    /// Use only these essences.
    pub only_essences: Option<Vec<&'static str>>,
}

impl Problem {
    /// Same problem, same text: lines and mods in a fixed order.
    pub fn normalized(&self) -> Problem {
        let mut p = self.clone();
        let key = |w: &Wanted| (w.family.clone(), w.min_level);
        for l in &mut p.lines {
            l.mods.sort_by_key(key);
        }
        p.lines
            .sort_by_key(|l| (l.count, l.mods.iter().map(key).collect::<Vec<_>>()));
        p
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
        let problem = serde_json::to_string(&self.normalized()).map_err(|e| e.to_string())?;
        Ok(format!(
            "solver {SOLVER_VERSION}\nmods {:016x}\n{problem}\n{}",
            class.fingerprint,
            prices.join("\n")
        ))
    }

    /// Short file name for a key.
    pub fn file_stem(&self, key: &str) -> String {
        format!("{}_{:016x}", self.class, fingerprint(key))
    }

    /// Problems that make the target impossible or that the solver can't handle.
    pub fn check(&self, data: &GameData) -> Result<(), String> {
        let class = data.class(&self.class)?;
        if self.lines.is_empty() {
            return Err("Add at least one target line.".into());
        }
        if !(self.base_price >= 0.0 && self.base_price.is_finite()) {
            return Err("The base price has to be a number of 0 or more.".into());
        }
        let mut needed = [0; 2];
        let mut seen = Vec::new();
        for l in &self.lines {
            if l.mods.is_empty() {
                return Err("A target line has no mods.".into());
            }
            if l.count == 0 || l.count > l.mods.len() {
                return Err(format!(
                    "A line asks for {} of {} mods.",
                    l.count,
                    l.mods.len()
                ));
            }
            let first = class.pool.group_index(&l.mods[0].family)?;
            for w in &l.mods {
                let g = &class.pool.groups[class.pool.group_index(&w.family)?];
                if g.side != class.pool.groups[first].side {
                    return Err("One line can't mix prefixes and suffixes.".into());
                }
                if seen.contains(&&w.family) {
                    return Err(format!("{} is used twice.", group_label(g)));
                }
                if !g
                    .tiers
                    .iter()
                    .any(|t| t.level >= w.min_level && t.level <= self.ilvl)
                {
                    return Err(format!(
                        "{} needs a higher item level at the wanted tier.",
                        group_label(g)
                    ));
                }
                if w.buy.is_some_and(|p| !(p >= 0.0 && p.is_finite())) {
                    return Err(
                        "The price of an item to buy has to be a number of 0 or more.".into(),
                    );
                }
                if w.buy.is_some() && g.source != Source::Normal {
                    return Err(format!(
                        "A Magic item can't have this mod: {}",
                        group_label(g)
                    ));
                }
                match g.source {
                    Source::Desecration(_) if !self.methods.desecration => {
                        return Err(format!(
                            "Allow Desecration. Nothing else gives: {}",
                            group_label(g)
                        ));
                    }
                    Source::Essence => {
                        let e = &class
                            .only_essence(class.pool.group_index(&w.family)?)
                            .ok_or("unknown essence")?
                            .currency;
                        if !self.methods.essences {
                            return Err(format!(
                                "Allow Essences. Only {e} gives: {}",
                                group_label(g)
                            ));
                        }
                        data.prices.get(e).map_err(|_| {
                            format!(
                                "There is no price for {e}, the only way to get: {}",
                                group_label(g)
                            )
                        })?;
                    }
                    _ => {}
                }
                seen.push(&w.family);
            }
            needed[class.pool.groups[first].side as usize] += l.count;
        }
        for (n, side) in needed.iter().zip(["prefixes", "suffixes"]) {
            if *n > 3 {
                return Err(format!(
                    "The target needs {n} {side}, but an item only has room for 3."
                ));
            }
        }
        if !self.can_exist(class, 3, 6)? {
            return Err(
                "Two of the wanted mods belong to one family, so they can't be on the same item."
                    .into(),
            );
        }
        if !self.can_exist(class, 1, 6)? {
            return Err("An item can only have one desecrated mod.".into());
        }
        if !self.can_exist(class, 1, 1)? {
            if !self.can_exist(class, 1, 2)? {
                return Err("An item can have at most two mods from essences.".into());
            }
            if !self.methods.rune {
                return Err("An item can only have one mod from an essence. Allow Astrid's Creativity for a second one.".into());
            }
            if self.methods.essences
                && self.crafted_sources(class, &self.essences(data, &self.tuning(class))?)? != 2
            {
                return Err(
                    "Too many different essence mods for the solver. Ask for two of them at most."
                        .into(),
                );
            }
        }
        Ok(())
    }

    /// Is there an item that meets all lines, with at most this many mods that only desecration
    /// and only essences give, and no two of one family?
    fn can_exist(
        &self,
        class: &ItemClass,
        desecrated: usize,
        crafted: usize,
    ) -> Result<bool, String> {
        // All mods in a row, each taken or not.
        fn go(
            lines: &[(usize, Vec<&Group>)],
            taken: &mut Vec<Group>,
            desecrated: usize,
            crafted: usize,
        ) -> bool {
            let Some((&(count, ref mods), rest)) = lines.split_first() else {
                return true;
            };
            if count == 0 {
                return go(rest, taken, desecrated, crafted);
            }
            if mods.len() < count {
                return false;
            }
            let (g, others) = (mods[0], mods[1..].to_vec());
            let (d, c) = match g.source {
                Source::Desecration(_) => (1, 0),
                Source::Essence => (0, 1),
                Source::Normal => (0, 0),
            };
            let mut next = vec![(count, others.clone())];
            next.extend_from_slice(rest);
            if d <= desecrated
                && c <= crafted
                && !taken.iter().any(|t| t.shares_family(&g.families))
            {
                next[0].0 = count - 1;
                taken.push(g.clone());
                let ok = go(&next, taken, desecrated - d, crafted - c);
                taken.pop();
                if ok {
                    return true;
                }
                next[0].0 = count;
            }
            go(&next, taken, desecrated, crafted)
        }
        let group = |w: &Wanted| Ok(&class.pool.groups[class.pool.group_index(&w.family)?]);
        let lines = self
            .lines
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
        Ok(go(&lines, &mut Vec::new(), desecrated, crafted))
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

    /// Lowest item level on which every wanted mod can have its lowest accepted tier.
    pub fn min_ilvl(&self, class: &ItemClass) -> u32 {
        let lowest = |w: &Wanted| {
            let g = class.pool.groups.iter().find(|g| g.name == w.family)?;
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
        let unwanted = |side: Side| {
            let wanted = |g: &Group| {
                self.lines
                    .iter()
                    .any(|l| l.mods.iter().any(|w| w.family == g.name))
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
            all_families: self.detail == Detail::Fine,
            refine_picks: true,
            only_essences: None,
        }
    }

    pub fn build_model(&self, data: &GameData, tuning: &Tuning) -> Result<Model, String> {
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
        for l in &self.lines {
            let first = targets.len();
            for w in &l.mods {
                let group = pool.group_index(&w.family)?;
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
                        self.interchangeable(&pool, &targets[a], &targets[b])
                            && same_essences(
                                &essences,
                                &data.prices,
                                targets[a].group,
                                targets[b].group,
                            )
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
            requirements.push(Requirement {
                members,
                count: l.count,
            });
        }
        // Desecration-only mods that share a family with a target always count as blocking it.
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
                    targets
                        .iter()
                        .any(|t| pool.groups[t.group].families.contains(f))
                });
            }
        }
        let count = |side| {
            [0, 1, 2].map(|l| {
                exclusives
                    .iter()
                    .filter(|e| e.side == side && e.lich == l)
                    .count()
            })
        };
        let options = ModelOptions {
            lump_suffix_junk: tuning.lump_suffix,
            lump_prefix_junk: tuning.lump_prefix,
            exclusive_prefix: count(Side::Prefix),
            exclusive_suffix: count(Side::Suffix),
            exclusive_weight: 1000.0,
            level_cuts: vec![],
        };
        let special = |t: &TargetMod| pool.groups[t.group].source != Source::Normal;
        let clash = |t: &TargetMod| {
            let g = &pool.groups[t.group];
            special(t)
                || exclusives.iter().any(|e| g.shares_family(&e.families))
                || targets
                    .iter()
                    .any(|o| special(o) && g.shares_family(&pool.groups[o.group].families))
        };
        twins.retain(|set| !set.iter().any(|&i| clash(&targets[i])));
        let mut model = Model::new(pool, self.ilvl, targets, options);
        if self.methods.desecration {
            model = model.with_exclusive_families(&exclusives)?;
        }
        model = model.with_requirements(requirements)?;
        for set in twins {
            model = model.with_interchangeable(set)?;
        }
        if self.methods.forgemarks && model.junk_can_be_fatal() {
            model = model.with_merged_dead_states()?;
        }
        if self.methods.desecration && tuning.refine_picks {
            model = model.with_explored_picks();
        }
        Ok(model)
    }

    /// Are the two targets the same up to their name, e.g. fire and cold resistance? Tier levels may
    /// differ by up to 2 (fire 48, cold 50), which is a tiny approximation (0.5% on the boots).
    fn interchangeable(&self, pool: &ModPool, a: &TargetMod, b: &TargetMod) -> bool {
        let (ta, tb) = (&pool.groups[a.group].tiers, &pool.groups[b.group].tiers);
        a.group == b.group
            || ta.len() == tb.len()
                && ta.iter().zip(tb).all(|(x, y)| {
                    x.weight == y.weight
                        && x.level.abs_diff(y.level) <= 2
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
        let mut r = Recipes {
            prices: &data.prices,
            list: Vec::new(),
        };
        let f = |lvl| LevelFilter::min(lvl, false);
        let sides = [None, Some(Side::Prefix), Some(Side::Suffix)];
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
            r.add(
                format!("{pre}Transmute"),
                Op::Transmute(f(t_lvl)),
                s(&format!("{pre}Orb of Transmutation")),
            )?;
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
            for side in sides {
                let ex = format!("{pre}Exalted Orb");
                let o = omen(side, "Exaltation");
                r.add_omens(
                    &format!("{pre}Exalt"),
                    Op::Exalt {
                        filter: f(r_lvl),
                        side,
                        count: 1,
                    },
                    vec![ex.clone()],
                    o.clone(),
                )?;
                r.add_omens(
                    &format!("{pre}Exalt"),
                    Op::Exalt {
                        filter: f(r_lvl),
                        side,
                        count: 2,
                    },
                    vec![ex.clone(), ex],
                    [s("Omen of Greater Exaltation"), o].concat(),
                )?;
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
        r.add("Alchemy".into(), Op::Alchemy, s("Orb of Alchemy"))?;
        r.list.push(Recipe {
            action: Action {
                name: "Restart".into(),
                op: Op::Restart,
                cost: self.base_price,
            },
            items: vec![Consumed {
                item: BASE_ITEM.into(),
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
            self.methods.essences && self.methods.rune && !self.can_exist(class, 1, 1)?;
        if self.methods.essences {
            let chosen = self.essences(data, tuning)?;
            crafted += self.crafted_sources(class, &chosen)?;
            for e in chosen {
                let level = class.pool.groups[e.group].tiers[e.tier].level;
                if e.perfect {
                    for side in sides {
                        r.add_omens(
                            &e.currency,
                            Op::PerfectEssence {
                                group: e.group,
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
        // The model of the rune is only exact for up to two different crafted mods. If the target
        // needs two, `essences` keeps only those, and there is no room for the Mark.
        if self.methods.rune && (crafted == 2 || two_needed) {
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
                if !two_needed {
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
            // One grade per side. A new mod is fractured, so it has to hit the target once the side
            // has no slot to spare; more than 3 such hits at once are hopeless.
            let mut needed = [0usize; 2];
            for l in &self.lines {
                needed[class.pool.groups[class.pool.group_index(&l.mods[0].family)?].side
                    as usize] += l.count;
            }
            let mut marks = vec![(Marks::NONE, String::new())];
            for (item, min_level) in class.forgemarks.iter().zip([0, 35, 50]) {
                marks.extend((1..=3).map(|count| (Marks { count, min_level }, item.clone())));
            }
            for (prefix, pi) in &marks {
                for (suffix, si) in &marks {
                    let hits = (prefix.count as usize + needed[0]).saturating_sub(3)
                        + (suffix.count as usize + needed[1]).saturating_sub(3);
                    if prefix.count + suffix.count == 0 || hits > 3 {
                        continue;
                    }
                    let parts: Vec<String> = [(prefix, pi, "prefix"), (suffix, si, "suffix")]
                        .iter()
                        .filter(|x| x.0.count > 0)
                        .map(|x| format!("{} {} on {}", x.0.count, x.1, x.2))
                        .collect();
                    let items = [
                        vec![pi.clone(); prefix.count as usize],
                        vec![si.clone(); suffix.count as usize],
                    ]
                    .concat();
                    r.add(
                        format!("Reforge ({})", parts.join(", ")),
                        Op::Reforge {
                            prefix: *prefix,
                            suffix: *suffix,
                        },
                        items,
                    )?;
                }
            }
        }
        for w in self.lines.iter().flat_map(|l| &l.mods) {
            if let Some(price) = w.buy {
                let group = class.pool.group_index(&w.family)?;
                let g = &class.pool.groups[group];
                let tier = g
                    .tiers
                    .iter()
                    .position(|t| t.level >= w.min_level)
                    .ok_or("no such tier")?;
                let n = g.tiers.len() - tier;
                let item = format!(
                    "Magic base with {} T{n}{}",
                    group_label(g),
                    if n > 1 { "+" } else { "" }
                );
                // It takes the place of a Normal base, which a Restart has already paid for.
                r.list.push(Recipe {
                    action: Action {
                        name: format!("Buy a {item}"),
                        op: Op::Buy { group },
                        cost: price - self.base_price,
                    },
                    items: vec![Consumed {
                        item,
                        count: 1,
                        price,
                    }],
                });
            }
        }
        Ok(r.list)
    }

    /// Per target, the cheapest normal and the cheapest perfect essence that gives a good tier.
    /// Essences without a price are left out. If the target needs two essence mods, only essences
    /// for mods that nothing else gives are used, so that the rune can be modelled.
    fn essences(&self, data: &GameData, tuning: &Tuning) -> Result<Vec<EssenceMod>, String> {
        let class = data.class(&self.class)?;
        let mut out = Vec::new();
        let two_needed = self.methods.rune && !self.can_exist(class, 1, 1)?;
        for w in self.lines.iter().flat_map(|l| &l.mods) {
            let group = class.pool.group_index(&w.family)?;
            if two_needed && class.pool.groups[group].source == Source::Normal {
                continue;
            }
            for perfect in [false, true] {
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
                .filter(|e| e.lich == l && e.side == side)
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
                    .any(|l| l.mods.iter().any(|w| w.family == g.name))
            })
            .collect();
        let shares = |l: usize| {
            class
                .exclusives
                .iter()
                .any(|e| e.lich == l && wanted.iter().any(|g| g.shares_family(&e.families)))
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

impl Recipe {
    /// What the player pays now. Only for `Op::Buy` it differs from the action's cost.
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
    /// Expected cost after each round of reveal picks.
    pub rounds: Vec<f64>,
}

impl Solved {
    pub fn cost(&self) -> f64 {
        self.values[self.mdp.start]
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
    let problem = problem.normalized();
    let mut model = problem.build_model(data, tuning)?;
    let recipes = problem.recipes_with(data, tuning)?;
    let actions: Vec<Action> = recipes.iter().map(|r| r.action.clone()).collect();
    control.update(|p| p.phase = "Finding all item states".into());
    let mut mdp = Mdp::build_with(&model, &actions, control.clone())?;
    control.update(|p| {
        (p.states, p.queued, p.transitions) = (mdp.states.len(), 0, mdp.n_transitions());
        p.phase = "Looking for the cheapest plan".into();
        p.round = 1;
    });
    let (mut policy, mut values, _) = mdp.optimize(initial_policy(&model, &mdp, &actions)?)?;
    let mut rounds = vec![values[mdp.start]];
    // Let reveals pick the option with the lowest remaining cost and solve again, until the cost
    // stops changing (policy iteration over the picks).
    if problem.methods.desecration && tuning.refine_picks {
        loop {
            if rounds.len() > 8 {
                return Err("the reveal choices did not settle".into());
            }
            control.update(|p| {
                p.phase = "Refining the choices at the Well of Souls".into();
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
            (policy, values, _) = mdp.optimize(policy)?;
            rounds.push(values[mdp.start]);
            let n = rounds.len();
            if (rounds[n - 2] - rounds[n - 1]).abs() < 1e-6 * rounds[n - 1] {
                break;
            }
        }
    }
    Ok(Solved {
        problem,
        model,
        recipes,
        mdp,
        policy,
        values,
        rounds,
    })
}

/// A proper policy to start policy iteration from: exalt until full, then use what gives the
/// missing special mods, then restart.
fn initial_policy(model: &Model, mdp: &Mdp, actions: &[Action]) -> Result<Policy, String> {
    let source = |i: usize| model.pool.groups[model.targets[i].group].source;
    let choose = |s: &State| -> Vec<&'static str> {
        // Special targets that are still useful.
        let missing = |essence: bool| {
            model
                .requirements
                .iter()
                .filter(|r| model.good_count(s, r) < r.count)
                .flat_map(|r| &r.members)
                .any(|&i| {
                    s.tgt[i] == 0
                        && if essence {
                            source(i) == Source::Essence
                        } else {
                            matches!(source(i), Source::Desecration(_))
                        }
                })
        };
        if model.is_dead(s) {
            return vec!["restart"];
        }
        match s.rarity {
            Rarity::Normal => vec!["transmute"],
            Rarity::Magic if missing(true) => vec!["essence", "regal"],
            Rarity::Magic => vec!["regal"],
            Rarity::Rare if model.total_mods(s) < 6 => vec!["exalt", "restart"],
            Rarity::Rare if missing(true) => vec![
                "perfect essence",
                "rune",
                if missing(false) { "bone" } else { "restart" },
                "restart",
            ],
            Rarity::Rare if missing(false) => vec!["bone", "restart"],
            Rarity::Rare => vec!["restart"],
        }
    };
    let kind = |op: &Op| match *op {
        Op::Restart => "restart",
        Op::Transmute(f) if f.min_level == 0 => "transmute",
        Op::Regal(f) if f.min_level == 0 => "regal",
        Op::Exalt {
            filter,
            side: None,
            count: 1,
        } if filter.min_level == 0 => "exalt",
        Op::Essence { group, .. } if model.pool.groups[group].source == Source::Essence => {
            "essence"
        }
        Op::PerfectEssence {
            group, side: None, ..
        } if model.pool.groups[group].source == Source::Essence => "perfect essence",
        Op::CraftedRune => "rune",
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
