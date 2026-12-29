//! Questions about a state.

use super::state::{merge, normalize};
use super::{
    ABSENT, ALDUR_RUNE, Abyss, BAD, Counts, Dist, FamilyClash, Fractured, GOOD, JEWEL_AFFIXES,
    LevelFilter, Model, NO_ABYSS, NO_FRACTURE, NORMAL_AFFIXES, POOL_RUNE, QUALITY_CAP, Rarity,
    Requirement, SUFFIX_RUNE, Slot, State, TWO_CRAFTED,
};
use crate::data::{Group, Side, Source};
use smallvec::{SmallVec, smallvec};

impl Model {
    /// Is a group on the item? Only for targets and groups with a junk class of their own.
    pub(super) fn group_present(&self, s: &State, g: usize) -> bool {
        match self.slot_of_group[g] {
            Slot::Target(i) => s.tgt[i] != ABSENT,
            Slot::Class(ci) => ci != usize::MAX && s.junk[ci] > 0,
        }
    }

    /// Highest quality the item can have, in percent.
    pub fn max_quality(&self, s: &State) -> u32 {
        let bonus = |(g, x): (usize, &Group)| {
            if x.max_quality > 0 && self.group_present(s, g) {
                x.max_quality
            } else {
                0
            }
        };
        let raised: u32 = self.pool.groups.iter().enumerate().map(bonus).sum();
        (self.options.max_quality + raised).min(QUALITY_CAP)
    }

    /// Is a regular group of a clash on the item?
    pub(super) fn clash_present(&self, s: &State, c: &FamilyClash) -> bool {
        c.groups.iter().any(|&g| self.group_present(s, g))
    }

    /// Groups that can't be added because the item has another mod of their family. Such a group
    /// is a target or has a junk class of its own.
    pub(super) fn blocked_groups(&self, s: &State) -> SmallVec<[usize; 4]> {
        let mut out = SmallVec::new();
        if let Abyss::ExclusiveFamily(_, k) = self.abyss(s) {
            out.extend_from_slice(&self.clashes[k].groups);
        }
        for (g, others) in &self.conflicts {
            if others.iter().any(|&o| self.group_present(s, o)) {
                out.push(*g);
            }
        }
        if s.runes & POOL_RUNE == 0 {
            out.extend_from_slice(&self.rune_groups);
        }
        out
    }

    /// Does this junk class consist of blocked groups? Groups are only blocked one by one if they
    /// have a class of their own.
    pub(super) fn class_blocked(&self, blocked: &[usize], ci: usize) -> bool {
        !blocked.is_empty() && self.classes[ci].groups().all(|g| blocked.contains(&g))
    }

    /// Is the target a mod that no random draw gives?
    pub(super) fn is_special(&self, i: usize) -> bool {
        let source = self.pool.groups[self.targets[i].group].source;
        !matches!(source, Source::Normal | Source::Rune(_))
    }

    fn is_bloodforged(&self, i: usize) -> bool {
        self.pool.groups[self.targets[i].group].source == Source::Bloodforged
    }

    /// Can one fractured junk mod make the target impossible? Needed for `with_merged_dead_states`.
    pub fn junk_can_be_fatal(&self) -> bool {
        self.dead_example().is_some()
    }

    /// Built with `with_explored_picks`, so it needs `set_pick_values`?
    pub fn uses_pick_values(&self) -> bool {
        self.explore_picks
    }

    /// True if the item already has as many crafted mods (the Mark included) as it may have.
    pub(super) fn crafted_blocked(&self, s: &State) -> bool {
        self.crafted_limit
            && s.crafted != TWO_CRAFTED
            && (s.crafted != 0 || matches!(self.abyss(s), Abyss::Mark(_)))
    }

    pub fn start(&self) -> State {
        State {
            rarity: Rarity::Normal,
            tgt: smallvec![ABSENT; self.targets.len()],
            junk: smallvec![0; self.classes.len()],
            frac: NO_FRACTURE,
            abyss: NO_ABYSS,
            tgt_lvl: smallvec![0; self.targets.len()],
            hist: smallvec![0; 2 * self.n_buckets()],
            crafted: 0,
            locked: Counts::new(),
            pending: [0; 2],
            runes: 0,
        }
    }

    /// Is this target mod fractured?
    pub fn target_locked(&self, s: &State, i: usize) -> bool {
        self.fractured(s) == Fractured::Target(i) || s.locked.get(i).is_some_and(|&k| k > 0)
    }

