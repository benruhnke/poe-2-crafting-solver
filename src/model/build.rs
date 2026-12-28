//! Making a model: which mods it tells apart, and which rules it follows.

use super::weights::{N_FILTERS, Similar, average_absent};
use super::{
    Conversion, FamilyClash, Fractured, JunkClass, LevelFilter, Model, ModelOptions, PickValues,
    Rarity, Requirement, Slot, State, TargetMod,
};
use crate::data::{Exclusive, Group, ModPool, Side, Source, Tier};
use std::collections::HashMap;
use std::sync::Arc;

/// Splits numbers into at most `sets` sets of similar ones, with the lowest sum of squared distances
/// from the averages. Returns the lowest number of each set.
pub(super) fn first_of_sets(mut numbers: Vec<f64>, sets: usize) -> Vec<f64> {
    numbers.sort_by(f64::total_cmp);
    let n = numbers.len();
    let loss = |from: usize, to: usize| {
        let part = &numbers[from..to];
        let average = part.iter().sum::<f64>() / part.len() as f64;
        part.iter().map(|x| (x - average).powi(2)).sum::<f64>()
    };
    // Best split of the first `i` numbers: loss and starts.
    let mut best: Vec<(f64, Vec<usize>)> = (0..=n)
        .map(|i| {
            if i == 0 {
                (0.0, vec![])
            } else {
                (loss(0, i), vec![0])
            }
        })
        .collect();
    for _ in 1..sets {
        best = (0..=n)
            .map(|i| {
                let split = |k: usize| {
                    let starts = [best[k].1.clone(), vec![k]].concat();
                    (best[k].0 + loss(k, i), starts)
                };
                let split = (1..i).map(split).chain([best[i].clone()]);
                split
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .expect("at least one")
            })
            .collect();
    }
    let mut starts: Vec<f64> = best[n].1.iter().map(|&i| numbers[i]).collect();
    starts.dedup();
    starts
}

impl Model {
    pub fn new(pool: ModPool, ilvl: u32, targets: Vec<TargetMod>, options: ModelOptions) -> Self {
        Self::with_essences(pool, ilvl, targets, options, &[])
    }

