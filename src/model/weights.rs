//! Weights of the mods that can be added.

use super::{ABSENT, BAD, GOOD, LevelFilter, Model, State};
use crate::data::{Side, Tier};

/// Minimum levels of all implemented currencies and bones; the Abyssal Mark adds one per item level.
const FILTER_LEVELS: [u32; 6] = [0, 35, 40, 44, 50, 70];

/// Number of level filters: each level, and the Mark's, with and without the exemption.
pub(super) const N_FILTERS: usize = 2 * (FILTER_LEVELS.len() + 1);

/// The members of a `Similar` set that are not on an item, seen from one of them.
pub(super) struct Absent {
    /// Is it the first of them? It stands for all.
    pub(super) first: bool,
    pub(super) number: usize,
    /// Average (good, bad) weight.
    pub(super) weight: (f64, f64),
}

/// Targets that are only counted although their weights differ.
pub(super) struct Similar {
    pub(super) members: Vec<usize>,
    /// Average (good, bad) weight of a member that is not on the item, by level filter and by the
    /// number of members on it at a good and at a bad tier.
    pub(super) weights: Vec<Vec<Vec<(f64, f64)>>>,
}

/// Averages over the members of a `Similar` set that are not on an item with `good` + `bad` of
/// them. Which ones it has is unknown; a combination is as likely as the product of the weights
/// `on_item` of its mods. For draws one after the other this is not exact, because every draw also
/// changes the total weight of the pool, but the set is a small part of the pool.
///
/// `on_item` and `new`: (good, bad) weight per member, without and with the level filter.
pub(super) fn average_absent(
    on_item: &[(f64, f64)],
    new: &[(f64, f64)],
    good: usize,
    bad: usize,
) -> (f64, f64) {
    // Sum of the products over all combinations without member `skip`.
    let sum = |skip: usize| {
        let mut e = vec![vec![0.0; bad + 1]; good + 1];
        e[0][0] = 1.0;
        for (_, w) in on_item.iter().enumerate().filter(|x| x.0 != skip) {
            for g in (0..=good).rev() {
                for b in (0..=bad).rev() {
                    let with_good = if g > 0 { e[g - 1][b] * w.0 } else { 0.0 };
                    let with_bad = if b > 0 { e[g][b - 1] * w.1 } else { 0.0 };
                    e[g][b] += with_good + with_bad;
                }
            }
        }
        e[good][bad]
    };
    let absent: Vec<f64> = (0..on_item.len()).map(sum).collect();
    let total: f64 = absent.iter().sum();
    let average = |w: fn(&(f64, f64)) -> f64| {
        if total > 0.0 {
            let all = absent.iter().zip(new);
            all.map(|(p, x)| p * w(x)).sum::<f64>() / total
        } else {
            new.iter().map(w).sum::<f64>() / new.len() as f64
        }
    };
    (average(|x| x.0), average(|x| x.1))
}

impl Model {
    /// Minimum level of a reveal that replaces the Abyssal Mark: 40% of the item level.
    pub fn mark_min_level(&self) -> u32 {
        (self.ilvl * 2).div_ceil(5)
    }

    pub(super) fn filter_at(&self, k: usize) -> LevelFilter {
        let (catalyst, k) = ((k / N_FILTERS).checked_sub(1), k % N_FILTERS);
        LevelFilter::min(
            FILTER_LEVELS
                .get(k / 2)
                .copied()
                .unwrap_or_else(|| self.mark_min_level()),
            k % 2 == 1,
        )
        .with_catalyst(catalyst)
    }

    fn filter_index(&self, f: LevelFilter) -> Option<usize> {
        let k = FILTER_LEVELS
            .iter()
            .position(|&l| l == f.min_level)
            .or((f.min_level == self.mark_min_level()).then_some(FILTER_LEVELS.len()))?;
        let catalyst = f.catalyst.map_or(0, |c| c + 1);
        Some(catalyst * N_FILTERS + 2 * k + usize::from(f.top_tier_exempt()))
    }

    /// For a member of a set that is only counted: the number of members that are not on the item,
    /// and the average (good, bad) weight of one of them.
    pub(super) fn similar_weight(&self, s: &State, i: usize, f: LevelFilter) -> Option<Absent> {
        let set = self.similar.iter().find(|x| x.members.contains(&i))?;
        let count = |tier: u8| set.members.iter().filter(|&&m| s.tgt[m] == tier).count();
        let (good, bad) = (count(GOOD), count(BAD));
        let first = set.members.iter().find(|&&m| s.tgt[m] == ABSENT);
        let k = self.filter_index(f).expect("a filter of a currency");
        Some(Absent {
            first: first == Some(&i),
            number: set.members.len() - good - bad,
            weight: set.weights[k][good][bad],
        })
    }

    pub fn tier_allowed(&self, group: usize, tier: usize, f: LevelFilter) -> bool {
        let tiers = &self.pool.groups[group].tiers;
        let t = &tiers[tier];
        if t.level > self.ilvl {
            return false;
        }
        if t.level >= f.min_level {
            return true;
        }
        if f.top_tier_exempt() {
            let top = tiers.iter().rposition(|x| x.level <= self.ilvl);
            return top == Some(tier);
        }
        false
    }

    /// Weight of a tier, with the catalyst's factor if there is one.
    pub fn tier_weight(&self, t: &Tier, f: LevelFilter) -> f64 {
        match f.catalyst.map(|c| &self.options.catalysts[c]) {
            Some(c) if c.enhances(t) => t.weight * c.factor,
            _ => t.weight,
        }
    }