    /// Number of fractured mods in a junk class.
    pub fn class_locked(&self, s: &State, ci: usize) -> u8 {
        u8::from(self.fractured(s) == Fractured::Class(ci))
            + s.locked.get(self.targets.len() + ci).copied().unwrap_or(0)
    }

    /// Does the item have any fractured mod? Then it can be neither fractured nor Forgemarked.
    /// Affix slots on a side. What the base adds or takes away applies to the limit of each rarity:
    /// with +2 prefixes and -2 suffixes, a Magic item has 3 and 0, a Rare one 5 and 1.
    pub fn capacity(&self, rarity: Rarity, side: Side) -> usize {
        let rare = self.options.max_affixes[side as usize];
        let normal = if self.options.jewel {
            JEWEL_AFFIXES
        } else {
            NORMAL_AFFIXES
        };
        match rarity {
            Rarity::Normal => 0,
            Rarity::Magic => (1 + rare).saturating_sub(normal[side as usize]),
            Rarity::Rare => rare,
        }
    }

    /// The same with the runes in the item's sockets.
    pub fn capacity_with(&self, rarity: Rarity, side: Side, runes: u8) -> usize {
        let more = rarity != Rarity::Normal && side == Side::Suffix && runes & SUFFIX_RUNE != 0;
        self.capacity(rarity, side) + usize::from(more)
    }

    /// Affix slots on a side of a Rare item with every rune that is offered, but without the mods of
    /// `Group::more_affixes`.
    pub fn most_affixes(&self, side: Side) -> usize {
        let more = side == Side::Suffix && self.suffix_rune;
        self.options.max_affixes[side as usize] + usize::from(more)
    }

    /// Combinations of mods that a Rare item can have, wanted ones at a good or at a too low tier.
    /// The number of states grows with it.
    pub fn mod_kinds(&self) -> usize {
        let side = |side: Side| {
            // By number of mods.
            let mut kinds = vec![0; self.most_affixes(side) + 1];
            kinds[0] = 1;
            let mut add = |size: usize, each: fn(usize) -> usize| {
                let old = kinds.clone();
                for (n, k) in kinds.iter_mut().enumerate() {
                    *k = (0..=n.min(size)).map(|x| each(x) * old[n - x]).sum();
                }
            };
            let counted = |i: &usize| self.interchangeable.iter().any(|x| x.contains(i));
            let single = (0..self.targets.len()).filter(|i| !counted(i));
            let sets = self.interchangeable.iter().cloned();
            for set in sets.chain(single.map(|i| vec![i])) {
                if self.target_side(set[0]) == side {
                    add(set.len(), |x| x + 1);
                }
            }
            for c in self.classes.iter().filter(|c| c.side == side) {
                add(c.units.len(), |_| 1);
            }
            kinds.iter().sum::<usize>()
        };
        side(Side::Prefix) * side(Side::Suffix)
    }

    /// Affix slots on a side of this item.
    pub fn slots(&self, s: &State, side: Side) -> usize {
        self.slots_of(s, s.rarity, side)
    }

    /// The same if the item had this rarity.
    fn slots_of(&self, s: &State, rarity: Rarity, side: Side) -> usize {
        let present = self
            .room_groups
            .iter()
            .filter(|&&g| self.group_present(s, g));
        let more = present.map(|&g| self.pool.groups[g].more_affixes[side as usize]);
        self.capacity_with(rarity, side, s.runes) + more.sum::<usize>()
    }

    /// The most affix slots that a side of this item can ever have. A mod that makes room is
    /// fractured, so its choice of a side is final.
    fn most_slots(&self, s: &State, side: Side) -> usize {
        let more = |g: &usize| self.pool.groups[*g].more_affixes[side as usize];
        let present = |g: &&usize| self.group_present(s, **g);
        let known = self.room_groups.iter().find(present).map(more);
        let possible = || self.room_groups.iter().map(more).max().unwrap_or(0);
        self.most_affixes(side) + known.unwrap_or_else(possible)
    }

    /// Free affix slots on a side.
    pub(super) fn room(&self, s: &State, side: Side) -> usize {
        self.slots(s, side).saturating_sub(self.count(s, side))
    }

    pub fn has_fracture(&self, s: &State) -> bool {
        s.frac != NO_FRACTURE || !s.locked.is_empty()
    }