    /// Like `new`, for models that use essences for non-target mods. Each group in
    /// `essence_groups` gets a junk class of its own (also with junk lumping), so that the state
    /// shows whether the essence's mod is already on the item. Target groups may be listed too, and
    /// groups that only an essence gives.
    pub fn with_essences(
        pool: ModPool,
        ilvl: u32,
        targets: Vec<TargetMod>,
        options: ModelOptions,
        essence_groups: &[usize],
    ) -> Self {
        let mut classes: Vec<JunkClass> = Vec::new();
        // Key per class; None = class of a single essence group, never shared.
        let mut sigs: Vec<Option<(Side, Vec<(u32, u64, Vec<bool>)>)>> = Vec::new();
        let mut slot_of_group = Vec::with_capacity(pool.groups.len());
        let is_target = |g: usize| targets.iter().any(|t| t.group == g);
        let special_target = |g: usize| pool.groups[g].source != Source::Normal && is_target(g);
        // Unwanted bloodforged mods only matter if a Bloodmark can give a wanted one.
        let bloodmarks = targets
            .iter()
            .any(|t| pool.groups[t.group].source == Source::Bloodforged);
        let bloodforged = |g: usize| bloodmarks && pool.groups[g].source == Source::Bloodforged;
        // The same for the mods of the rune in use, which join the pool together.
        let rune = targets
            .iter()
            .find_map(|t| match pool.groups[t.group].source {
                Source::Rune(r) => Some(r),
                _ => None,
            });
        let from_rune = |g: usize| rune.is_some_and(|r| pool.groups[g].source == Source::Rune(r));
        let can_exist = |g: usize| {
            pool.groups[g].source == Source::Normal
                || is_target(g)
                || bloodforged(g)
                || from_rune(g)
        };
        let lumped = |g: usize| match pool.groups[g].side {
            Side::Suffix => options.lump_suffix_junk,
            Side::Prefix => options.lump_prefix_junk || options.prefix_sets.is_some(),
        };
        // Mods of jewels can share a family without being tiers of one mod. If neither is wanted
        // and they are only counted, this is left out.
        let normal_clash = |a: usize, b: usize| {
            let normal = |g: usize| pool.groups[g].source == Source::Normal;
            normal(a) && normal(b) && (is_target(a) || is_target(b) || !lumped(a) && !lumped(b))
        };
        let conflicts: Vec<(usize, Vec<usize>)> = (0..pool.groups.len())
            .map(|a| {
                let clash = |b: usize| {
                    a != b
                        && (normal_clash(a, b)
                            || special_target(a)
                            || special_target(b)
                            || bloodforged(a)
                            || bloodforged(b)
                            || from_rune(a)
                            || from_rune(b))
                        // An item has at most one of them.
                        && !(bloodforged(a) && bloodforged(b))
                        && can_exist(a)
                        && can_exist(b)
                        && pool.groups[a].shares_family(&pool.groups[b].families)
                };
                (a, (0..pool.groups.len()).filter(|&b| clash(b)).collect())
            })
            .filter(|x: &(usize, Vec<usize>)| !x.1.is_empty())
            .collect();
        let family_id = |gi: usize| {
            let same = |g: &Group| g.families == pool.groups[gi].families;
            pool.groups.iter().position(same).unwrap() as u64
        };
        // Rune mods that are the only ones of their family.
        let alone = |gi: usize| {
            let clash = |b: usize| {
                b != gi && can_exist(b) && pool.groups[b].shares_family(&pool.groups[gi].families)
            };
            !(0..pool.groups.len()).any(clash)
        };
        // Total weight, and where the sets of similar weights start if there may be several.
        let weight = |gi: usize| -> f64 {
            let tiers = pool.groups[gi].tiers.iter();
            tiers.filter(|t| t.level <= ilvl).map(|t| t.weight).sum()
        };
        let starts = match options.prefix_sets {
            Some(sets) if !options.lump_prefix_junk => {
                let unwanted = |&g: &usize| {
                    let side = pool.groups[g].side;
                    side == Side::Prefix && lumped(g) && can_exist(g) && !is_target(g)
                };
                let groups = (0..pool.groups.len()).filter(unwanted);
                first_of_sets(groups.map(weight).collect(), sets)
            }
            _ => Vec::new(),
        };
        let set_of = |g: usize| starts.iter().filter(|&&w| w <= weight(g)).count() as u32;
        for (gi, g) in pool.groups.iter().enumerate() {
            if let Some(ti) = targets.iter().position(|t| t.group == gi) {
                slot_of_group.push(Slot::Target(ti));
                continue;
            }
            // Catalysts that enhance the tier.
            let enhanced = |t: &Tier| -> Vec<bool> {
                options.catalysts.iter().map(|c| c.enhances(t)).collect()
            };
            let sig: Vec<(u32, u64, Vec<bool>)> = g
                .tiers
                .iter()
                // An essence gives its mod at any item level.
                .filter(|t| t.level <= ilvl || essence_groups.contains(&gi))
                .map(|t| (t.level, t.weight.to_bits(), enhanced(t)))
                .collect();
            let used = can_exist(gi) || essence_groups.contains(&gi);
            if sig.is_empty() || !used {
                // Cannot roll at this item level, or an unwanted special mod; never appears.
                slot_of_group.push(Slot::Class(usize::MAX));
                continue;
            }
            // With lumping, every junk group of a side that the same catalysts enhance gets the same
            // key. Catalysts for wanted mods of the other side hardly matter.
            let for_side = |c: usize| {
                let on_side = |t: &&TargetMod| pool.groups[t.group].side == g.side;
                let mut tiers =
                    (targets.iter().filter(on_side)).flat_map(|t| &pool.groups[t.group].tiers);
                tiers.any(|t| options.catalysts[c].enhances(t))
            };
            let any_tier = (0..options.catalysts.len())
                .map(|c| (!options.split_by_side || for_side(c)) && sig.iter().any(|t| t.2[c]))
                .collect();
            let lump = lumped(gi);
            let key = if from_rune(gi) && alone(gi) {
                // Together, but apart from the normal groups, because they need the rune.
                let mut key = vec![(u32::MAX, 0, vec![])];
                if !lump {
                    key.extend(sig);
                }
                Some((g.side, key))
            } else if from_rune(gi) && !essence_groups.contains(&gi) {
                // One class per family: at most one of its mods is on the item.
                Some((g.side, vec![(u32::MAX, 1 + family_id(gi), vec![])]))
            } else if essence_groups.contains(&gi) || conflicts.iter().any(|c| c.0 == gi) {
                None
            } else if bloodforged(gi) {
                // All in one class: they only take a slot.
                Some((g.side, vec![(u32::MAX, 0, vec![])]))
            } else if lump {
                let set = match g.side {
                    Side::Prefix => set_of(gi),
                    Side::Suffix => 0,
                };
                Some((g.side, vec![(set, 0, any_tier)]))
            } else {
                Some((g.side, sig))
            };
            let ci = match sigs.iter().position(|s| key.is_some() && *s == key) {
                Some(ci) => ci,
                None => {
                    sigs.push(key);
                    classes.push(JunkClass {
                        side: g.side,
                        groups: Vec::new(),
                    });
                    classes.len() - 1
                }
            };
            classes[ci].groups.push(gi);
            slot_of_group.push(Slot::Class(ci));
        }
        let requirements = (0..targets.len())
            .map(|i| Requirement {
                members: vec![i],
                count: 1,
            })
            .collect();
        let rune_groups = (0..pool.groups.len()).filter(|&g| from_rune(g)).collect();
        let gives_room = |&g: &usize| pool.groups[g].more_affixes != [0, 0];
        let can_be_there = |g: &usize| !matches!(slot_of_group[*g], Slot::Class(usize::MAX));
        let room_groups = (0..pool.groups.len())
            .filter(gives_room)
            .filter(can_be_there)
            .collect();
        let mut m = Model {
            room_groups,
            pool,
            ilvl,
            targets,
            classes,
            options,
            requirements,
            interchangeable: Vec::new(),
            similar: Vec::new(),
            conflicts,
            clashes: Vec::new(),
            crafted_limit: true,
            dead_state: None,
            explore_picks: false,
            pick_values: None,
            tier_buckets: Vec::new(),
            helpers: Vec::new(),
            rune_groups,
            suffix_rune: false,
            before_aldur: Vec::new(),
            lost_to_aldur: Vec::new(),
            slot_of_group,
            free_weights: Vec::new(),
        };
        let filters: Vec<LevelFilter> = (0..(1 + m.options.catalysts.len()) * N_FILTERS)
            .map(|k| m.filter_at(k))
            .collect();
        m.free_weights = (0..m.classes.len())
            .map(|ci| {
                let most = m.classes[ci].groups.len();
                filters
                    .iter()
                    .map(|&f| {
                        [0, 1, 2, 3, 4, 5].map(|k| {
                            if k <= most {
                                m.compute_free_weight(ci, f, k)
                            } else {
                                0.0
                            }
                        })
                    })
                    .collect()
            })
            .collect();
        m
    }