    /// Filtered weight of a group, split by tier level threshold: (>= threshold, < threshold).
    pub(super) fn split_weight(&self, group: usize, f: LevelFilter, threshold: u32) -> (f64, f64) {
        let mut hi = 0.0;
        let mut lo = 0.0;
        for (ti, t) in self.pool.groups[group].tiers.iter().enumerate() {
            if !self.tier_allowed(group, ti, f) {
                continue;
            }
            if t.level >= threshold {
                hi += self.tier_weight(t, f);
            } else {
                lo += self.tier_weight(t, f);
            }
        }
        (hi, lo)
    }

    /// `compute_free_weight`, looked up if possible.
    pub(super) fn class_free_weight(&self, ci: usize, f: LevelFilter, present: usize) -> f64 {
        match self.filter_index(f) {
            Some(k) if present < 6 => self.free_weights[ci][k][present],
            _ => self.compute_free_weight(ci, f, present),
        }
    }

    /// Total filtered weight of the units of junk class `ci` that are not on the item, when
    /// `present` of them are on it.
    ///
    /// Exact for a symmetric class (all groups have the same tiers). For a lumped class (groups
    /// differ) we do not know *which* groups are present; we use the expected remaining weight
    /// assuming the present ones were drawn by weighted sampling without replacement, with the
    /// standard approximation of inclusion probabilities pi_i = 1 - exp(-lambda w_i),
    /// sum pi_i = present (successive-sampling approximation).
    pub(super) fn compute_free_weight(&self, ci: usize, f: LevelFilter, present: usize) -> f64 {
        let g = &self.classes[ci].units;
        // If all share a family, only one of them fits on an item.
        let families = |unit: &[usize]| &self.pool.groups[unit[0]].families;
        if present > 0 && g.len() > 1 && g.iter().all(|x| families(x) == families(&g[0])) {
            return 0.0;
        }
        let weight = |unit: &Vec<usize>, f: LevelFilter| -> f64 {
            unit.iter().map(|&gi| self.split_weight(gi, f, 0).0).sum()
        };
        let fw: Vec<f64> = g.iter().map(|x| weight(x, f)).collect();
        let bw: Vec<f64> = g.iter().map(|x| weight(x, LevelFilter::NONE)).collect();
        let free = g.len() - present;
        let symmetric = bw.iter().all(|&w| w == bw[0]) && fw.iter().all(|&w| w == fw[0]);
        if symmetric || present == 0 {
            return fw.iter().sum::<f64>() * free as f64 / g.len() as f64;
        }
        if free == 0 {
            return 0.0;
        }
        let incl = |lam: f64| bw.iter().map(|&w| 1.0 - (-lam * w).exp()).sum::<f64>();
        let (mut lo, mut hi) = (0.0, 1.0);
        while incl(hi) < present as f64 {
            hi *= 2.0;
        }
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if incl(mid) < present as f64 {
                lo = mid
            } else {
                hi = mid
            }
        }
        let lam = 0.5 * (lo + hi);
        bw.iter()
            .zip(&fw)
            .map(|(&b, &w)| (-lam * b).exp() * w)
            .sum()
    }

    /// Total weight of the mods that could be added on `side` (as for an Exalt), ignoring room.
    pub(super) fn side_pool_weight(&self, s: &State, f: LevelFilter, side: Side) -> f64 {
        let blocked = self.blocked_groups(s);
        let t: f64 = (0..self.targets.len())
            .filter(|&i| {
                s.tgt[i] == ABSENT
                    && self.target_side(i) == side
                    && !blocked.contains(&self.targets[i].group)
            })
            .map(|i| match self.similar_weight(s, i, f) {
                Some(x) => x.weight.0 + x.weight.1,
                None => self.split_weight(self.targets[i].group, f, 0).0,
            })
            .sum();
        let j: f64 = (0..self.classes.len())
            .filter(|&ci| self.classes[ci].side == side && !self.class_blocked(&blocked, ci))
            .map(|ci| self.class_free_weight(ci, f, s.junk[ci] as usize))
            .sum();
        t + j
    }
}

#[cfg(test)]
mod tests {
    use super::average_absent;

    #[test]
    fn averages_of_similar_mods() {
        // Three mods with good weights 1, 2, 3. One is on the item: that is the first one with a
        // chance of 1/6, then the others weigh 2.5 on average, and so on.
        let w = [(1.0, 0.0), (2.0, 4.0), (3.0, 0.0)];
        assert_eq!(average_absent(&w, &w, 0, 0), (2.0, 4.0 / 3.0));
        let (good, bad) = average_absent(&w, &w, 1, 0);
        assert!((good - (2.5 + 2.0 * 2.0 + 3.0 * 1.5) / 6.0).abs() < 1e-12);
        assert!((bad - (2.0 + 0.0 + 3.0 * 2.0) / 6.0).abs() < 1e-12);
        // Only the second one can be on it at a bad tier, so the others are left.
        assert_eq!(average_absent(&w, &w, 0, 1), (2.0, 0.0));
        // Two are on it: 1 and 2, 1 and 3, 2 and 3 with odds 2 : 3 : 6.
        let (good, _) = average_absent(&w, &w, 2, 0);
        assert!((good - (2.0 * 3.0 + 3.0 * 2.0 + 6.0) / 11.0).abs() < 1e-12);
        // Equal weights: always the same.
        let same = [(5.0, 7.0); 4];
        let (good, bad) = average_absent(&same, &same, 2, 1);
        assert!((good - 5.0).abs() < 1e-12 && (bad - 7.0).abs() < 1e-12);
    }
}