    /// True if the target can no longer be reached: fractured bad-tier targets leave a requirement
    /// with too few members, or fractured mods that don't help take slots that are needed. A
    /// bloodforged target has to come before any other fractured mod, or together with it.
    pub fn is_dead(&self, s: &State) -> bool {
        if !self.has_fracture(s) {
            return false;
        }
        let locked = |i: usize, tier: u8| s.tgt[i] == tier && self.target_locked(s, i);
        // Per side: slots needed by the requirements, slots wasted on useless fractured mods.
        let (mut needed, mut wasted) = (self.open, [0; 2]);
        for r in &self.requirements {
            let side = self.target_side(r.members[0]) as usize;
            // A rune of Aldur does not transform fractured mods.
            let useless =
                |i: usize| locked(i, BAD) || locked(i, GOOD) && self.before_aldur.contains(&i);
            let bad = r.members.iter().filter(|&&i| useless(i)).count();
            let good = r.members.iter().filter(|&&i| locked(i, GOOD)).count();
            let good = good
                - r.members
                    .iter()
                    .filter(|&&i| useless(i) && s.tgt[i] == GOOD)
                    .count();
            // An item with a fractured mod can't get a Bloodmark any more.
            let too_late = |i: &&usize| s.tgt[**i] == ABSENT && self.is_bloodforged(**i);
            let too_late = r.members.iter().filter(too_late).count();
            if r.members.len() - bad - too_late < r.count {
                return true;
            }
            needed[side] += r.count;
            wasted[side] += bad + good.saturating_sub(r.count);
        }
        for (ci, c) in self.classes.iter().enumerate() {
            wasted[c.side as usize] += self.class_locked(s, ci) as usize;
        }
        for &i in self.helpers.iter().filter(|&&i| self.target_locked(s, i)) {
            wasted[self.target_side(i) as usize] += 1;
        }
        let sides = [Side::Prefix, Side::Suffix].into_iter();
        let mut sides = sides.map(|x| (x as usize, self.most_slots(s, x)));
        sides.any(|(side, most)| needed[side] + wasted[side] > most)
    }

    /// Junk class of a group; `None` for targets and for groups that can't roll at this item level.
    pub fn class_of_group(&self, group: usize) -> Option<usize> {
        match self.slot_of_group[group] {
            Slot::Class(ci) if ci != usize::MAX => Some(ci),
            _ => None,
        }
    }

    /// The interchangeable targets that `i` belongs to.
    pub fn twins(&self, i: usize) -> Option<&[usize]> {
        self.interchangeable
            .iter()
            .find(|set| set.contains(&i))
            .map(|set| &set[..])
    }

    /// An item with only target `i`, at the lowest good tier.
    fn only_target(&self, rarity: Rarity, i: usize) -> Option<State> {
        let t = &self.targets[i];
        let tiers = &self.pool.groups[t.group].tiers;
        let good = tiers.iter().find(|x| x.level >= t.min_level)?;
        let mut s = self.start();
        s.rarity = rarity;
        s.tgt[i] = GOOD;
        s.tgt_lvl[i] = self.target_bucket(i, good.level) as u8;
        Some(s)
    }

    /// Adds a random unwanted mod to an item with the wanted mods `tgt`. `None` if there is none.
    fn add_unwanted(&self, d: Dist, side: Option<Side>) -> Option<Dist> {
        let mut out = Vec::new();
        for (s, p) in d {
            let mut new = self.add_dist(&s, LevelFilter::NONE, side);
            new.retain(|(x, _)| x.tgt == s.tgt && self.total_mods(x) > self.total_mods(&s));
            if new.is_empty() {
                return None;
            }
            out.extend(normalize(new).into_iter().map(|(x, q)| (x, p * q)));
        }
        Some(merge(out))
    }

    /// A Magic item with target `i` at the lowest good tier and one unwanted mod.
    pub fn magic_with_unwanted(&self, i: usize) -> Option<Dist> {
        let magic = self.only_target(Rarity::Magic, i)?;
        let d = self.add_unwanted(vec![(magic, 1.0)], None)?;
        Some(self.projected(d))
    }