    /// Replace the default "all targets" goal, e.g. by "any 2 of 3".
    pub fn with_requirements(mut self, reqs: Vec<Requirement>) -> Result<Self, String> {
        let mut seen = vec![false; self.targets.len()];
        for r in &reqs {
            if r.count == 0 || r.count > r.members.len() {
                return Err(format!(
                    "requirement needs {} of {} targets",
                    r.count,
                    r.members.len()
                ));
            }
            for &i in &r.members {
                if i >= seen.len() || std::mem::replace(&mut seen[i], true) {
                    return Err(format!("target {i} is unknown or in two requirements"));
                }
                if self.target_side(i) != self.target_side(r.members[0]) {
                    return Err("members of a requirement must be on the same side".into());
                }
            }
        }
        if (0..seen.len()).any(|i| !seen[i] && !self.is_flux_source(i)) {
            return Err("every target must be in a requirement".into());
        }
        self.helpers = (0..seen.len()).filter(|&i| !seen[i]).collect();
        self.requirements = reqs;
        Ok(self)
    }

    /// Prepare for these `Op::Flux`. Their groups have to be targets; those that only serve as a
    /// source may be left out of the requirements, with the lowest useful level as `min_level`.
    /// Call this right before `with_requirements`.
    pub fn with_fluxes(mut self, conversions: &[Conversion]) -> Result<Self, String> {
        if !self.options.level_cuts.is_empty() {
            return Err("fluxes don't work together with level cuts".into());
        }
        let target = |g: usize| {
            self.target_of_group(g)
                .ok_or_else(|| format!("{} is not a target", self.pool.groups[g].name))
        };
        // Split the tiers of each target until those in one set are equally good and stay so
        // after every conversion.
        let mut sets: Vec<Vec<usize>> = (self.targets.iter())
            .map(|t| {
                let tiers = self.pool.groups[t.group].tiers.iter();
                tiers.map(|x| usize::from(x.level >= t.min_level)).collect()
            })
            .collect();
        let steps: Vec<(usize, usize, &[usize])> = (conversions.iter())
            .map(|c| Ok((target(c.from)?, target(c.to)?, &c.tiers[..])))
            .collect::<Result<_, String>>()?;
        loop {
            let mut next = sets.clone();
            for i in 0..sets.len() {
                let after = |t: usize| {
                    let to = steps.iter().filter(|s| s.0 == i);
                    let to = to.map(|s| sets[s.1][s.2[t]]).collect::<Vec<_>>();
                    (sets[i][t], to)
                };
                let mut keys: Vec<_> = (0..sets[i].len()).map(after).collect();
                let all = keys.clone();
                keys.sort();
                keys.dedup();
                next[i] = (all.iter())
                    .map(|k| keys.iter().position(|x| x == k).unwrap())
                    .collect();
            }
            // A split only ever adds sets.
            let count = |s: &[Vec<usize>]| -> usize {
                s.iter().map(|x| x.iter().max().map_or(0, |m| m + 1)).sum()
            };
            let done = count(&next) == count(&sets);
            sets = next;
            if done {
                break;
            }
        }
        // Number the sets of good tiers and those of bad ones on their own.
        let buckets = (0..self.targets.len()).map(|i| {
            let t = &self.targets[i];
            let tiers = &self.pool.groups[t.group].tiers;
            let good = |k: usize| tiers[k].level >= t.min_level;
            let bucket = |k: usize| {
                let same = (0..tiers.len()).filter(|&x| good(x) == good(k));
                let mut before: Vec<usize> = same.map(|x| sets[i][x]).collect();
                before.retain(|&x| x < sets[i][k]);
                before.sort_unstable();
                before.dedup();
                before.len() as u8
            };
            let used = steps.iter().any(|s| s.0 == i);
            used.then(|| (0..tiers.len()).map(bucket).collect())
        });
        self.tier_buckets = buckets.collect();
        Ok(self)
    }

