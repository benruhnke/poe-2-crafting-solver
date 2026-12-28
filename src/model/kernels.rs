//! The steps that actions consist of: adding, removing and marking mods.

use super::state::{merge, normalize};
use super::{
    ABSENT, Abyss, BAD, Counts, Dist, GOOD, LevelFilter, MARK_GRADES, Markable, Model, NO_ABYSS,
    NO_FRACTURE, Rarity, Slot, State, TWO_CRAFTED,
};
use crate::data::Side;
use smallvec::smallvec;

impl Model {
    /// Record that the mod with this code (see `State::crafted`) was crafted.
    pub(super) fn set_crafted(&self, s: &mut State, code: usize) {
        if self.crafted_limit && s.crafted != TWO_CRAFTED {
            s.crafted = code as u8;
        }
    }

    /// Take one mod of junk class `ci` off the item (not its level). A crafted junk mod is alone in
    /// its class, so it is gone once the class is empty.
    pub(super) fn remove_junk(&self, s: &mut State, ci: usize) {
        s.junk[ci] -= 1;
        if s.junk[ci] == 0 && s.crafted as usize == 1 + self.targets.len() + ci {
            s.crafted = 0;
        }
    }

    pub(super) fn remove_target(&self, n: &mut State, i: usize) {
        n.tgt[i] = ABSENT;
        n.tgt_lvl[i] = 0;
        if n.crafted as usize == i + 1 {
            n.crafted = 0;
        }
    }

    /// ADD one random mod (weighted draw over the filtered pool). Empty if nothing can be added.
    pub fn add_dist(&self, s: &State, f: LevelFilter, side: Option<Side>) -> Dist {
        let full = [Side::Prefix, Side::Suffix].map(|x| self.room(s, x) == 0);
        let mut out: Dist = Vec::new();
        let blocked = self.blocked_groups(s);
        for (i, t) in self.targets.iter().enumerate() {
            let gside = self.target_side(i);
            if s.tgt[i] != ABSENT
                || self.is_special(i)
                || blocked.contains(&t.group)
                || side.is_some_and(|x| x != gside)
                || full[gside as usize]
            {
                continue;
            }
            let tiers = match self.similar_weight(s, i, f) {
                Some(x) if !x.first => continue,
                Some(x) => {
                    let n = x.number as f64;
                    let both = [(true, 0, n * x.weight.0), (false, 0, n * x.weight.1)];
                    both.into_iter().filter(|t| t.2 > 0.0).collect()
                }
                None => self.target_tiers(i, f),
            };
            for (good, b, w) in tiers {
                let mut n = s.clone();
                n.tgt[i] = if good { GOOD } else { BAD };
                n.tgt_lvl[i] = b as u8;
                out.push((n, w));
            }
        }
        for (ci, c) in self.classes.iter().enumerate() {
            let free = c.groups.len() - s.junk[ci] as usize;
            if free == 0
                || self.class_blocked(&blocked, ci)
                || side.is_some_and(|x| x != c.side)
                || full[c.side as usize]
            {
                continue;
            }
            let w = self.class_free_weight(ci, f, s.junk[ci] as usize);
            if w > 0.0 {
                for (b, q) in self.class_bucket_props(ci, f).into_iter().enumerate() {
                    if q > 0.0 {
                        let mut n = s.clone();
                        n.junk[ci] += 1;
                        n.hist[self.hidx(c.side, b)] += 1;
                        out.push((n, w * q));
                    }
                }
            }
        }
        normalize(out)
    }

    /// REMOVE one mod uniformly among the removable mods on the allowed side(s). Fractured mods
    /// are never removed. With `desecrated_only` (Omen of Light) only the desecrated mod can go.
    pub fn remove_dist(&self, s: &State, side: Option<Side>, desecrated_only: bool) -> Dist {
        let mut out: Dist = Vec::new();
        let ab = self.abyss(s);
        let clear_abyss = |mut n: State| {
            n.abyss = NO_ABYSS;
            n
        };
        for i in 0..self.targets.len() {
            if self.target_locked(s, i)
                || s.tgt[i] == ABSENT
                || !side.is_none_or(|x| x == self.target_side(i))
            {
                continue;
            }
            let is_desec = ab == Abyss::Target(i);
            if desecrated_only && !is_desec {
                continue;
            }
            let mut n = s.clone();
            self.remove_target(&mut n, i);
            out.push((if is_desec { clear_abyss(n) } else { n }, 1.0));
        }
        for (ci, c) in self.classes.iter().enumerate() {
            if !side.is_none_or(|x| x == c.side) {
                continue;
            }
            let desec_here = u8::from(ab == Abyss::Class(ci));
            let plain = s.junk[ci] - self.class_locked(s, ci) - desec_here;
            if plain > 0 && !desecrated_only {
                let mut n = s.clone();
                self.remove_junk(&mut n, ci);
                for (m, q) in self.take_junk_level(&n, ci) {
                    out.push((m, plain as f64 * q));
                }
            }
            if desec_here > 0 {
                let mut n = s.clone();
                self.remove_junk(&mut n, ci);
                out.push((clear_abyss(n), 1.0));
            }
        }
        match ab {
            Abyss::Exclusive(x) | Abyss::ExclusiveFamily(x, _) if side.is_none_or(|y| y == x) => {
                out.push((clear_abyss(s.clone()), 1.0))
            }
            Abyss::Mark(x) if !desecrated_only && side.is_none_or(|y| y == x) => {
                out.push((clear_abyss(s.clone()), 1.0))
            }
            _ => {}
        }
        if !desecrated_only {
            out.extend(self.without_a_mark(s, side));
        }
        normalize(out)
    }