    /// A Rare item with target `i` fractured at the lowest good tier, and this many random unwanted
    /// prefixes and suffixes. `None` if they don't fit.
    pub fn fractured_start(&self, i: usize, unwanted: [usize; 2]) -> Option<Dist> {
        let mut s = self.only_target(Rarity::Rare, i)?;
        s.frac = self.encode_fractured(Fractured::Target(i));
        let mut d = vec![(s, 1.0)];
        for side in [Side::Prefix, Side::Suffix] {
            if self.room(&d[0].0, side) < unwanted[side as usize] {
                return None;
            }
            for _ in 0..unwanted[side as usize] {
                d = self.add_unwanted(d, Some(side))?;
            }
        }
        Some(self.projected(d))
    }

    pub fn target_of_group(&self, group: usize) -> Option<usize> {
        self.targets.iter().position(|t| t.group == group)
    }

    /// Order in which `Op::Reforge` marks junk mods: lowest first.
    pub fn class_mark_weight(&self, ci: usize) -> f64 {
        self.class_free_weight(ci, LevelFilter::NONE, 0) / self.classes[ci].units.len() as f64
    }

    pub fn is_success(&self, s: &State) -> bool {
        let ready = |i: usize| s.tgt[i] == GOOD && !self.before_aldur.contains(&i);
        s.runes & ALDUR_RUNE != 0 || self.all_met(ready) && self.enough_open(s)
    }

    /// Are the slots empty that must stay open? A Magic item counts as the Rare one it can become.
    fn enough_open(&self, s: &State) -> bool {
        [Side::Prefix, Side::Suffix]
            .into_iter()
            .all(|x| self.fits_open(s, x))
    }

    /// The same for one side.
    pub fn fits_open(&self, s: &State, side: Side) -> bool {
        let open = self.open[side as usize];
        open == 0 || self.count(s, side) + open <= self.slots_of(s, Rarity::Rare, side)
    }

    /// Would a rune of Aldur finish the item now? It transforms every mod that is not fractured.
    pub fn aldur_finishes(&self, s: &State) -> bool {
        let ready = |i: usize| {
            s.tgt[i] == GOOD
                && if self.target_locked(s, i) {
                    !self.before_aldur.contains(&i)
                } else {
                    !self.lost_to_aldur.contains(&i)
                }
        };
        s.rarity == Rarity::Rare
            && !self.before_aldur.is_empty()
            && self.all_met(ready)
            && self.enough_open(s)
    }

    fn all_met(&self, ready: impl Fn(usize) -> bool) -> bool {
        let count = |r: &Requirement| r.members.iter().filter(|&&i| ready(i)).count();
        self.requirements.iter().all(|r| count(r) >= r.count)
    }

    /// The source of the mods that `Op::PoolRune` adds.
    pub fn pool_rune(&self) -> Option<Source> {
        self.rune_groups
            .first()
            .map(|&g| self.pool.groups[g].source)
    }

    /// Does a flux only need this target to make another one?
    pub fn is_helper(&self, i: usize) -> bool {
        self.helpers.contains(&i)
    }

    /// Does this wanted mod only count once a rune of Aldur has transformed it?
    pub fn is_before_aldur(&self, i: usize) -> bool {
        self.before_aldur.contains(&i)
    }

    pub fn good_count(&self, s: &State, r: &Requirement) -> usize {
        r.members.iter().filter(|&&i| s.tgt[i] == GOOD).count()
    }

    pub fn target_side(&self, i: usize) -> Side {
        self.pool.groups[self.targets[i].group].side
    }

    /// Number of mods on one side (including exclusive desecrated mods, the Mark and Forgemarks).
    pub fn count(&self, s: &State, side: Side) -> usize {
        let t = (0..self.targets.len())
            .filter(|&i| s.tgt[i] != ABSENT && self.target_side(i) == side)
            .count();
        let j: usize = self
            .classes
            .iter()
            .enumerate()
            .filter(|(_, c)| c.side == side)
            .map(|(ci, _)| s.junk[ci] as usize)
            .sum();
        let extra = match self.abyss(s) {
            Abyss::Exclusive(x) | Abyss::ExclusiveFamily(x, _) | Abyss::Mark(x) if x == side => 1,
            _ => 0,
        };
        t + j + extra + s.marks_on(side)
    }

    /// Can a Lock be used with a way to clear the foresight again? A Divine Orb needs a mod.
    pub fn can_lock(&self, s: &State) -> bool {
        s.rarity != Rarity::Normal
            && self.total_mods(s) > 0
            && !self.is_dead(s)
            && !self.is_success(s)
    }

    pub fn total_mods(&self, s: &State) -> usize {
        self.count(s, Side::Prefix) + self.count(s, Side::Suffix)
    }
}