    fn is_flux_source(&self, i: usize) -> bool {
        matches!(self.tier_buckets.get(i), Some(Some(_)))
    }

    /// Offer `Op::SuffixRune`.
    pub fn with_suffix_rune(mut self) -> Self {
        self.suffix_rune = true;
        self
    }

    /// Offer `Op::AldurRune`. `before`: members of requirements that only count after the rune has
    /// transformed them. `lost`: targets that it would transform into something else.
    pub fn with_aldur_rune(mut self, before: Vec<usize>, lost: Vec<usize>) -> Self {
        self.before_aldur = before;
        self.lost_to_aldur = lost;
        self
    }

    /// Merge states that differ only by swapping these targets. They must have the same tiers
    /// (levels and weights), the same minimum level and the same requirement.
    pub fn with_interchangeable(mut self, set: Vec<usize>) -> Result<Self, String> {
        let sig = |i: usize| {
            let t = &self.targets[i];
            let tiers: Vec<(usize, u64, Vec<bool>)> = self.pool.groups[t.group]
                .tiers
                .iter()
                .map(|x| {
                    let enhanced = self.options.catalysts.iter().map(|c| c.enhances(x));
                    (self.bucket(x.level), x.weight.to_bits(), enhanced.collect())
                })
                .collect();
            // Weight that survives each level filter in use (Mark, bone, orbs).
            let w: Vec<u64> = [0, (self.ilvl * 2).div_ceil(5), 35, 40, 44, 50, 70]
                .iter()
                .map(|&m| {
                    self.split_weight(t.group, LevelFilter::min(m, true), 0)
                        .0
                        .to_bits()
                })
                .collect();
            let good = self
                .split_weight(t.group, LevelFilter::NONE, t.min_level)
                .0
                .to_bits();
            let req = self
                .requirements
                .iter()
                .position(|r| r.members.contains(&i));
            let rune = (
                self.before_aldur.contains(&i),
                self.lost_to_aldur.contains(&i),
            );
            let buckets = self.tier_buckets.get(i).cloned().flatten();
            (self.target_side(i), tiers, w, good, req, rune, buckets)
        };
        if set.windows(2).any(|w| sig(w[0]) != sig(w[1])) {
            return Err("targets are not interchangeable".into());
        }
        if set.iter().any(|&i| {
            self.is_special(i) || self.conflicts.iter().any(|c| c.0 == self.targets[i].group)
        }) {
            return Err("a target from outside the normal pool, or in a family with one, is not interchangeable".into());
        }
        if set.iter().any(|&i| {
            let group = self.targets[i].group;
            self.clashes.iter().any(|c| c.groups.contains(&group))
        }) {
            return Err(
                "a target that shares a family with a desecration-only mod is not interchangeable"
                    .into(),
            );
        }
        self.interchangeable.push(set);
        Ok(self)
    }

