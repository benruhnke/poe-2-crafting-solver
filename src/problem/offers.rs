//! Which essences, catalysts, Forgemarks and omens are worth offering to the solver.

use super::{Bloodvial, EssenceMod, GameData, ItemClass, LICH_OMENS, Problem, Tuning, Wanted};
use crate::data::{Group, Prices, Side, Source, Tier};
use crate::moddata::CatalystInfo;
use crate::model::{Catalyst, QUALITY_CAP, Rarity};

/// Highest item level on which the normal Forgemark material (Crimson Iron, Scarlet Hide, Vermilion
/// Gold) can be used. The Greater and Perfect ones have no limit.
pub const FORGEMARK_MAX_ILVL: u32 = 64;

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

impl Problem {
    /// Bloodvials that can give a wanted mod.
    pub(super) fn bloodvials<'a>(&self, class: &'a ItemClass) -> Vec<&'a Bloodvial> {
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

    /// Different crafted mods one item could get from these essences: at most one from those for
    /// Magic items, and one per family from the others.
    pub(super) fn crafted_sources(
        &self,
        class: &ItemClass,
        essences: &[EssenceMod],
    ) -> Result<usize, String> {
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
    pub(super) fn gives<'a>(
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

    /// The Essence of the Breach, if it can help: it raises the maximum quality for the Omen of
    /// Catalysing Exaltation, but takes a prefix and the place of the crafted mod.
    pub(super) fn breach<'a>(
        &self,
        data: &GameData,
        class: &'a ItemClass,
    ) -> Result<Option<&'a EssenceMod>, String> {
        let raises = |e: &&EssenceMod| class.pool.groups[e.group].max_quality > 0;
        let Some(e) = class.essences.iter().find(raises) else {
            return Ok(None);
        };
        let g = &class.pool.groups[e.group];
        let mut needed = self.open[g.side as usize];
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
    pub(super) fn catalyst_uses(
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

    /// Per target, the cheapest normal and the cheapest perfect essence that gives a good tier.
    /// Essences without a price are left out. If the target needs two essence mods, only essences
    /// for mods that nothing else gives are used, so that the rune can be modelled.
    pub(super) fn essences(
        &self,
        data: &GameData,
        tuning: &Tuning,
    ) -> Result<Vec<EssenceMod>, String> {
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
    pub(super) fn lich_omens(
        &self,
        class: &ItemClass,
        prices: &Prices,
    ) -> Result<Vec<usize>, String> {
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
