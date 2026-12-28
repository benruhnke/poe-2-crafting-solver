//! Projected item states and how their parts are encoded.

use super::Model;
use crate::data::Side;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

/// A target requirement: group must be present with a tier of level >= `min_level`.
#[derive(Clone, Debug)]
pub struct TargetMod {
    pub group: usize,
    pub min_level: u32,
    /// Short name for reports, e.g. "flat".
    pub label: String,
}

/// "At least `count` of these targets at a good tier". All members must be on the same side.
#[derive(Clone, Debug)]
pub struct Requirement {
    /// Indices into `Model::targets`.
    pub members: Vec<usize>,
    pub count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rarity {
    Normal,
    Magic,
    Rare,
}

/// Prefixes and suffixes a Rare item has room for, unless its base changes that.
pub const NORMAL_AFFIXES: [usize; 2] = [3, 3];

/// The same for jewels.
pub const JEWEL_AFFIXES: [usize; 2] = [2, 2];

/// Short list of small numbers, stored inline: states are copied millions of times.
pub type Counts = SmallVec<[u8; 24]>;

pub const ABSENT: u8 = 0;

pub const GOOD: u8 = 1;

pub const BAD: u8 = 2;

/// Projected item state.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub rarity: Rarity,
    /// Per target: ABSENT, GOOD or BAD.
    pub tgt: Counts,
    /// Per junk class: number of its groups present (including fractured/desecrated ones).
    pub junk: Counts,
    /// Fractured mod, encoded; use `Model::fractured`.
    pub frac: u8,
    /// Desecrated mod or Abyssal Mark, encoded; use `Model::abyss`.
    pub abyss: u8,
    /// Per target: level bucket of its tier (0 if absent). See `ModelOptions::level_cuts`.
    pub tgt_lvl: Counts,
    /// Level histogram of the *removable* junk mods (not fractured, not desecrated):
    /// index `side * B + bucket`. Without level cuts (B = 1) it only repeats per-side counts.
    pub hist: Counts,
    /// Crafted (essence) mod: 0 = none, otherwise encoded like `frac` (1 + target, or 1 + number of
    /// targets + junk class); `TWO_CRAFTED` = a rune allows a second one, nothing is tracked. Always 0
    /// with `Model::without_crafted_limit`. The Mark counts as crafted too, but lives in `abyss`.
    pub crafted: u8,
    /// Two or more fractured mods (from reforging Forgemarks), indexed [targets.., junk
    /// classes..]: number of fractured mods of that kind (0/1 for targets). Empty if the item has
    /// at most one, which is in `frac`, whether it came from a Fracturing Orb or a reforge.
    pub locked: Counts,
    /// Forgemarks that wait for the reforge, per side; use `State::marks`.
    pub pending: [u8; 2],
    /// What the player socketed: `POOL_RUNE`, `SUFFIX_RUNE`, `ALDUR_RUNE`.
    pub runes: u8,
}

/// Minimum modifier levels of the three grades of Forgemarks: normal, Greater, Perfect.
pub const MARK_GRADES: [u32; 3] = [0, 35, 50];

/// Most Forgemarks of one grade that can wait on one side for the reforge.
pub const MAX_PENDING: u8 = 3;

impl State {
    /// Number of Forgemarks of a grade that wait on a side for the reforge.
    pub fn marks(&self, side: Side, grade: usize) -> u8 {
        self.pending[side as usize] >> (2 * grade) & MAX_PENDING
    }

    pub fn marks_on(&self, side: Side) -> usize {
        let marks = (0..MARK_GRADES.len()).map(|grade| self.marks(side, grade));
        marks.sum::<u8>() as usize
    }

    pub fn has_marks(&self) -> bool {
        self.pending != [0; 2]
    }

    /// Put a Forgemark on a side. False if there is no space for it in the encoding.
    pub fn add_mark(&mut self, side: Side, grade: usize) -> bool {
        let fits = self.marks(side, grade) < MAX_PENDING;
        if fits {
            self.pending[side as usize] += 1 << (2 * grade);
        }
        fits
    }
}

/// `State::runes`: a rune that adds modifiers to the item's pool, like Thrud's Might.
pub const POOL_RUNE: u8 = 1;

/// `State::runes`: Serle's Triumph, one more suffix.
pub const SUFFIX_RUNE: u8 = 2;

/// `State::runes`: one of the four runes of Aldur, which transform elemental mods. Always the last
/// step, so the item is finished.
pub const ALDUR_RUNE: u8 = 4;

pub const NO_FRACTURE: u8 = 0;

/// Modifier level of the Mark of the Abyssal Lord (Ben).
pub const MARK_LEVEL: u32 = 1;

/// Modifier level of desecration-only mods (PoE2DB: 65 for all crossbow/quiver ones).
pub const EXCLUSIVE_LEVEL: u32 = 65;

pub const NO_ABYSS: u8 = 0;

/// `State::crafted` of an item with Astrid's Creativity in a socket.
pub const TWO_CRAFTED: u8 = u8::MAX;

/// Decoded fractured mod.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fractured {
    None,
    Target(usize),
    Class(usize),
}

/// Decoded abyss slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Abyss {
    None,
    /// A target mod that came from desecration.
    Target(usize),
    /// A regular junk mod (member of a class) that came from desecration.
    Class(usize),
    /// A desecration-only (Lich) modifier on that side. Never a target.
    Exclusive(Side),
    /// A desecration-only modifier that shares its family with a regular group, which can't be
    /// added while it is on the item: index into `Model::clashes`.
    ExclusiveFamily(Side, usize),
    /// Mark of the Abyssal Lord on that side (not desecrated, but blocks desecration and is
    /// replaced by the next desecration).
    Mark(Side),
}