    /// Approximate: only count these targets, although their weights differ. They must have the same
    /// requirement, and nothing but a random draw may tell them apart.
    pub fn with_similar(mut self, set: Vec<usize>) -> Result<Self, String> {
        let kind = |i: usize| {
            let group = self.targets[i].group;
            let mut reqs = self.requirements.iter();
            let special = self.is_special(i)
                || self.is_flux_source(i)
                || self.conflicts.iter().any(|c| c.0 == group)
                || self.clashes.iter().any(|c| c.groups.contains(&group));
            let aldur = (
                self.before_aldur.contains(&i),
                self.lost_to_aldur.contains(&i),
            );
            (special, reqs.position(|r| r.members.contains(&i)), aldur)
        };
        let first = kind(*set.first().ok_or("no targets")?);
        if first.0 || first.1.is_none() || set.iter().any(|&i| kind(i) != first) {
            return Err("targets are not similar".into());
        }
        if !self.options.level_cuts.is_empty() {
            return Err("similar targets don't work together with level cuts".into());
        }
        let weights = |f: LevelFilter| -> Vec<(f64, f64)> {
            let targets = set.iter().map(|&i| &self.targets[i]);
            let split = targets.map(|t| self.split_weight(t.group, f, t.min_level));
            split.collect()
        };
        let on_item = weights(LevelFilter::NONE);
        let n = set.len();
        let table = |k: usize| {
            let new = weights(self.filter_at(k));
            let average = &|g, b| average_absent(&on_item, &new, g, b);
            let row = |g: usize| (0..n - g).map(move |b| average(g, b));
            (0..n).map(|g| row(g).collect()).collect()
        };
        let filters = (1 + self.options.catalysts.len()) * N_FILTERS;
        let weights = (0..filters).map(table).collect();
        self.similar.push(Similar {
            members: set.clone(),
            weights,
        });
        self.interchangeable.push(set);
        Ok(self)
    }

