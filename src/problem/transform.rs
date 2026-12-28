//! Fluxes and the runes of Aldur: what turns into what, and which target that allows.

use super::texts::plain;
use super::{GameData, ItemClass, Line, Problem, Wanted, sockets};
use crate::data::{Group, ModPool, Prices, Source};
use crate::model::Conversion;
use std::collections::HashMap;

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
pub(super) const ELEMENTAL: [&str; 10] = [
    "FireDamage",
    "ColdDamage",
    "LightningDamage",
    "IgniteChanceIncrease",
    "FreezeDamageIncrease",
    "ShockChanceIncrease",
    "IncreaseSocketedGemLevel: to Level of all Fire Spell Skills",
    "IncreaseSocketedGemLevel: to Level of all Cold Spell Skills",
    "IncreaseSocketedGemLevel: to Level of all Lightning Spell Skills",
    "IncreaseSocketedGemLevel: to Level of all Chaos Spell Skills",
];

/// Start of the names of groups with `Source::Transformed`.
pub(super) const TRANSFORMED: &str = "Transformed: ";

pub const SUFFIX_RUNE_ITEM: &str = "Serle's Triumph";

/// Looks up which mods are equivalent.
pub(super) struct Changes<'a> {
    /// Fire, cold and lightning stats, with their line in the list.
    index: HashMap<String, Vec<(usize, usize)>>,
    rows: &'a [[String; 4]],
}

impl<'a> Changes<'a> {
    pub(super) fn new(rows: &'a [[String; 4]]) -> Self {
        let mut index: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (i, row) in rows.iter().enumerate() {
            for (e, stat) in row[..3].iter().enumerate().filter(|x| !x.1.is_empty()) {
                index.entry(plain(stat)).or_default().push((i, e));
            }
        }
        Changes { index, rows }
    }

    /// The stat that a mod turns into; `None` if this element does not change it.
    pub(super) fn after(&self, stat: &str, element: usize) -> Option<&'a str> {
        let found = self.index.get(&plain(stat))?;
        let new = found
            .iter()
            .find(|(i, e)| *e != element && !self.rows[*i][element].is_empty())?;
        Some(&self.rows[new.0][element])
    }

    /// All pairs of groups where every tier of one turns into a tier of the other.
    pub(super) fn conversions(&self, pool: &ModPool, element: usize) -> Vec<Conversion> {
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

impl Problem {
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
    pub(super) fn aldur(&self, class: &ItemClass) -> Result<Option<usize>, String> {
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

    /// The runes like Thrud's Might whose mods are wanted, as indices into `ItemClass::pool_runes`.
    pub(super) fn pool_runes(&self, class: &ItemClass) -> Vec<usize> {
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
    pub(super) fn suffix_rune(&self, class: &ItemClass) -> Result<bool, String> {
        let sockets = sockets(&class.category, &class.id);
        Ok(self.needs_suffix(class)?
            || self.methods.extra_suffix && self.needed_runes(class)? < sockets)
    }

    /// Runes without which the target is impossible.
    pub(super) fn needed_runes(&self, class: &ItemClass) -> Result<usize, String> {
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
    pub(super) fn with_equivalents(&self, class: &ItemClass) -> Result<Vec<Line>, String> {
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
    pub(super) fn fluxes(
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
    pub(super) fn flux_helpers(
        &self,
        class: &ItemClass,
        fluxes: &[(&str, Vec<Conversion>)],
    ) -> Vec<Wanted> {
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
}

/// Can fluxes make both groups, at nearly the same price, or neither of them?
pub(super) fn same_flux(
    fluxes: &[(&str, Vec<Conversion>)],
    prices: &Prices,
    a: usize,
    b: usize,
) -> bool {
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