    /// Take `count` unwanted mods off `side`, as a player placing Forgemarks would choose them:
    /// bad-tier targets first (they block a target group), then a desecration-only mod or the
    /// Mark, then junk, lightest class first (heavy junk groups that stay on the item are
    /// excluded from the draw, which helps the targets). Good targets are never marked. Empty if
    /// the side has fewer unwanted mods. Desecrated mods and the Mark can be marked [GUESS].
    pub(super) fn unmark_dist(&self, s: &State, side: Side, count: usize) -> Dist {
        let mut n = s.clone();
        let mut left = count;
        for i in 0..self.targets.len() {
            if left > 0 && s.tgt[i] == BAD && self.target_side(i) == side {
                if self.abyss(&n) == Abyss::Target(i) {
                    n.abyss = NO_ABYSS;
                }
                self.remove_target(&mut n, i);
                left -= 1;
            }
        }
        if left > 0
            && matches!(self.abyss(&n), Abyss::Exclusive(x) | Abyss::ExclusiveFamily(x, _) | Abyss::Mark(x) if x == side)
        {
            n.abyss = NO_ABYSS;
            left -= 1;
        }
        let mut order: Vec<usize> = (0..self.classes.len())
            .filter(|&ci| self.classes[ci].side == side)
            .collect();
        order.sort_by(|&a, &b| {
            self.class_mark_weight(a)
                .total_cmp(&self.class_mark_weight(b))
        });
        let mut d = vec![(n, 1.0)];
        for ci in order {
            while left > 0 && d[0].0.junk[ci] > 0 {
                // All branches share the same junk counts; they differ only in `hist`.
                let mut next = Vec::new();
                for (mut x, p) in d {
                    self.remove_junk(&mut x, ci);
                    if self.abyss(&x) == Abyss::Class(ci) {
                        x.abyss = NO_ABYSS; // the desecrated junk mod is not in the histogram
                        next.push((x, p));
                    } else {
                        next.extend(
                            self.take_junk_level(&x, ci)
                                .into_iter()
                                .map(|(y, q)| (y, p * q)),
                        );
                    }
                }
                d = merge(next);
                left -= 1;
            }
        }
        // Last, mods that a flux could still turn into a wanted one.
        for &i in &self.helpers {
            if left > 0 && d[0].0.tgt[i] == GOOD && self.target_side(i) == side {
                for (x, _) in &mut d {
                    if self.abyss(x) == Abyss::Target(i) {
                        x.abyss = NO_ABYSS;
                    }
                    self.remove_target(x, i);
                }
                left -= 1;
            }
        }
        if left > 0 { Vec::new() } else { d }
    }