impl Abyss {
    pub fn is_desecrated(self) -> bool {
        matches!(
            self,
            Abyss::Target(_) | Abyss::Class(_) | Abyss::Exclusive(_) | Abyss::ExclusiveFamily(..)
        )
    }
}

pub type Dist = Vec<(State, f64)>;

impl Model {
    /// Representative of the states that differ only by swapping interchangeable targets.
    pub(super) fn canonical(&self, mut s: State) -> State {
        let nt = self.targets.len() as u8;
        for set in &self.interchangeable {
            let code = |x: u8| {
                if (1..=nt).contains(&x) {
                    x as usize - 1
                } else {
                    usize::MAX
                }
            };
            let (f, a, c) = (code(s.frac), code(s.abyss), code(s.crafted));
            let mut v: Vec<_> = set
                .iter()
                .map(|&i| {
                    (
                        s.tgt[i],
                        s.tgt_lvl[i],
                        i == f,
                        i == a,
                        i == c,
                        s.locked.get(i).copied(),
                    )
                })
                .collect();
            v.sort_unstable_by(|x, y| y.cmp(x));
            for (&i, x) in set.iter().zip(v) {
                s.tgt[i] = x.0;
                s.tgt_lvl[i] = x.1;
                let id = i as u8 + 1;
                if x.2 {
                    s.frac = id;
                }
                if x.3 {
                    s.abyss = id;
                }
                if x.4 {
                    s.crafted = id;
                }
                if let Some(k) = x.5 {
                    s.locked[i] = k;
                }
            }
        }
        s
    }

    pub fn fractured(&self, s: &State) -> Fractured {
        let t = self.targets.len();
        match s.frac as usize {
            0 => Fractured::None,
            x if x <= t => Fractured::Target(x - 1),
            x => Fractured::Class(x - 1 - t),
        }
    }

    pub fn encode_fractured(&self, f: Fractured) -> u8 {
        let t = self.targets.len();
        (match f {
            Fractured::None => 0,
            Fractured::Target(i) => 1 + i,
            Fractured::Class(c) => 1 + t + c,
        }) as u8
    }

    pub fn abyss(&self, s: &State) -> Abyss {
        let t = self.targets.len();
        let c = self.classes.len();
        match s.abyss as usize {
            0 => Abyss::None,
            x if x <= t => Abyss::Target(x - 1),
            x if x <= t + c => Abyss::Class(x - 1 - t),
            x if x == t + c + 1 => Abyss::Exclusive(Side::Prefix),
            x if x == t + c + 2 => Abyss::Exclusive(Side::Suffix),
            x if x == t + c + 3 => Abyss::Mark(Side::Prefix),
            x if x == t + c + 4 => Abyss::Mark(Side::Suffix),
            x => Abyss::ExclusiveFamily(self.clashes[x - t - c - 5].side, x - t - c - 5),
        }
    }

    pub fn encode_abyss(&self, a: Abyss) -> u8 {
        let t = self.targets.len();
        let c = self.classes.len();
        (match a {
            Abyss::None => 0,
            Abyss::Target(i) => 1 + i,
            Abyss::Class(k) => 1 + t + k,
            Abyss::Exclusive(Side::Prefix) => t + c + 1,
            Abyss::Exclusive(Side::Suffix) => t + c + 2,
            Abyss::Mark(Side::Prefix) => t + c + 3,
            Abyss::Mark(Side::Suffix) => t + c + 4,
            Abyss::ExclusiveFamily(_, k) => t + c + 5 + k,
        }) as u8
    }

    pub(super) fn projected(&self, d: Dist) -> Dist {
        merge(d.into_iter().map(|(x, p)| (self.project(x), p)).collect())
    }

    /// The state that stands for `s` among those that are merged with it.
    pub fn project(&self, s: State) -> State {
        match &self.dead_state {
            Some(rep) if self.is_dead(&s) => rep.clone(),
            _ => self.canonical(s),
        }
    }

    /// Compose a distribution with a follow-up kernel. If the kernel is empty for some state,
    /// that state is kept unchanged (e.g. no room left for a second mod).
    pub(super) fn then(&self, d: Dist, k: impl Fn(&State) -> Dist) -> Dist {
        let mut out = Vec::new();
        for (s, p) in d {
            let next = k(&s);
            if next.is_empty() {
                out.push((s, p));
            } else {
                out.extend(next.into_iter().map(|(n, q)| (n, p * q)));
            }
        }
        merge(out)
    }
}

pub(super) fn normalize(mut d: Dist) -> Dist {
    let total: f64 = d.iter().map(|(_, p)| p).sum();
    if total > 0.0 {
        for (_, p) in &mut d {
            *p /= total;
        }
    }
    d
}

pub(super) fn merge(d: Dist) -> Dist {
    let mut out: Dist = Vec::with_capacity(d.len());
    // Looking through a short list is faster than hashing.
    let small = d.len() <= 12;
    let mut index: FxHashMap<State, usize> = FxHashMap::default();
    for (s, p) in d {
        let known = if small {
            out.iter().position(|x| x.0 == s)
        } else {
            index.get(&s).copied()
        };
        match known {
            Some(i) => out[i].1 += p,
            None => {
                if !small {
                    index.insert(s.clone(), out.len());
                }
                out.push((s, p));
            }
        }
    }
    out
}
