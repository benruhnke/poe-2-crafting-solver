//! What a solution depends on, as a text.

use super::transform::{ELEMENTAL, TRANSFORMED};
use super::{
    Detail, FLUXES, GameData, ItemClass, NORMAL_QUALITY, Problem, Recipe, Wanted, takes_catalysts,
};
use crate::data::Source;
use crate::model::{NORMAL_AFFIXES, Op, Rarity};

/// Goes into the cache key: increase it when a change to the model or solver changes results.
pub const SOLVER_VERSION: u32 = 2;

/// FNV-1a, stable across Rust versions.
pub fn fingerprint(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Part of the key of solutions that only count similar mods. Older ones tell them apart.
pub const SIMILAR_RULE: &str = "similar mods are counted\n";

/// The same for `Tuning::split_by_side`.
pub const SIDE_RULE: &str = "catalysts split unwanted mods by side\n";

/// The same for `Detail::Fine` with `PREFIX_SETS`.
pub const SETS_RULE: &str = "sets of unwanted prefixes\n";

/// See `ItemClass::had_no_best_tier`.
pub const BEST_TIER_RULE: &str = "every mod has a best tier\n";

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
        let base = self.base_key(data, class)?;
        // Solutions from before this limit was known are out of date.
        let limit =
            if self.methods.forgemarks && class.forgemarks.len() > self.forgemarks(class).len() {
                "no normal Forgemarks\n"
            } else {
                ""
            };
        let rules = self.rules_key(data, class, &used)?;
        // Older solutions only know what to do with a bought fractured item if they could make one.
        let fractured = if self.makes_fractured(class) {
            ""
        } else {
            "fractured starts\n"
        };
        let special = self.special_mods_key(class);
        let mut problem = self.normalized();
        problem.base = None;
        let problem = serde_json::to_string(&problem).map_err(|e| e.to_string())?;
        Ok(format!(
            "solver {SOLVER_VERSION}\nmods {:016x}\n{problem}\n{base}{limit}{rules}{fractured}{special}{}",
            class.fingerprint,
            prices.join("\n")
        ))
    }

    /// Of the base item only these matter: the affix limits, the rarity, and with catalysts the maximum
    /// quality.
    fn base_key(&self, data: &GameData, class: &ItemClass) -> Result<String, String> {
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
        Ok(format!("{quality}{affixes}{start}"))
    }

    /// Rules that solutions from before they were known don't follow.
    fn rules_key(
        &self,
        data: &GameData,
        class: &ItemClass,
        used: &[Recipe],
    ) -> Result<String, String> {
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
        if class.had_no_best_tier(self.ilvl) {
            rules += BEST_TIER_RULE;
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
        Ok(rules)
    }

    /// Mods that the fingerprint leaves out, so that adding them kept all other solutions valid.
    fn special_mods_key(&self, class: &ItemClass) -> String {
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
        let methods = self.normalized().methods;
        if methods.fluxes || methods.aldur {
            let (merged, apart) = class.conversions_by_merged_groups();
            runes += &format!("conversions {:016x}\n", fingerprint(&format!("{merged:?}")));
            if apart
                .iter()
                .any(|c| self.wanted(&class.pool.groups[c.to].name))
            {
                let text = format!("{apart:?}");
                runes += &format!("of one family {:016x}\n", fingerprint(&text));
            }
        }
        bloodmarks + &runes
    }

    /// Can the allowed methods lead to an item with any one mod fractured?
    fn makes_fractured(&self, class: &ItemClass) -> bool {
        self.methods.fracturing || self.methods.forgemarks && !class.forgemarks.is_empty()
    }

    /// Short file name for a key.
    pub fn file_stem(&self, key: &str) -> String {
        format!("{}_{:016x}", self.class, fingerprint(key))
    }
}