    /// Enforce "two mods of one family never exist together" between desecration-only and regular
    /// mods. `exclusives` are all desecration-only mods of the item class. Every regular group that
    /// shares a family with one gets a junk class of its own (also with junk lumping), so that the
    /// state shows whether it is present. Call this right after `new` / `with_essences`.
    pub fn with_exclusive_families(self, exclusives: &[Exclusive]) -> Result<Self, String> {
        for (side, counts) in [
            (Side::Prefix, self.options.exclusive_prefix),
            (Side::Suffix, self.options.exclusive_suffix),
        ] {
            let given = [0, 1, 2].map(|l| {
                exclusives
                    .iter()
                    .filter(|e| e.side == side && e.lich_slot() == l)
                    .count()
            });
            if given != counts {
                return Err(format!(
                    "{side:?}: {given:?} desecration-only mods per Lich, but the options say {counts:?}"
                ));
            }
        }
        if !self.interchangeable.is_empty() {
            return Err("call with_exclusive_families before with_interchangeable".into());
        }
        let mut clashes: Vec<FamilyClash> = Vec::new();
        for e in exclusives {
            // Two desecration-only mods never meet: an item has at most one.
            let exists = |g: usize| match self.pool.groups[g].source {
                Source::Normal => {
                    self.pool.groups[g].has_tier(0, self.ilvl) || self.target_of_group(g).is_some()
                }
                Source::Essence => self.target_of_group(g).is_some(),
                Source::Bloodforged => {
                    self.target_of_group(g).is_some() || self.class_of_group(g).is_some()
                }
                Source::Rune(_) => {
                    self.target_of_group(g).is_some() || self.class_of_group(g).is_some()
                }
                Source::Desecration(_) | Source::Transformed => false,
            };
            let hits: Vec<usize> = (0..self.pool.groups.len())
                .filter(|&g| self.pool.groups[g].shares_family(&e.families) && exists(g))
                .collect();
            if hits.is_empty() {
                continue;
            }
            let k = clashes
                .iter()
                .position(|c| c.groups == hits && c.side == e.side)
                .unwrap_or_else(|| {
                    clashes.push(FamilyClash {
                        groups: hits,
                        side: e.side,
                        per_lich: [0; 3],
                    });
                    clashes.len() - 1
                });
            clashes[k].per_lich[e.lich_slot()] += 1;
        }
        // Groups with a class of their own keep it (essence groups, or simply unique tiers).
        let mut own: Vec<usize> = self
            .classes
            .iter()
            .filter(|c| c.groups.len() == 1)
            .map(|c| c.groups[0])
            .collect();
        own.extend(clashes.iter().flat_map(|c| &c.groups));
        let m = Self::with_essences(self.pool, self.ilvl, self.targets, self.options, &own);
        Ok(Model {
            classes: m.classes,
            slot_of_group: m.slot_of_group,
            free_weights: m.free_weights,
            pool: m.pool,
            ilvl: m.ilvl,
            targets: m.targets,
            options: m.options,
            conflicts: m.conflicts,
            clashes,
            ..self
        })
    }

    /// Turn off the rule "an item can only have 1 crafted modifier" (essence mods and the Mark
    /// count), e.g. to see what it costs.
    pub fn without_crafted_limit(mut self) -> Self {
        self.crafted_limit = false;
        self
    }

    /// Merge all dead items into one state. Costs stay exact (Restart is the only action there),
    /// but miss categories no longer say what was on a dead item. Keeps Forgemark models small.
    pub fn with_merged_dead_states(mut self) -> Result<Self, String> {
        self.dead_state = Some(
            self.dead_example()
                .ok_or("a fractured junk mod is never fatal for this target")?,
        );
        Ok(self)
    }

    pub(super) fn dead_example(&self) -> Option<State> {
        (0..self.classes.len()).find_map(|ci| {
            let mut s = self.start();
            s.rarity = Rarity::Rare;
            s.junk[ci] = 1;
            s.frac = self.encode_fractured(Fractured::Class(ci));
            self.is_dead(&s).then_some(s)
        })
    }

    /// Prepare for `set_pick_values`: also build the states behind reveal options that the fixed
    /// rule would not take, by giving each a probability of `EXPLORE` (no visible effect on costs).
    pub fn with_explored_picks(mut self) -> Self {
        self.explore_picks = true;
        self
    }

    /// Let the player take the reveal option with the lowest expected remaining cost (and use the
    /// Abyssal Echoes reroll only when it is better). Options whose state is missing from the map
    /// are never taken; see `with_explored_picks`. Solve, set the values, rebuild, solve again.
    pub fn set_pick_values(&mut self, values: HashMap<State, f64>) {
        self.set_pick_lookup(Arc::new(move |s| values.get(s).copied()));
    }

    /// Like `set_pick_values`, with any lookup.
    pub fn set_pick_lookup(&mut self, lookup: PickValues) {
        self.pick_values = Some(lookup);
    }
}

#[cfg(test)]
mod tests {
    use super::first_of_sets;

    #[test]
    fn sets_of_similar_numbers() {
        let numbers = vec![12.0, 3.0, 3.9, 9.0, 3.0, 8.0];
        assert_eq!(first_of_sets(numbers.clone(), 1), [3.0]);
        assert_eq!(first_of_sets(numbers.clone(), 2), [3.0, 8.0]);
        assert_eq!(first_of_sets(numbers.clone(), 3), [3.0, 8.0, 12.0]);
        // Never more sets than different numbers.
        assert_eq!(first_of_sets(numbers, 9), [3.0, 3.9, 8.0, 9.0, 12.0]);
        assert!(first_of_sets(vec![], 4).is_empty());
    }
}
