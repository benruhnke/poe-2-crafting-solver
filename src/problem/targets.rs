//! The wanted mods for the model, and which of them it doesn't tell apart.

use super::transform::same_flux;
use super::{EssenceMod, GameData, ItemClass, Line, Problem, Tuning, group_label, label_with_side};
use crate::data::{Exclusive, Group, ModPool, Prices, Source, Tier};
use crate::moddata::CatalystInfo;
use crate::model::{Conversion, Requirement, TargetMod};

impl Problem {
    /// The wanted mods for the model, and which of them it doesn't tell apart.
    pub(super) fn target_setup(
        &self,
        data: &GameData,
        tuning: &Tuning,
    ) -> Result<TargetSetup, String> {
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
            // Do essences and fluxes treat both the same?
            let same = |a: usize, b: usize| {
                let [x, y] = [a, b].map(|i| targets[i].group);
                same_essences(&essences, &data.prices, x, y)
                    && before_aldur.contains(&a) == before_aldur.contains(&b)
                    && same_flux(&fluxes, &data.prices, x, y)
            };
            let sets = self.twins(data, class, &pool, &targets, &members, same);
            for set in &sets {
                use_lowest_levels(&mut pool, &mut targets, set, &class.pool);
            }
            twins.extend(sets);
            if k < wanted_lines {
                requirements.push(Requirement {
                    members,
                    count: l.count,
                });
            }
        }
        // The prefix and the suffix of one name must not look the same.
        let side = |t: &TargetMod| pool.groups[t.group].side;
        let both = |t: &TargetMod| {
            let mut others = targets.iter();
            others.any(|o| o.label == t.label && side(o) != side(t))
        };
        let both: Vec<usize> = (0..targets.len()).filter(|&i| both(&targets[i])).collect();
        for i in both {
            targets[i].label = label_with_side(&pool.groups[targets[i].group]);
        }
        // Those that share a family with a special mod have to be told apart, and so do different
        // normal mods of a family.
        let special = |g: &Group| g.source != Source::Normal;
        let clash = |i: &usize| {
            let g = &pool.groups[targets[*i].group];
            let unwanted = |e: usize| !targets.iter().any(|t| t.group == class.exclusive_groups[e]);
            let mut exclusives = class.exclusives.iter().enumerate();
            special(g)
                || shares_normal_family(&pool, targets[*i].group)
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

    /// Sets of at least two `members` that are the same up to their name.
    fn twins(
        &self,
        data: &GameData,
        class: &ItemClass,
        pool: &ModPool,
        targets: &[TargetMod],
        members: &[usize],
        same: impl Fn(usize, usize) -> bool,
    ) -> Vec<Vec<usize>> {
        let mut left = members.to_vec();
        let mut sets = Vec::new();
        while let Some(&a) = left.first() {
            let twin = |&b: &usize| {
                self.interchangeable(data, class, pool, &targets[a], &targets[b]) && same(a, b)
            };
            let set: Vec<usize> = left.iter().copied().filter(twin).collect();
            left.retain(|x| !set.contains(x));
            sets.push(set);
        }
        sets.retain(|set| set.len() > 1);
        sets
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
                || shares_normal_family(pool, targets[i].group)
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

/// Is there another normal mod of the same family?
fn shares_normal_family(pool: &ModPool, group: usize) -> bool {
    let families = &pool.groups[group].families;
    let mut groups = pool.groups.iter().enumerate();
    groups.any(|(g, x)| g != group && x.source == Source::Normal && x.shares_family(families))
}

/// Give all twins the lowest level of each tier. `original`: the pool with the real levels.
fn use_lowest_levels(
    pool: &mut ModPool,
    targets: &mut [TargetMod],
    twins: &[usize],
    original: &ModPool,
) {
    let groups: Vec<usize> = twins.iter().map(|&i| targets[i].group).collect();
    for k in 0..pool.groups[groups[0]].tiers.len() {
        let levels = groups.iter().map(|&g| pool.groups[g].tiers[k].level);
        let level = levels.min().expect("twins are at least two");
        for &g in &groups {
            pool.groups[g].tiers[k].level = level;
        }
    }
    let levels = twins
        .iter()
        .map(|&i| lowest_good_level(original, &targets[i]));
    let min_level = levels.min().expect("twins are at least two");
    for &i in twins {
        targets[i].min_level = min_level;
    }
}

/// See `Problem::target_setup`.
pub(super) struct TargetSetup {
    pub(super) pool: ModPool,
    pub(super) targets: Vec<TargetMod>,
    pub(super) requirements: Vec<Requirement>,
    /// Sets of targets that are the same up to their name.
    pub(super) twins: Vec<Vec<usize>>,
    /// Sets of targets that are only counted although their weights differ, see `Tuning::max_kinds`.
    pub(super) similar: Vec<Vec<usize>>,
    pub(super) before_aldur: Vec<usize>,
    pub(super) essences: Vec<EssenceMod>,
    pub(super) fluxes: Vec<(&'static str, Vec<Conversion>)>,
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
