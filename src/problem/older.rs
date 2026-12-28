//! Targets and items that were saved when all normal mods of a family were one group, before
//! 2026-12-28.

use super::{ItemClass, Line, Problem, Wanted};
use crate::data::{Group, Source};
use crate::model::Conversion;

/// Highest minimum modifier level of an orb.
const PERFECT_LEVEL: u32 = 70;

impl ItemClass {
    /// The groups as they were: each with its tiers, as (group, tier) of today.
    fn merged_groups(&self) -> Vec<Vec<(usize, usize)>> {
        let groups = &self.pool.groups;
        let mut merged: Vec<Vec<(usize, usize)>> = Vec::new();
        // The mods of jewels were always apart.
        let shares = |a: usize, b: usize| {
            let normal = |g: usize| groups[g].source == Source::Normal;
            !self.is_jewel() && normal(a) && normal(b) && groups[a].families == groups[b].families
        };
        // What Betrayal of Aldur makes of a mod that was no group of its own was unknown.
        let unknown = |g: usize| {
            let mut from = self.conversions[3].iter().filter(|c| c.to == g);
            groups[g].source == Source::Transformed
                && from.all(|c| (0..groups.len()).any(|x| x != c.from && shares(x, c.from)))
        };
        for (g, group) in groups.iter().enumerate().filter(|x| !unknown(x.0)) {
            let tiers = (0..group.tiers.len()).map(|t| (g, t));
            match merged.iter_mut().find(|m| shares(m[0].0, g)) {
                Some(m) => m.extend(tiers),
                None => merged.push(tiers.collect()),
            }
        }
        for m in &mut merged {
            m.sort_by_key(|&(g, t)| groups[g].tiers[t].level);
        }
        merged
    }

    /// A Perfect Orb can always add the best tier of a mod, even if its level is lower than the orb's
    /// minimum. Was this left out for one of the mods, because another one of its family has a
    /// better tier?
    pub(super) fn had_no_best_tier(&self, ilvl: u32) -> bool {
        let level = |&(g, t): &(usize, usize)| self.pool.groups[g].tiers[t].level;
        self.merged_groups().iter().any(|merged| {
            let can_roll: Vec<_> = merged.iter().filter(|x| level(x) <= ilvl).collect();
            let Some(best) = can_roll.last() else {
                return false;
            };
            let mut others = merged.iter().map(|x| x.0).filter(|&g| g != best.0);
            others.any(|g| {
                let own = can_roll.iter().rfind(|x| x.0 == g);
                own.is_some_and(|x| level(x) < PERFECT_LEVEL)
            })
        })
    }

    /// The conversions with the group numbers of that time, so that older solutions stay valid, and
    /// those of mods that share their family, which were unknown.
    pub(super) fn conversions_by_merged_groups(&self) -> ([Vec<Conversion>; 4], Vec<Conversion>) {
        let merged = self.merged_groups();
        // `None` for a group that is only a part of an old one.
        let old = |group: usize| {
            let same = |m: &Vec<(usize, usize)>| m.iter().all(|x| x.0 == group);
            merged.iter().position(same)
        };
        let mut apart = Vec::new();
        let known = self.conversions.each_ref().map(|all| {
            let mut known = Vec::new();
            for c in all {
                match (old(c.from), old(c.to)) {
                    (Some(from), Some(to)) => known.push(Conversion {
                        from,
                        to,
                        ..c.clone()
                    }),
                    _ => apart.push(c.clone()),
                }
            }
            known
        });
        (known, apart)
    }

    /// For the (group, tier) of saved items: what they are today. Unknown ones stay as they are.
    pub fn from_merged_groups(&self) -> impl Fn(&mut usize, &mut usize) + use<> {
        let merged = self.merged_groups();
        move |group, tier| {
            if let Some(&now) = merged.get(*group).and_then(|m| m.get(*tier)) {
                (*group, *tier) = now;
            }
        }
    }
}

impl Problem {
    /// A saved target may ask for a family whose mods are told apart today. Any of them counted, so
    /// they become alternatives.
    pub fn with_mods_apart(&self, class: &ItemClass) -> Problem {
        let groups = &class.pool.groups;
        let mods = |w: &Wanted| -> Vec<Wanted> {
            let family = |g: &&Group| {
                g.source == Source::Normal
                    && g.families == [w.group.as_str()]
                    && g.has_tier(w.min_level, u32::MAX)
            };
            let new = |g: &Group| Wanted {
                group: g.name.clone(),
                min_level: w.min_level,
            };
            let known = class.is_jewel() || groups.iter().any(|g| g.name == w.group);
            let apart: Vec<Wanted> = groups.iter().filter(family).map(new).collect();
            if known || apart.is_empty() {
                vec![w.clone()]
            } else {
                apart
            }
        };
        let line = |l: &Line| Line {
            count: l.count,
            mods: l.mods.iter().flat_map(mods).collect(),
        };
        Problem {
            lines: self.lines.iter().map(line).collect(),
            ..self.clone()
        }
    }
}
