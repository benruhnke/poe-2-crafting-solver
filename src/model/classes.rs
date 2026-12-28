//! Which mods the model tells apart: the unwanted ones form classes of mods that behave the same.

use super::{JunkClass, ModelOptions, Slot, TargetMod};
use crate::data::{Group, ModPool, Side, Source, Tier};

/// Level, weight (as bits) and enhancing catalysts of the tiers of a group.
type Tiers = Vec<(u32, u64, Vec<bool>)>;

/// Groups of one side with the same key share a class.
#[derive(PartialEq)]
enum ClassKey {
    /// Regular mods that are told apart only by the set of their weight and by catalysts.
    Lumped(usize, Vec<bool>),
    /// Regular mods with the same tiers.
    Tiers(Tiers),
    /// Apart from the regular mods: bloodforged ones, which only take a slot, and those that need a
    /// rune (with their tiers, unless they are lumped).
    Apart(Tiers),
    /// Mods of a rune that share a family: at most one of them is on the item.
    RuneFamily(usize),
}

/// The mods that can matter for some targets.
pub(super) struct PoolRules<'a> {
    pool: &'a ModPool,
    ilvl: u32,
    targets: &'a [TargetMod],
    options: &'a ModelOptions,
    /// See `Model::with_essences`.
    essence_groups: &'a [usize],
    /// Unwanted bloodforged mods only matter if a Bloodmark can give a wanted one.
    bloodmarks: bool,
    /// The same for the mods of the rune in use, which join the pool together.
    rune: Option<usize>,
}

impl<'a> PoolRules<'a> {
    pub(super) fn new(
        pool: &'a ModPool,
        ilvl: u32,
        targets: &'a [TargetMod],
        options: &'a ModelOptions,
        essence_groups: &'a [usize],
    ) -> Self {
        let sources = || targets.iter().map(|t| pool.groups[t.group].source);
        PoolRules {
            pool,
            ilvl,
            targets,
            options,
            essence_groups,
            bloodmarks: sources().any(|s| s == Source::Bloodforged),
            rune: sources().find_map(|s| match s {
                Source::Rune(r) => Some(r),
                _ => None,
            }),
        }
    }

    fn groups(&self) -> std::ops::Range<usize> {
        0..self.pool.groups.len()
    }

    fn source(&self, g: usize) -> Source {
        self.pool.groups[g].source
    }

    fn is_target(&self, g: usize) -> bool {
        self.targets.iter().any(|t| t.group == g)
    }

    fn bloodforged(&self, g: usize) -> bool {
        self.bloodmarks && self.source(g) == Source::Bloodforged
    }

    /// Does the mod come from the rune in use?
    pub(super) fn from_rune(&self, g: usize) -> bool {
        self.rune.is_some_and(|r| self.source(g) == Source::Rune(r))
    }

    fn can_exist(&self, g: usize) -> bool {
        self.source(g) == Source::Normal
            || self.is_target(g)
            || self.bloodforged(g)
            || self.from_rune(g)
    }

    fn lumped(&self, g: usize) -> bool {
        let options = self.options;
        match self.pool.groups[g].side {
            Side::Suffix => options.lump_suffix_junk,
            Side::Prefix => options.lump_prefix_junk || options.prefix_sets.is_some(),
        }
    }

    fn share_family(&self, a: usize, b: usize) -> bool {
        let groups = &self.pool.groups;
        groups[a].shares_family(&groups[b].families)
    }

    /// Per group the others that can't be on the item together with it, although they are not tiers
    /// of one mod.
    pub(super) fn conflicts(&self) -> Vec<(usize, Vec<usize>)> {
        self.groups()
            .map(|a| (a, self.groups().filter(|&b| self.clash(a, b)).collect()))
            .filter(|x: &(usize, Vec<usize>)| !x.1.is_empty())
            .collect()
    }

    /// The unwanted mods of the normal pool that count as one with this one, because they share its
    /// family. Those of jewels are counted one by one.
    fn unit(&self, g: usize) -> Vec<usize> {
        let groups = &self.pool.groups;
        let unwanted = |x: usize| self.source(x) == Source::Normal && !self.is_target(x);
        if self.options.jewel || !unwanted(g) {
            return vec![g];
        }
        let own = &groups[g];
        let same = |x: &usize| {
            groups[*x].families == own.families && groups[*x].side == own.side && unwanted(*x)
        };
        self.groups().filter(same).collect()
    }

    fn clash(&self, a: usize, b: usize) -> bool {
        let normal = |g: usize| self.source(g) == Source::Normal;
        // Mods of jewels can share a family without being tiers of one mod. If neither is wanted
        // and they are only counted, this is left out.
        let normal_clash = normal(a)
            && normal(b)
            && (self.is_target(a) || self.is_target(b) || !self.lumped(a) && !self.lumped(b));
        let special =
            |g: usize| !normal(g) && self.is_target(g) || self.bloodforged(g) || self.from_rune(g);
        a != b
            && (normal_clash || special(a) || special(b))
            // An item has at most one of them.
            && !(self.bloodforged(a) && self.bloodforged(b))
            && self.can_exist(a)
            && self.can_exist(b)
            && self.share_family(a, b)
            && !self.unit(a).contains(&b)
    }

