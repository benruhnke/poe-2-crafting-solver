//! The result of each action.

use super::state::{merge, normalize};
use super::{
    ABSENT, ALDUR_RUNE, Abyss, BAD, Conversion, Dist, Fractured, GOOD, LevelFilter, MARK_GRADES,
    Marks, Model, NO_ABYSS, Op, POOL_RUNE, Rarity, SUFFIX_RUNE, Slot, State, TWO_CRAFTED,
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
        let dist = self.result(s, op).filter(|d| !d.is_empty())?;
        let projected = dist.into_iter().map(|(x, p)| (self.project(x), p));
        Some(merge(projected.collect()))
    }

    /// `apply`, before states that the model doesn't tell apart are merged. The result can be empty if
    /// the operation cannot be used.
    fn result(&self, s: &State, op: &Op) -> Option<Dist> {
        // With this rarity afterwards, for actions that need `from`.
        let upgraded = |from: Rarity, to: Rarity| {
            let mut n = s.clone();
            n.rarity = to;
            (s.rarity == from).then_some(n)
        };
        let rare = s.rarity == Rarity::Rare;
        match *op {
            Op::Transmute(f) => {
                Some(self.add_dist(&upgraded(Rarity::Normal, Rarity::Magic)?, f, None))
            }
            Op::Augment(f) => (s.rarity == Rarity::Magic).then(|| self.add_dist(s, f, None)),
            Op::Regal(f) => Some(self.add_dist(&upgraded(Rarity::Magic, Rarity::Rare)?, f, None)),
            Op::Alchemy => self.alchemy(s),
            Op::Essence { group, level } => self.essence(s, group, level),
            Op::Exalt {
                filter,
                side,
                count,
            } => self.exalt(s, filter, side, count),
            Op::Annul {
                side,
                desecrated_only,
            } => rare.then(|| self.remove_dist(s, side, desecrated_only)),
            Op::Chaos {
                filter,
                side,
                whittle,
            } => self.chaos(s, filter, side, whittle),
            Op::Fracture => self.fracture(s),
            Op::Desecrate {
                min_level,
                side,
                echoes,
                lich,
            } => self.desecrate(s, min_level, side, echoes, lich),
            Op::EssenceOfAbyss { side } => self.essence_of_abyss(s, side),
            Op::PerfectEssence {
                group,
                or,
                level,
                side,
            } => self.perfect_essence(s, group, or, level, side),
            Op::CraftedRune => (rare && self.crafted_blocked(s)).then(|| {
                let mut n = s.clone();
                n.crafted = TWO_CRAFTED;
                vec![(n, 1.0)]
            }),
            Op::Forgemark { on, min_level } => Some(self.forgemark_dist(s, on, min_level)),
            Op::Reforge {
                ref prefix,
                ref suffix,
                ref bloodmark,
            } => self.reforge(s, prefix, suffix, bloodmark),
            Op::PoolRune => self.socket(s, POOL_RUNE),
            Op::SuffixRune => self.suffix_rune.then(|| self.socket(s, SUFFIX_RUNE))?,
            Op::AldurRune => self.aldur_finishes(s).then(|| {
                // One state stands for all items that are finished this way.
                let mut n = self.start();
                n.rarity = Rarity::Rare;
                n.runes = ALDUR_RUNE;
                vec![(n, 1.0)]
            }),
            Op::Flux {
                ref conversions,
                ref not_with,
            } => self.flux(s, conversions, not_with),
            Op::Restart => Some(vec![(self.start(), 1.0)]),
            // What happens depends on the remaining costs: `Mdp::optimize_with_lock`.
            Op::Lock | Op::ClearForesight => None,
        }
    }

    /// Put in a rune that isn't there yet.
    fn socket(&self, s: &State, rune: u8) -> Option<Dist> {
        let mut n = s.clone();
        n.runes |= rune;
        (n != *s).then(|| vec![(n, 1.0)])
    }

    /// Orb of Alchemy: a new Rare item with 4 mods. Fractured ones stay.
    fn alchemy(&self, s: &State) -> Option<Dist> {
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
        Some(d)
    }

    /// An essence for Magic items.
    fn essence(&self, s: &State, group: usize, level: u32) -> Option<Dist> {
        if s.rarity != Rarity::Magic {
            return None;
        }
        let mut r = s.clone();
        r.rarity = Rarity::Rare;
        let side = self.pool.groups[group].side;
        if self.room(&r, side) == 0 || self.blocked_groups(s).contains(&group) {
            return None;
        }
        match self.slot_of_group[group] {
            Slot::Target(i) => {
                if r.tgt[i] != ABSENT {
                    return None;
                }
                r.tgt[i] = if level >= self.targets[i].min_level {
                    GOOD
                } else {
                    BAD
                };
                r.tgt_lvl[i] = self.target_bucket(i, level) as u8;
                self.set_crafted(&mut r, 1 + i);
            }
            Slot::Class(ci) => {
                // In a shared class the state cannot tell whether this very group is present.
                assert!(
                    ci == usize::MAX || self.classes[ci].groups.len() == 1,
                    "essence for '{}': pass this group to Model::with_essences",
                    self.pool.groups[group].name
                );
                if ci == usize::MAX || r.junk[ci] > 0 {
                    return None;
                }
                r.junk[ci] += 1;
                let h = self.hidx(side, self.bucket(level));
                r.hist[h] += 1;
                self.set_crafted(&mut r, 1 + self.targets.len() + ci);
            }
        }
        Some(vec![(r, 1.0)])
    }

    /// Exalted Orb, with the omens for a side, for two mods and for catalysts.
    fn exalt(&self, s: &State, filter: LevelFilter, side: Option<Side>, count: u8) -> Option<Dist> {
        if s.rarity != Rarity::Rare {
            return None;
        }
        // The game refuses the orb unless there is room for all adds: two with Greater
        // Exaltation, on the omen's side if there is a side omen (Ben).
        let room = match side {
            Some(sd) => self.room(s, sd),
            None => self.room(s, Side::Prefix) + self.room(s, Side::Suffix),
        };
        if room < count as usize {
            return None;
        }
        if filter
            .catalyst
            .is_some_and(|c| self.options.catalysts[c].quality > self.max_quality(s))
        {
            return None;
        }
        let first = self.add_dist(s, filter, side);
        if first.is_empty() {
            return None;
        }
        let mut d = first;
        for _ in 1..count {
            d = self.then(d, |x| self.add_dist(x, filter, side));
        }
        Some(d)
    }

    /// Chaos Orb.
    fn chaos(
        &self,
        s: &State,
        filter: LevelFilter,
        side: Option<Side>,
        whittle: bool,
    ) -> Option<Dist> {
        if s.rarity != Rarity::Rare || (whittle && self.options.level_cuts.is_empty()) {
            return None;
        }
        let removed = if whittle {
            self.whittle_dist(s, side)
        } else {
            self.remove_dist(s, side, false)
        };
        if removed.is_empty() {
            return None;
        }
        Some(self.then(removed, |x| self.add_dist(x, filter, None)))
    }

    /// Fracturing Orb.
    fn fracture(&self, s: &State) -> Option<Dist> {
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
        Some(normalize(d))
    }

    /// Essence of the Abyss.
    fn essence_of_abyss(&self, s: &State, side: Option<Side>) -> Option<Dist> {
        if s.rarity != Rarity::Rare || self.abyss(s) != Abyss::None || self.crafted_blocked(s) {
            return None;
        }
        let removed = self.remove_dist(s, side, false);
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
        Some(d)
    }

    /// An essence or alloy for Rare items. `or`: the group of its other mod, if it has two.
    fn perfect_essence(
        &self,
        s: &State,
        group: usize,
        or: Option<usize>,
        level: u32,
        side: Option<Side>,
    ) -> Option<Dist> {
        let blocked = self.blocked_groups(s);
        let refused = |g: &usize| {
            matches!(self.slot_of_group[*g], Slot::Class(usize::MAX))
                || self.group_present(s, *g)
                || blocked.contains(g)
        };
        // A fractured mod would make the Forgemarks on the item useless [GUESS].
        let fractured = self.pool.groups[group].always_fractured();
        if s.rarity != Rarity::Rare
            || fractured && s.has_marks()
            || refused(&group)
            || or.iter().any(refused)
            || self.crafted_blocked(s)
        {
            return None;
        }
        let own = self.pool.groups[group].side;
        // Of two mods, one always fits.
        let full = or.is_none() && self.room(s, own) == 0;
        if full && side.is_some_and(|x| x != own) {
            return None;
        }
        let mut d = Vec::new();
        for (n, p) in self.remove_dist(s, if full { Some(own) } else { side }, false) {
            let mut fits: SmallVec<[usize; 2]> = smallvec![group];
            fits.extend(or);
            fits.retain(|g| self.room(&n, self.pool.groups[*g].side) > 0);
            let p = p / fits.len() as f64;
            d.extend(fits.iter().map(|&g| (self.with_crafted(&n, g, level), p)));
        }
        Some(d)
    }

    /// The bench reforge with Forgemarks and a Bloodmark.
    fn reforge(
        &self,
        s: &State,
        prefix: &Marks,
        suffix: &Marks,
        bloodmark: &[usize],
    ) -> Option<Dist> {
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
        Some(d)
    }

    /// A flux: turns resistances into another one.
    fn flux(&self, s: &State, conversions: &[Conversion], not_with: &[usize]) -> Option<Dist> {
        let on_item = |g: &usize| self.target_of_group(*g).is_some_and(|i| s.tgt[i] != ABSENT);
        if not_with.iter().any(on_item) {
            return None;
        }
        let to = conversions.first().map(|c| c.to)?;
        let j = self.target_of_group(to)?;
        if s.rarity == Rarity::Normal || s.tgt[j] != ABSENT || self.blocked_groups(s).contains(&to)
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
        Some(normalize(d))
    }

    /// A bone, and the choice at the Well of Souls.
    fn desecrate(
        &self,
        s: &State,
        min_level: u32,
        side: Option<Side>,
        echoes: bool,
        lich: Option<usize>,
    ) -> Option<Dist> {
        if s.rarity != Rarity::Rare {
            return None;
        }
        // Where the unrevealed mod goes: state before the reveal, side, probability.
        let (slots, min_level) = match self.abyss(s) {
            Abyss::Mark(side) => {
                // The Mark is replaced; reveal options are culled below 40% of ilvl.
                let mut base = s.clone();
                base.abyss = NO_ABYSS;
                (
                    vec![(base, side, 1.0)],
                    min_level.max(self.mark_min_level()),
                )
            }
            Abyss::None => (self.unrevealed(s, side, min_level), min_level),
            _ => return None, // already desecrated
        };
        // A Lich omen can only be used if that Lich has a mod for the side (Ben);
        // with a random side we require it for every possible side [GUESS].
        if slots.iter().any(|x| !self.lich_available(&x.0, x.1, lich)) {
            return None;
        }
        let f = LevelFilter::min(min_level, true);
        let mut d = Vec::new();
        for (base, side, p) in slots {
            for (pick, q) in self.reveal_picks(&base, side, f, echoes, lich) {
                let after = self.after_reveal(&base, side, pick, f).into_iter();
                d.extend(after.map(|(x, r)| (x, p * q * r)));
            }
        }
        Some(d)
    }

    /// The sides on which a bone can put its mod, on an item without a Mark. A full item loses a mod
    /// first.
    fn unrevealed(&self, s: &State, side: Option<Side>, min_level: u32) -> Vec<(State, Side, f64)> {
        let has_room = |s: &State, x: Side| self.room(s, x) > 0;
        let mut open: Vec<Side> = vec![Side::Prefix, Side::Suffix];
        open.retain(|&x| has_room(s, x));
        if open.is_empty() {
            let removed = self.remove_dist(s, side, false).into_iter();
            return removed
                .map(|(n, p)| {
                    let prefix = has_room(&n, Side::Prefix);
                    (n, if prefix { Side::Prefix } else { Side::Suffix }, p)
                })
                .collect();
        }
        open.retain(|&x| side.is_none_or(|side| side == x));
        // Ben: the side is chosen like an Exalt's, i.e. weighted by the total (filtered) weight of
        // each side's addable pool [GUESS].
        let f = LevelFilter::min(min_level, true);
        let weights: Vec<f64> = open
            .iter()
            .map(|&x| self.side_pool_weight(s, f, x))
            .collect();
        let total: f64 = weights.iter().sum();
        if total <= 0.0 {
            return Vec::new();
        }
        let sides = open.into_iter().zip(weights);
        sides.map(|(x, w)| (s.clone(), x, w / total)).collect()
    }
}
