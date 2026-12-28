//! The result of each action.

use super::state::{merge, normalize};
use super::{
    ABSENT, ALDUR_RUNE, Abyss, BAD, Dist, Fractured, GOOD, LevelFilter, MARK_GRADES, Model,
    NO_ABYSS, Op, POOL_RUNE, Rarity, SUFFIX_RUNE, Slot, State, TWO_CRAFTED,
};
use crate::data::Side;
use smallvec::{SmallVec, smallvec};

impl Model {
    /// Apply an operation. `None` if the operation cannot be used on this state.
    pub fn apply(&self, s: &State, op: &Op) -> Option<Dist> {
        let finished = s.runes & ALDUR_RUNE != 0;
        if (finished || self.is_dead(s)) && !matches!(op, Op::Restart) {
            return None;
        }
        let dist = match op {
            Op::Transmute(f) => {
                if s.rarity != Rarity::Normal {
                    return None;
                }
                let mut m = s.clone();
                m.rarity = Rarity::Magic;
                self.add_dist(&m, *f, None)
            }
            Op::Augment(f) => {
                if s.rarity != Rarity::Magic {
                    return None;
                }
                self.add_dist(s, *f, None)
            }
            Op::Regal(f) => {
                if s.rarity != Rarity::Magic {
                    return None;
                }
                let mut r = s.clone();
                r.rarity = Rarity::Rare;
                self.add_dist(&r, *f, None)
            }
            Op::Alchemy => {
                // Jewels are never Normal, so that state stands for the next one to buy.
                let no_item = self.options.jewel && s.rarity == Rarity::Normal;
                if s.rarity == Rarity::Rare || no_item {
                    return None;
                }
                let mut r = self.start();
                r.rarity = Rarity::Rare;
                if self.has_fracture(s) {
                    for i in (0..self.targets.len()).filter(|&i| self.target_locked(s, i)) {
                        r.tgt[i] = s.tgt[i];
                        r.tgt_lvl[i] = s.tgt_lvl[i];
                    }
                    for ci in 0..self.classes.len() {
                        r.junk[ci] = self.class_locked(s, ci);
                    }
                    r.frac = s.frac;
                    r.locked.clone_from(&s.locked);
                }
                r.runes = s.runes;
                let kept = self.total_mods(&r);
                let mut d = vec![(r, 1.0)];
                for _ in kept..4 {
                    d = self.then(d, |x| self.add_dist(x, LevelFilter::NONE, None));
                }
                d
            }
            Op::Essence { group, level } => {
                if s.rarity != Rarity::Magic {
                    return None;
                }
                let mut r = s.clone();
                r.rarity = Rarity::Rare;
                let side = self.pool.groups[*group].side;
                if self.room(&r, side) == 0 || self.blocked_groups(s).contains(group) {
                    return None;
                }
                match self.slot_of_group[*group] {
                    Slot::Target(i) => {
                        if r.tgt[i] != ABSENT {
                            return None;
                        }
                        r.tgt[i] = if *level >= self.targets[i].min_level {
                            GOOD
                        } else {
                            BAD
                        };
                        r.tgt_lvl[i] = self.target_bucket(i, *level) as u8;
                        self.set_crafted(&mut r, 1 + i);
                    }
                    Slot::Class(ci) => {
                        // In a shared class the state cannot tell whether this very group is present.
                        assert!(
                            ci == usize::MAX || self.classes[ci].groups.len() == 1,
                            "essence for '{}': pass this group to Model::with_essences",
                            self.pool.groups[*group].name
                        );
                        if ci == usize::MAX || r.junk[ci] > 0 {
                            return None;
                        }
                        r.junk[ci] += 1;
                        let h = self.hidx(side, self.bucket(*level));
                        r.hist[h] += 1;
                        self.set_crafted(&mut r, 1 + self.targets.len() + ci);
                    }
                }
                vec![(r, 1.0)]
            }
            Op::Exalt {
                filter,
                side,
                count,
            } => {
                if s.rarity != Rarity::Rare {
                    return None;
                }
                // The game refuses the orb unless there is room for all adds: two with Greater
                // Exaltation, on the omen's side if there is a side omen (Ben).
                let room = match side {
                    Some(sd) => self.room(s, *sd),
                    None => self.room(s, Side::Prefix) + self.room(s, Side::Suffix),
                };
                if room < *count as usize {
                    return None;
                }
                if filter
                    .catalyst
                    .is_some_and(|c| self.options.catalysts[c].quality > self.max_quality(s))
                {
                    return None;
                }
                let first = self.add_dist(s, *filter, *side);
                if first.is_empty() {
                    return None;
                }
                let mut d = first;
                for _ in 1..*count {
                    d = self.then(d, |x| self.add_dist(x, *filter, *side));
                }
                d
            }
            Op::Annul {
                side,
                desecrated_only,
            } => {
                if s.rarity != Rarity::Rare {
                    return None;
                }
                self.remove_dist(s, *side, *desecrated_only)
            }
            Op::Chaos {
                filter,
                side,
                whittle,
            } => {
                if s.rarity != Rarity::Rare || (*whittle && self.options.level_cuts.is_empty()) {
                    return None;
                }
                let removed = if *whittle {
                    self.whittle_dist(s, *side)
                } else {
                    self.remove_dist(s, *side, false)
                };
                if removed.is_empty() {
                    return None;
                }
                self.then(removed, |x| self.add_dist(x, *filter, None))
            }
            Op::Fracture => {
                // Not with Forgemarks on the item [GUESS].
                if s.rarity != Rarity::Rare || self.has_fracture(s) || s.has_marks() {
                    return None;
                }
                let ab = self.abyss(s);
                let mut d = Vec::new();
                let mut fracturable = 0;
                for i in 0..self.targets.len() {
                    if s.tgt[i] != ABSENT && ab != Abyss::Target(i) {
                        let mut n = s.clone();
                        n.frac = self.encode_fractured(Fractured::Target(i));
                        d.push((n, 1.0));
                        fracturable += 1;
                    }
                }
                for ci in 0..self.classes.len() {
                    let k = s.junk[ci] - u8::from(ab == Abyss::Class(ci));
                    if k > 0 {
                        let mut n = s.clone();
                        n.frac = self.encode_fractured(Fractured::Class(ci));
                        // The fractured junk mod leaves the removable-level histogram.
                        for (m, q) in self.take_junk_level(&n, ci) {
                            d.push((m, k as f64 * q));
                        }
                        fracturable += k as usize;
                    }
                }
                if fracturable < 4 {
                    return None; // fewer than 4 fracturable mods
                }
                normalize(d)
            }
            Op::Desecrate {
                min_level,
                side,
                echoes,
                lich,
            } => {
                if s.rarity != Rarity::Rare {
                    return None;
                }
                match self.abyss(s) {
                    Abyss::Mark(ms) => {
                        // The Mark is replaced; reveal options are culled below 40% of ilvl.
                        let mark_min = self.mark_min_level();
                        let f = LevelFilter::min((*min_level).max(mark_min), true);
                        let mut base = s.clone();
                        base.abyss = NO_ABYSS;
                        if !self.lich_available(&base, ms, *lich) {
                            return None;
                        }
                        let mut d = Vec::new();
                        for (pick, p) in self.reveal_picks(&base, ms, f, *echoes, *lich) {
                            d.extend(
                                self.after_reveal(&base, ms, pick, f)
                                    .into_iter()
                                    .map(|(x, q)| (x, p * q)),
                            );
                        }
                        d
                    }
                    Abyss::None => {
                        let f = LevelFilter::min(*min_level, true);
                        // Where does the unrevealed mod go? (state before reveal, side)
                        let mut slots: Vec<(State, Side, f64)> = Vec::new();
                        if self.room(s, Side::Prefix) + self.room(s, Side::Suffix) == 0 {
                            for (n, p) in self.remove_dist(s, *side, false) {
                                let sd = if self.room(&n, Side::Prefix) > 0 {
                                    Side::Prefix
                                } else {
                                    Side::Suffix
                                };
                                slots.push((n, sd, p));
                            }
                        } else {
                            let open: Vec<Side> = [Side::Prefix, Side::Suffix]
                                .into_iter()
                                .filter(|&x| self.room(s, x) > 0)
                                .collect();
                            let open: Vec<Side> = match side {
                                Some(x) if open.contains(x) => vec![*x],
                                Some(_) => vec![],
                                None => open,
                            };
                            // Ben: the side is chosen like an Exalt's, i.e. weighted by the
                            // total (filtered) weight of each side's addable pool [GUESS].
                            let ws: Vec<f64> = open
                                .iter()
                                .map(|&sd| self.side_pool_weight(s, f, sd))
                                .collect();
                            let tot: f64 = ws.iter().sum();
                            for (sd, w) in open.into_iter().zip(ws) {
                                if tot > 0.0 {
                                    slots.push((s.clone(), sd, w / tot));
                                }
                            }
                        }
                        // A Lich omen can only be used if that Lich has a mod for the side (Ben);
                        // with a random side we require it for every possible side [GUESS].
                        if slots.iter().any(|x| !self.lich_available(&x.0, x.1, *lich)) {
                            return None;
                        }
                        let mut d = Vec::new();
                        for (base, sd, p) in slots {
                            for (pick, q) in self.reveal_picks(&base, sd, f, *echoes, *lich) {
                                d.extend(
                                    self.after_reveal(&base, sd, pick, f)
                                        .into_iter()
                                        .map(|(x, r)| (x, p * q * r)),
                                );
                            }
                        }
                        d
                    }
                    _ => return None, // already desecrated
                }
            }
            Op::EssenceOfAbyss { side } => {
                if s.rarity != Rarity::Rare
                    || self.abyss(s) != Abyss::None
                    || self.crafted_blocked(s)
                {
                    return None;
                }
                let removed = self.remove_dist(s, *side, false);
                let mut d = Vec::new();
                for (n, p) in removed {
                    let open: Vec<Side> = [Side::Prefix, Side::Suffix]
                        .into_iter()
                        .filter(|&x| self.room(&n, x) > 0)
                        .collect();
                    let k = open.len() as f64;
                    for sd in open {
                        let mut m = n.clone();
                        m.abyss = self.encode_abyss(Abyss::Mark(sd));
                        d.push((m, p / k));
                    }
                }
                d
            }
            Op::PerfectEssence {
                group,
                or,
                level,
                side,
            } => {
                let blocked = self.blocked_groups(s);
                let refused = |g: &usize| {
                    matches!(self.slot_of_group[*g], Slot::Class(usize::MAX))
                        || self.group_present(s, *g)
                        || blocked.contains(g)
                };
                // A fractured mod would make the Forgemarks on the item useless [GUESS].
                let fractured = self.pool.groups[*group].always_fractured();
                if s.rarity != Rarity::Rare
                    || fractured && s.has_marks()
                    || refused(group)
                    || or.iter().any(refused)
                    || self.crafted_blocked(s)
                {
                    return None;
                }
                let own = self.pool.groups[*group].side;
                // Of two mods, one always fits.
                let full = or.is_none() && self.room(s, own) == 0;
                if full && side.is_some_and(|x| x != own) {
                    return None;
                }
                let mut d = Vec::new();
                for (n, p) in self.remove_dist(s, if full { Some(own) } else { *side }, false) {
                    let mut fits: SmallVec<[usize; 2]> = smallvec![*group];
                    fits.extend(*or);
                    fits.retain(|g| self.room(&n, self.pool.groups[*g].side) > 0);
                    let p = p / fits.len() as f64;
                    d.extend(fits.iter().map(|&g| (self.with_crafted(&n, g, *level), p)));
                }
                d
            }
            Op::CraftedRune => {
                if s.rarity != Rarity::Rare || !self.crafted_blocked(s) {
                    return None;
                }
                let mut n = s.clone();
                n.crafted = TWO_CRAFTED;
                vec![(n, 1.0)]
            }
            Op::Forgemark { on, min_level } => self.forgemark_dist(s, *on, *min_level),
            Op::Reforge {
                prefix,
                suffix,
                bloodmark,
            } => {
                let blood = u8::from(!bloodmark.is_empty());
                if s.rarity == Rarity::Normal
                    || self.has_fracture(s)
                    || prefix.count + suffix.count + blood == 0 && !s.has_marks()
                {
                    return None;
                }
                let sides = [(Side::Prefix, prefix), (Side::Suffix, suffix)];
                // All marked mods leave the item first, then the marks are revealed, the Bloodmark
                // before the Forgemarks.
                let mut d = vec![(s.clone(), 1.0)];
                for (sd, count) in [
                    (Side::Prefix, prefix.count),
                    (Side::Suffix, suffix.count + blood),
                ] {
                    let mut next = Vec::new();
                    for (x, p) in d {
                        next.extend(
                            self.unmark_dist(&x, sd, count as usize)
                                .into_iter()
                                .map(|(y, q)| (y, p * q)),
                        );
                    }
                    d = next;
                }
                for (x, _) in &mut d {
                    x.locked = smallvec![0; self.targets.len() + self.classes.len()];
                    x.pending = [0; 2]; // their slots are filled below
                }
                let mut p_dead = 0.0;
                // `None` = the Bloodmark.
                let blood = (0..blood).map(|_| None);
                let marks = sides.into_iter().flat_map(|(sd, m)| {
                    let grades = MARK_GRADES.into_iter().enumerate();
                    let pending = grades.map(move |(grade, min)| (s.marks(sd, grade), min));
                    let all = pending.chain([(m.count, m.min_level)]);
                    all.flat_map(move |(count, min)| {
                        let f = LevelFilter::min(min, false);
                        (0..count).map(move |_| Some((sd, f)))
                    })
                });
                for mark in blood.chain(marks) {
                    let mut next = Vec::new();
                    for (x, p) in d {
                        let add = match mark {
                            Some((sd, f)) => self.add_locked_dist(&x, f, sd),
                            None => self.add_bloodforged_dist(&x, bloodmark),
                        };
                        if add.is_empty() {
                            return None; // no mod could replace this mark
                        }
                        next.extend(add.into_iter().map(|(y, q)| (y, p * q)));
                    }
                    d = merge(next);
                    // Dead items stay dead, so there is no need to follow them further.
                    if self.dead_state.is_some() {
                        d.retain(|(x, p)| {
                            let dead = self.is_dead(x);
                            if dead {
                                p_dead += p;
                            }
                            !dead
                        });
                    }
                }
                for (x, _) in &mut d {
                    self.normalize_locked(x);
                }
                if let Some(rep) = self.dead_state.as_ref().filter(|_| p_dead > 0.0) {
                    d.push((rep.clone(), p_dead));
                }
                d
            }
            Op::PoolRune | Op::SuffixRune => {
                let rune = if matches!(op, Op::PoolRune) {
                    POOL_RUNE
                } else {
                    SUFFIX_RUNE
                };
                if s.runes & rune != 0 || rune == SUFFIX_RUNE && !self.suffix_rune {
                    return None;
                }
                let mut n = s.clone();
                n.runes |= rune;
                vec![(n, 1.0)]
            }
            Op::AldurRune => {
                if !self.aldur_finishes(s) {
                    return None;
                }
                // One state stands for all items that are finished this way.
                let mut n = self.start();
                n.rarity = Rarity::Rare;
                n.runes = ALDUR_RUNE;
                vec![(n, 1.0)]
            }
            Op::Flux {
                conversions,
                not_with,
            } => {
                let on_item =
                    |g: &usize| self.target_of_group(*g).is_some_and(|i| s.tgt[i] != ABSENT);
                if not_with.iter().any(on_item) {
                    return None;
                }
                let to = conversions.first().map(|c| c.to)?;
                let j = self.target_of_group(to)?;
                if s.rarity == Rarity::Normal
                    || s.tgt[j] != ABSENT
                    || self.blocked_groups(s).contains(&to)
                {
                    return None;
                }
                let mut d = Vec::new();
                for c in conversions {
                    let i = self.target_of_group(c.from)?;
                    if s.tgt[i] == ABSENT || self.target_locked(s, i) {
                        continue;
                    }
                    // Any tier that fits the state: they all become equally good.
                    let level = |g: usize, t: usize| self.pool.groups[g].tiers[t].level;
                    let good = |i: usize, level: u32| level >= self.targets[i].min_level;
                    let fits = |t: &usize| {
                        let level = level(c.from, *t);
                        good(i, level) == (s.tgt[i] == GOOD)
                            && self.target_bucket(i, level) == s.tgt_lvl[i] as usize
                    };
                    let tier = (0..c.tiers.len()).find(fits).expect("a tier per state");
                    let new = level(to, c.tiers[tier]);
                    let mut n = s.clone();
                    let crafted = s.crafted as usize == i + 1;
                    self.remove_target(&mut n, i);
                    n.tgt[j] = if good(j, new) { GOOD } else { BAD };
                    n.tgt_lvl[j] = self.target_bucket(j, new) as u8;
                    if crafted {
                        n.crafted = j as u8 + 1;
                    }
                    if self.abyss(s) == Abyss::Target(i) {
                        n.abyss = self.encode_abyss(Abyss::Target(j));
                    }
                    d.push((n, 1.0));
                }
                normalize(d)
            }
            Op::Restart => vec![(self.start(), 1.0)],
            // What happens depends on the remaining costs: `Mdp::optimize_with_lock`.
            Op::Lock | Op::ClearForesight => return None,
        };
        if dist.is_empty() {
            return None;
        }
        Some(merge(
            dist.into_iter()
                .map(|(x, p)| (self.project(x), p))
                .collect(),
        ))
    }
}