    /// Put a Forgemark on one mod without a reforge. Empty if the item has no such mod.
    pub(super) fn forgemark_dist(&self, s: &State, on: Markable, min_level: u32) -> Dist {
        let grade = MARK_GRADES.iter().position(|&x| x == min_level);
        let grade = grade.expect("a grade of Forgemarks");
        if s.rarity == Rarity::Normal || self.has_fracture(s) {
            return Vec::new();
        }
        let mut n = s.clone();
        let (side, d) = match on {
            Markable::LowTier(group) => {
                let bad = self.target_of_group(group).filter(|&i| s.tgt[i] == BAD);
                let Some(i) = bad else {
                    return Vec::new();
                };
                if self.abyss(s) == Abyss::Target(i) {
                    n.abyss = NO_ABYSS;
                }
                self.remove_target(&mut n, i);
                (self.target_side(i), vec![(n, 1.0)])
            }
            Markable::Desecrated => {
                n.abyss = NO_ABYSS;
                let side = match self.abyss(s) {
                    Abyss::None | Abyss::Target(_) => return Vec::new(),
                    Abyss::Class(ci) => {
                        self.remove_junk(&mut n, ci);
                        self.classes[ci].side
                    }
                    Abyss::Exclusive(x) | Abyss::ExclusiveFamily(x, _) | Abyss::Mark(x) => x,
                };
                (side, vec![(n, 1.0)])
            }
            Markable::Crafted => {
                let nt = self.targets.len();
                if s.crafted == TWO_CRAFTED || s.crafted as usize <= nt {
                    return Vec::new();
                }
                let ci = s.crafted as usize - 1 - nt;
                self.remove_junk(&mut n, ci);
                n.crafted = 0;
                (self.classes[ci].side, self.take_junk_level(&n, ci))
            }
        };
        let marked = d.into_iter().filter_map(|(mut x, p)| {
            let fits = x.add_mark(side, grade);
            fits.then_some((x, p))
        });
        marked.collect()
    }

    /// ADD one random mod on `side` that is fractured right away (a revealed Forgemark).
    pub(super) fn add_locked_dist(&self, s: &State, f: LevelFilter, side: Side) -> Dist {
        let mut d = self.add_dist(s, f, Some(side));
        for (n, _) in &mut d {
            let k = match (0..s.tgt.len()).find(|&i| n.tgt[i] != s.tgt[i]) {
                Some(i) => i,
                None => {
                    s.tgt.len()
                        + (0..s.junk.len())
                            .find(|&ci| n.junk[ci] != s.junk[ci])
                            .expect("a mod was added")
                }
            };
            n.locked[k] += 1;
            n.hist.clone_from(&s.hist); // fractured junk is not removable
        }
        merge(d)
    }

    /// ADD one random mod of these groups that is fractured right away (a revealed Bloodmark). Their
    /// weights are unknown, so all are equally likely.
    pub(super) fn add_bloodforged_dist(&self, s: &State, groups: &[usize]) -> Dist {
        let blocked = self.blocked_groups(s);
        let mut out: Dist = Vec::new();
        for g in groups {
            let level = self.pool.groups[*g].tiers[0].level;
            if level > self.ilvl || blocked.contains(g) {
                continue;
            }
            let mut n = s.clone();
            let code = match self.slot_of_group[*g] {
                Slot::Target(i) => {
                    n.tgt[i] = GOOD;
                    n.tgt_lvl[i] = self.bucket(level) as u8;
                    i
                }
                Slot::Class(ci) => {
                    assert!(ci != usize::MAX, "a bloodforged mod without a junk class");
                    n.junk[ci] += 1;
                    self.targets.len() + ci
                }
            };
            n.locked[code] += 1;
            out.push((n, 1.0));
        }
        merge(normalize(out))
    }

    /// Fracture a mod that is on the item; `code` = target, or number of targets + junk class.
    fn lock(&self, s: &mut State, code: usize) {
        if s.locked.is_empty() {
            s.locked = smallvec![0; self.targets.len() + self.classes.len()];
            if s.frac != NO_FRACTURE {
                s.locked[s.frac as usize - 1] = 1;
                s.frac = NO_FRACTURE;
            }
        }
        s.locked[code] += 1;
        self.normalize_locked(s);
    }

    /// A single fractured mod is stored in `frac`, however it was fractured.
    pub(super) fn normalize_locked(&self, s: &mut State) {
        if s.locked.iter().sum::<u8>() == 1 {
            s.frac = 1 + s.locked.iter().position(|&k| k == 1).unwrap() as u8;
            s.locked = Counts::new();
        }
    }

    /// Add the mod of a Perfect Essence.
    pub(super) fn with_crafted(&self, s: &State, group: usize, level: u32) -> State {
        let mut n = s.clone();
        let fractured = self.pool.groups[group].always_fractured();
        let code = match self.slot_of_group[group] {
            Slot::Target(i) => {
                n.tgt[i] = if level >= self.targets[i].min_level {
                    GOOD
                } else {
                    BAD
                };
                n.tgt_lvl[i] = self.target_bucket(i, level) as u8;
                i
            }
            Slot::Class(ci) => {
                n.junk[ci] += 1;
                if !fractured {
                    let h = self.hidx(self.pool.groups[group].side, self.bucket(level));
                    n.hist[h] += 1;
                }
                self.targets.len() + ci
            }
        };
        self.set_crafted(&mut n, 1 + code);
        if fractured {
            self.lock(&mut n, code);
        }
        n
    }
}