    /// The classes of unwanted mods, and where the state counts the mods of each group.
    pub(super) fn classes(&self, conflicts: &[(usize, Vec<usize>)]) -> (Vec<JunkClass>, Vec<Slot>) {
        let mut classes: Vec<JunkClass> = Vec::new();
        // Key per class; None = class of a single group, never shared.
        let mut keys: Vec<Option<(Side, ClassKey)>> = Vec::new();
        let mut slot_of_group = Vec::with_capacity(self.pool.groups.len());
        let starts = self.set_starts();
        for (gi, g) in self.pool.groups.iter().enumerate() {
            if let Some(ti) = self.targets.iter().position(|t| t.group == gi) {
                slot_of_group.push(Slot::Target(ti));
                continue;
            }
            let unit = self.unit(gi);
            if unit[0] != gi {
                slot_of_group.push(slot_of_group[unit[0]]);
                continue;
            }
            let tiers = self.tiers(&unit);
            let from_essence = self.from_essence(&unit);
            if tiers.is_empty() || !(self.can_exist(gi) || from_essence) {
                // Cannot roll at this item level, or an unwanted special mod; never appears.
                slot_of_group.push(Slot::Class(usize::MAX));
                continue;
            }
            let clashes = conflicts.iter().any(|c| unit.contains(&c.0));
            let key = self.class_key(&unit, tiers, clashes, &starts);
            let key = key.map(|k| (g.side, k));
            let known = keys.iter().position(|k| key.is_some() && *k == key);
            let ci = known.unwrap_or_else(|| {
                keys.push(key);
                classes.push(JunkClass {
                    side: g.side,
                    units: Vec::new(),
                });
                classes.len() - 1
            });
            classes[ci].units.push(unit);
            slot_of_group.push(Slot::Class(ci));
        }
        (classes, slot_of_group)
    }

    fn from_essence(&self, unit: &[usize]) -> bool {
        unit.iter().any(|g| self.essence_groups.contains(g))
    }

    /// `None` if the unit gets a class of its own.
    fn class_key(
        &self,
        unit: &[usize],
        tiers: Tiers,
        clashes: bool,
        starts: &[f64],
    ) -> Option<ClassKey> {
        let g = unit[0];
        let from_essence = self.from_essence(unit);
        let lumped = self.lumped(g);
        if self.from_rune(g) && self.alone(g) {
            Some(ClassKey::Apart(if lumped { vec![] } else { tiers }))
        } else if self.from_rune(g) && !from_essence {
            Some(ClassKey::RuneFamily(self.family_id(g)))
        } else if from_essence || clashes {
            None
        } else if self.bloodforged(g) {
            Some(ClassKey::Apart(vec![]))
        } else if lumped {
            let set = match self.pool.groups[g].side {
                Side::Prefix => starts.iter().filter(|&&w| w <= self.weight(unit)).count(),
                Side::Suffix => 0,
            };
            Some(ClassKey::Lumped(set, self.enhanced_by(g, &tiers)))
        } else {
            Some(ClassKey::Tiers(tiers))
        }
    }

    fn tiers(&self, unit: &[usize]) -> Tiers {
        let enhanced = |t: &Tier| -> Vec<bool> {
            let catalysts = self.options.catalysts.iter();
            catalysts.map(|c| c.enhances(t)).collect()
        };
        // An essence gives its mod at any item level.
        let any_level = self.from_essence(unit);
        let tiers = unit.iter().flat_map(|&g| &self.pool.groups[g].tiers);
        let mut tiers: Tiers = tiers
            .filter(|t| t.level <= self.ilvl || any_level)
            .map(|t| (t.level, t.weight.to_bits(), enhanced(t)))
            .collect();
        tiers.sort_by_key(|t| t.0);
        tiers
    }

    /// Per catalyst: does it enhance a tier of the group? Catalysts for wanted mods of the other side
    /// hardly matter.
    fn enhanced_by(&self, g: usize, tiers: &Tiers) -> Vec<bool> {
        let options = self.options;
        let for_side = |c: usize| {
            let wanted = self.targets.iter().map(|t| &self.pool.groups[t.group]);
            wanted
                .filter(|w| w.side == self.pool.groups[g].side)
                .flat_map(|w| &w.tiers)
                .any(|t| options.catalysts[c].enhances(t))
        };
        (0..options.catalysts.len())
            .map(|c| (!options.split_by_side || for_side(c)) && tiers.iter().any(|t| t.2[c]))
            .collect()
    }

    fn family_id(&self, g: usize) -> usize {
        let same = |x: &Group| x.families == self.pool.groups[g].families;
        let first = self.pool.groups.iter().position(same);
        first.expect("the group itself is one")
    }

    /// Is the mod the only one of its family?
    fn alone(&self, g: usize) -> bool {
        let clash = |b: usize| b != g && self.can_exist(b) && self.share_family(b, g);
        !self.groups().any(clash)
    }

    /// Total weight.
    fn weight(&self, unit: &[usize]) -> f64 {
        let tiers = unit.iter().flat_map(|&g| &self.pool.groups[g].tiers);
        let tiers = tiers.filter(|t| t.level <= self.ilvl);
        tiers.map(|t| t.weight).sum()
    }

    /// Where the sets of unwanted prefixes with similar weights start, if there may be several.
    fn set_starts(&self) -> Vec<f64> {
        match self.options.prefix_sets {
            Some(sets) if !self.options.lump_prefix_junk => {
                let unwanted = |&g: &usize| {
                    let prefix = self.pool.groups[g].side == Side::Prefix;
                    prefix && self.lumped(g) && self.can_exist(g) && !self.is_target(g)
                };
                let units = self.groups().filter(unwanted).map(|g| (g, self.unit(g)));
                let units = units.filter(|(g, unit)| unit[0] == *g);
                first_of_sets(units.map(|(_, unit)| self.weight(&unit)).collect(), sets)
            }
            _ => Vec::new(),
        }
    }
}

/// Splits numbers into at most `sets` sets of similar ones, with the lowest sum of squared distances
/// from the averages. Returns the lowest number of each set.
fn first_of_sets(mut numbers: Vec<f64>, sets: usize) -> Vec<f64> {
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
