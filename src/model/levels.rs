//! Modifier levels, for the Omen of Whittling.

use super::MARK_GRADES;
use super::state::normalize;
use super::{
    ABSENT, Abyss, Dist, EXCLUSIVE_LEVEL, LevelFilter, MARK_LEVEL, Model, NO_ABYSS, State,
    TargetMod,
};
use crate::data::Side;

impl Model {
    /// Number of level buckets B.
    pub fn n_buckets(&self) -> usize {
        self.options.level_cuts.len() + 1
    }

    /// Level bucket of a modifier level: number of cuts <= level.
    pub fn bucket(&self, level: u32) -> usize {
        self.options
            .level_cuts
            .iter()
            .filter(|&&c| level >= c)
            .count()
    }

    /// The bucket for `State::tgt_lvl` of a target at this level: with fluxes, tiers of one bucket
    /// that are equally good become equally good mods.
    pub fn target_bucket(&self, i: usize, level: u32) -> usize {
        match self.tier_buckets.get(i) {
            Some(Some(buckets)) => {
                let tiers = &self.pool.groups[self.targets[i].group].tiers;
                let tier = tiers.iter().position(|t| t.level == level);
                buckets[tier.expect("a level of the target's tiers")] as usize
            }
            _ => self.bucket(level),
        }
    }

    pub(super) fn hidx(&self, side: Side, b: usize) -> usize {
        (if side == Side::Prefix { 0 } else { 1 }) * self.n_buckets() + b
    }

    /// Filtered tier weights of a target group, split by (good tier, level bucket).
    pub(super) fn target_tiers(&self, i: usize, f: LevelFilter) -> Vec<(bool, usize, f64)> {
        let TargetMod {
            group, min_level, ..
        } = self.targets[i];
        let mut out: Vec<(bool, usize, f64)> = Vec::new();
        for (ti, t) in self.pool.groups[group].tiers.iter().enumerate() {
            if !self.tier_allowed(group, ti, f) {
                continue;
            }
            let key = (t.level >= min_level, self.target_bucket(i, t.level));
            match out.iter_mut().find(|x| (x.0, x.1) == key) {
                Some(x) => x.2 += self.tier_weight(t, f),
                None => out.push((key.0, key.1, self.tier_weight(t, f))),
            }
        }
        out
    }

    /// Level-bucket distribution of a newly added mod of junk class `ci` (average over its groups).
    pub(super) fn class_bucket_props(&self, ci: usize, f: LevelFilter) -> Vec<f64> {
        let mut v = vec![0.0; self.n_buckets()];
        for &gi in &self.classes[ci].groups {
            for (ti, t) in self.pool.groups[gi].tiers.iter().enumerate() {
                if self.tier_allowed(gi, ti, f) {
                    v[self.bucket(t.level)] += self.tier_weight(t, f);
                }
            }
        }
        let tot: f64 = v.iter().sum();
        if tot > 0.0 {
            v.iter_mut().for_each(|x| *x /= tot);
        }
        v
    }

    /// Take one removable junk mod of class `ci` off the level histogram. Which bucket it was in
    /// is drawn proportional to the side's histogram (approximation when a side has several
    /// classes: class and level are treated as independent).
    pub(super) fn take_junk_level(&self, n: &State, ci: usize) -> Dist {
        let side = self.classes[ci].side;
        let b_n = self.n_buckets();
        let tot: f64 = (0..b_n).map(|b| n.hist[self.hidx(side, b)] as f64).sum();
        let mut out = Vec::new();
        for b in 0..b_n {
            let h = n.hist[self.hidx(side, b)];
            if h > 0 {
                let mut m = n.clone();
                m.hist[self.hidx(side, b)] -= 1;
                out.push((m, h as f64 / tot));
            }
        }
        out
    }

    /// Omen of Whittling: remove the lowest-level removable mod (ties uniform), optionally on one
    /// side only (Erasure omen) [GUESS: the omens combine]. Fractured mods are never removed.
    pub fn whittle_dist(&self, s: &State, side: Option<Side>) -> Dist {
        let ab = self.abyss(s);
        // Candidates: (bucket, resulting states with weights).
        let mut cands: Vec<(usize, Dist)> = Vec::new();
        for i in 0..self.targets.len() {
            if s.tgt[i] == ABSENT
                || self.target_locked(s, i)
                || !side.is_none_or(|x| x == self.target_side(i))
            {
                continue;
            }
            let mut n = s.clone();
            self.remove_target(&mut n, i);
            if ab == Abyss::Target(i) {
                n.abyss = NO_ABYSS;
            }
            cands.push((s.tgt_lvl[i] as usize, vec![(n, 1.0)]));
        }
        for sd in [Side::Prefix, Side::Suffix] {
            if !side.is_none_or(|x| x == sd) {
                continue;
            }
            // Removable junk counts per class on this side.
            let plain: Vec<(usize, f64)> = (0..self.classes.len())
                .filter(|&ci| self.classes[ci].side == sd)
                .map(|ci| {
                    (
                        ci,
                        (s.junk[ci] - self.class_locked(s, ci) - u8::from(ab == Abyss::Class(ci)))
                            as f64,
                    )
                })
                .filter(|x| x.1 > 0.0)
                .collect();
            let ptot: f64 = plain.iter().map(|x| x.1).sum();
            for b in 0..self.n_buckets() {
                let h = s.hist[self.hidx(sd, b)];
                if h == 0 {
                    continue;
                }
                let d: Dist = plain
                    .iter()
                    .map(|&(ci, k)| {
                        let mut n = s.clone();
                        self.remove_junk(&mut n, ci);
                        n.hist[self.hidx(sd, b)] -= 1;
                        (n, h as f64 * k / ptot)
                    })
                    .collect();
                cands.push((b, d));
            }
        }
        match ab {
            Abyss::Exclusive(x) | Abyss::ExclusiveFamily(x, _) if side.is_none_or(|y| y == x) => {
                let mut n = s.clone();
                n.abyss = NO_ABYSS;
                cands.push((self.bucket(EXCLUSIVE_LEVEL), vec![(n, 1.0)]));
            }
            Abyss::Mark(x) if side.is_none_or(|y| y == x) => {
                let mut n = s.clone();
                n.abyss = NO_ABYSS;
                cands.push((self.bucket(MARK_LEVEL), vec![(n, 1.0)]));
            }
            _ => {}
        }
        // Forgemarks count as level 1, like the Mark [GUESS].
        let marks = self.without_a_mark(s, side).into_iter();
        cands.extend(marks.map(|x| (self.bucket(MARK_LEVEL), vec![x])));
        let Some(low) = cands.iter().map(|c| c.0).min() else {
            return Vec::new();
        };
        normalize(
            cands
                .into_iter()
                .filter(|c| c.0 == low)
                .flat_map(|c| c.1)
                .collect(),
        )
    }

    /// The item without one of the Forgemarks that wait for the reforge, with the number of marks.
    pub(super) fn without_a_mark(&self, s: &State, side: Option<Side>) -> Dist {
        let mut out = Vec::new();
        for sd in [Side::Prefix, Side::Suffix] {
            for grade in 0..MARK_GRADES.len() {
                let k = s.marks(sd, grade);
                if k > 0 && side.is_none_or(|x| x == sd) {
                    let mut n = s.clone();
                    n.pending[sd as usize] -= 1 << (2 * grade);
                    out.push((n, k as f64));
                }
            }
        }
        out
    }
}
