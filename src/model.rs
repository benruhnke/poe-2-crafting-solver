//! Projected (lumped) item states and the transition kernels of crafting actions.
//!
//! See `02_framework.md` §3–4. An item is projected onto:
//! * rarity,
//! * for each *target* modifier group: absent / present with a good tier / present with a bad tier,
//! * for each *junk class*: how many of its groups are on the item,
//! * which mods (if any) are fractured: one by a Fracturing Orb, any number by a reforge,
//! * the "abyss slot": which mod (if any) is desecrated, or whether the item carries the
//!   Mark of the Abyssal Lord (from Essence of the Abyss). An item has at most one of these.
//!
//! A junk class is a set of non-target groups with identical tier signatures (same side, same
//! (level, weight) list). Groups in one class are interchangeable, so counting them instead of
//! naming them is an exact lumping as long as removal is uniform and no action looks at the
//! tier of a junk mod (true for every action implemented here; Whittling would break it).
//! `ModelOptions::lump_suffix_junk` merges all suffix junk classes into one class with averaged
//! weights: an *approximate* lumping that makes the state space much smaller.

use crate::data::{Exclusive, Group, ModPool, Side, Source, Tier};
use rustc_hash::FxHashMap;
use smallvec::{SmallVec, smallvec};
use std::collections::HashMap;
use std::sync::Arc;

/// Which modifiers can be drawn, and which are more likely: the minimum modifier level imposed by
/// Greater/Perfect currency, bones and the Abyssal Mark, and the catalyst quality that an Omen of
/// Catalysing Exaltation uses up.
#[derive(Clone, Copy, Debug)]
pub struct LevelFilter {
    pub min_level: u32,
    /// If true, a group's best tier (at this item level) is allowed even when it is below
    /// `min_level`. True for desecration reveals (wiki), false for Greater/Perfect orbs (Ben).
    pub top_tier_exempt: bool,
    /// Index into `ModelOptions::catalysts`.
    pub catalyst: Option<usize>,
}

impl LevelFilter {
    pub const NONE: LevelFilter = LevelFilter {
        min_level: 0,
        top_tier_exempt: false,
        catalyst: None,
    };
    pub fn min(min_level: u32, top_tier_exempt: bool) -> Self {
        LevelFilter {
            min_level,
            top_tier_exempt,
            catalyst: None,
        }
    }
    /// The same with the weights of `ModelOptions::catalysts[catalyst]`.
    pub fn with_catalyst(self, catalyst: Option<usize>) -> Self {
        LevelFilter { catalyst, ..self }
    }
}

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

/// How a flux transforms the mods of one group into those of another.
#[derive(Clone, Debug, PartialEq)]
pub struct Conversion {
    pub from: usize,
    pub to: usize,
    /// For each tier of `from`, the index of the equivalent tier of `to`.
    pub tiers: Vec<usize>,
}

/// Forgemarks placed on one side of an item: how many, and their minimum modifier level
/// (0 basic, 35 Greater, 50 Perfect).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marks {
    pub count: u8,
    pub min_level: u32,
}

impl Marks {
    pub const NONE: Marks = Marks {
        count: 0,
        min_level: 0,
    };
}

pub const NO_FRACTURE: u8 = 0;
/// Modifier level of the Mark of the Abyssal Lord (Ben).
pub const MARK_LEVEL: u32 = 1;
/// Modifier level of desecration-only mods (PoE2DB: 65 for all crossbow/quiver ones).
pub const EXCLUSIVE_LEVEL: u32 = 65;
pub const NO_ABYSS: u8 = 0;
/// `State::crafted` of an item with Astrid's Creativity in a socket.
pub const TWO_CRAFTED: u8 = u8::MAX;
const EXPLORE: f64 = 1e-9;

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

/// The mods that are worth a Forgemark before the reforge. Afterwards the item can get another mod
/// of the same family, another desecrated mod or another crafted mod.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Markable {
    /// A target at a too low tier: its group.
    LowTier(usize),
    /// The desecrated mod or the Abyssal Mark, if it is not a target.
    Desecrated,
    /// The crafted mod, if it is not a target.
    Crafted,
}

#[derive(Clone, Debug)]
pub struct JunkClass {
    pub side: Side,
    pub groups: Vec<usize>,
}

#[derive(Clone, Copy, Debug)]
enum Slot {
    Target(usize),
    Class(usize),
}

/// Crafting operations (the primitive kernels of `02_framework.md` §3).
#[derive(Clone, Debug)]
pub enum Op {
    /// Normal -> Magic, adds 1 mod.
    Transmute(LevelFilter),
    /// Magic: adds 1 mod.
    Augment(LevelFilter),
    /// Magic -> Rare, adds 1 mod.
    Regal(LevelFilter),
    /// Normal or Magic -> Rare: removes all mods, then 4 sequential weighted adds. Fractured mods
    /// (from reforging a Magic item) stay and count toward the 4 (Ben).
    Alchemy,
    /// Lesser/Greater essence: Magic -> Rare, adds the given group at the given tier level. Refused if
    /// the group is on the item. A non-target group must be passed to `Model::with_essences`.
    Essence { group: usize, level: u32 },
    /// Rare: add `count` mods (count 2 = one orb with the Omen of Greater Exaltation), optionally side-restricted.
    Exalt {
        filter: LevelFilter,
        side: Option<Side>,
        count: u8,
    },
    /// Rare: remove 1 mod, uniformly among removable mods, optionally side-restricted.
    /// `desecrated_only` = Omen of Light.
    Annul {
        side: Option<Side>,
        desecrated_only: bool,
    },
    /// Rare: Annul then Exalt. Erasure omens restrict only the removal; the add goes to either side.
    /// `whittle` = Omen of Whittling: the removal takes the lowest-level mod (needs level cuts).
    Chaos {
        filter: LevelFilter,
        side: Option<Side>,
        whittle: bool,
    },
    /// Rare with >= 4 fracturable mods and no fractured mod: fracture one mod, uniformly at random.
    Fracture,
    /// Rare without a desecrated mod: Abyssal bone + immediate reveal at the Well of Souls.
    /// `min_level`: 0 Preserved, 40 Ancient. `side`: Necromancy omen. `echoes`: Abyssal Echoes.
    /// `lich`: Omen of the Liege (0 = Amanamu), Sovereign (1 = Ulaman), Blackblooded (2 = Kurgal):
    /// the forced desecration-only option is of that Lich, the other two Liches' mods are blocked.
    Desecrate {
        min_level: u32,
        side: Option<Side>,
        echoes: bool,
        lich: Option<usize>,
    },
    /// Rare without desecrated mod/Mark: remove 1 random mod (side = Crystallisation omen), add
    /// the Mark of the Abyssal Lord.
    EssenceOfAbyss { side: Option<Side> },
    /// Perfect or Corrupted Essence with a fixed target mod (e.g. Hysteria on boots). Rare without
    /// that group: remove 1 random mod (side = Crystallisation omen), then add the mod. If the
    /// mod's own side is full, the removal is restricted to that side.
    ///
    /// Liquid emotions on jewels work the same. Some give one of two mods, a prefix or a suffix
    /// (`or`: the second one, at the same level): the one that fits after the removal, or if both
    /// do, each with 50% [GUESS].
    PerfectEssence {
        group: usize,
        or: Option<usize>,
        level: u32,
        side: Option<Side>,
    },
    /// Magic or Rare without any fractured mod: put a Forgemark on one mod and don't reforge yet. The
    /// Forgemark takes the slot of the mod, but it has no family and is neither desecrated nor
    /// crafted. It can be removed like other mods. `min_level` is one of `MARK_GRADES`.
    Forgemark { on: Markable, min_level: u32 },
    /// Magic or Rare without any fractured mod: put Forgemarks on `count` unwanted mods per side, then
    /// reforge at once, with those that `Op::Forgemark` put there before. Each marked mod becomes a
    /// random fractured mod of the same side.
    /// See `Model::unmark_dist` for which mods get marked. `bloodmark`: the groups a Bloodvial can give;
    /// if there are any, one more suffix gets a Bloodmark, which becomes one of them, all equally
    /// likely. They need `Model::with_essences` or a target of `Source::Bloodforged`.
    Reforge {
        prefix: Marks,
        suffix: Marks,
        bloodmark: Vec<usize>,
    },
    /// Rare at its limit of crafted mods: socket Astrid's Creativity, which allows one more. Only
    /// offered once it is needed, because buying it later is never worse. Exact as long as the item
    /// can't get three different crafted mods.
    CraftedRune,
    /// Socket a rune that lets the item roll the mods of `Source::Rune`.
    PoolRune,
    /// Socket Serle's Triumph: room for one more suffix. Needs `Model::with_suffix_rune`.
    SuffixRune,
    /// Rare: socket a rune of Aldur, which transforms the mods of the other elements. Only offered
    /// if that finishes the item. Needs `Model::with_aldur_rune`.
    AldurRune,
    /// Magic or Rare: transform one random resistance into another one, at an equivalent tier. All
    /// conversions have the same `to`. Refused if the item has that resistance already. Fractured
    /// mods don't change. Not offered for items with a mod of `not_with`: other targets that
    /// the flux could transform instead. Needs `Model::with_fluxes`.
    Flux {
        conversions: Vec<Conversion>,
        not_with: Vec<usize>,
    },
    /// Abandon the item and start again from a fresh base.
    Restart,
    /// Hinekora's Lock: the item foresees the result of the next currency. No kernel of its own,
    /// see `lock.rs`.
    Lock,
    /// A harmless change that takes the foresight away, only used after a Lock.
    ClearForesight,
}

/// An action = operation + total price of everything consumed (currency + omens).
#[derive(Clone, Debug)]
pub struct Action {
    pub name: String,
    pub op: Op,
    pub cost: f64,
}

pub type Dist = Vec<(State, f64)>;

/// Modelling switches.
#[derive(Clone, Debug)]
pub struct ModelOptions {
    /// Approximate: merge all suffix junk classes into one class with averaged weights.
    pub lump_suffix_junk: bool,
    /// Approximate: merge all prefix junk classes into one class (same method).
    pub lump_prefix_junk: bool,
    /// Number of desecration-only (exclusive) modifiers for prefixes / suffixes of this item
    /// class at this item level, per Lich [Amanamu, Ulaman, Kurgal]. If any are available,
    /// every reveal offers at least one of them (Ben).
    pub exclusive_prefix: [usize; 3],
    pub exclusive_suffix: [usize; 3],
    /// Weight of each exclusive modifier in the reveal draw (unknown; Ben: 1000 is a safe default).
    pub exclusive_weight: f64,
    /// Level bucket boundaries for tracking modifier levels (needed for Omen of Whittling).
    /// Empty = levels not tracked. Mods in the same bucket count as tied (approximation unless
    /// every distinct tier level is a cut).
    pub level_cuts: Vec<u32>,
    /// Catalyst qualities that an Omen of Catalysing Exaltation can use up.
    pub catalysts: Vec<Catalyst>,
    /// Approximate: merging junk classes only keeps apart what a catalyst for a wanted mod of the
    /// same side enhances, not what any catalyst does.
    pub split_by_side: bool,
    /// Approximate: tell unwanted prefixes apart only by total weight, in at most this many sets.
    /// `lump_prefix_junk` means one set.
    pub prefix_sets: Option<usize>,
    /// Maximum quality of the base item in percent.
    pub max_quality: u32,
    /// Prefixes and suffixes a Rare item of this base has room for: `NORMAL_AFFIXES`, or more or
    /// less if the base says so.
    pub max_affixes: [usize; 2],
    /// Jewels normally have room for 2 prefixes and 2 suffixes instead of 3, and Forgemarks only
    /// work on Rare ones.
    pub jewel: bool,
}

/// Catalyst quality on an item, together with the Omen of Catalysing Exaltation.
#[derive(Clone, Debug, PartialEq)]
pub struct Catalyst {
    /// Mods with this tag become more likely.
    pub tag: String,
    /// Quality in percent. The item's maximum has to allow it.
    pub quality: u32,
    /// Factor on their weights.
    pub factor: f64,
}

/// No item can have more quality than this, in percent.
pub const QUALITY_CAP: u32 = 50;

impl Catalyst {
    fn enhances(&self, t: &Tier) -> bool {
        t.tags.contains(&self.tag)
    }
}

/// Expected remaining cost of a state, if known.
pub type PickValues = Arc<dyn Fn(&State) -> Option<f64> + Send + Sync>;

pub struct Model {
    pub pool: ModPool,
    pub ilvl: u32,
    pub targets: Vec<TargetMod>,
    pub classes: Vec<JunkClass>,
    pub options: ModelOptions,
    /// Success = every requirement is met. Default: each target on its own.
    pub requirements: Vec<Requirement>,
    /// Sets of targets that are interchangeable (same tiers, same requirement): states that differ
    /// only by swapping them are merged.
    interchangeable: Vec<Vec<usize>>,
    /// Those of these sets whose members have different weights, see `with_similar`.
    similar: Vec<Similar>,
    /// Groups that share a family with others, and those others, if a target from outside the
    /// normal pool is involved. They can't be on one item.
    conflicts: Vec<(usize, Vec<usize>)>,
    /// Groups that make room for more mods, see `Group::more_affixes`, if they can be on the item.
    room_groups: Vec<usize>,
    /// Regular groups that share a family with desecration-only mods.
    pub clashes: Vec<FamilyClash>,
    /// Rule "an item can only have 1 crafted modifier" (on by default).
    crafted_limit: bool,
    /// Single state that stands for every dead item, if they are merged.
    dead_state: Option<State>,
    /// Give every reveal option worth considering a negligible probability, so that its state exists.
    explore_picks: bool,
    /// Expected remaining cost per state, used to pick the best reveal option.
    pick_values: Option<PickValues>,
    /// Per target: level bucket of each tier, if fluxes make more than "good" and "bad" matter.
    tier_buckets: Vec<Option<Vec<u8>>>,
    /// Targets that no requirement asks for: a flux can turn them into a wanted one.
    helpers: Vec<usize>,
    /// Groups that need the rune of `Op::PoolRune`; empty if none is wanted.
    rune_groups: Vec<usize>,
    suffix_rune: bool,
    /// Members of requirements that only count once a rune of Aldur has transformed them.
    before_aldur: Vec<usize>,
    /// Targets that this rune would transform into something else.
    lost_to_aldur: Vec<usize>,
    slot_of_group: Vec<Slot>,
    /// `compute_free_weight` for the level filters in use: [class][filter][number present].
    free_weights: Vec<Vec<[f64; 6]>>,
}

/// Minimum levels of all implemented currencies and bones; the Abyssal Mark adds one per item level.
const FILTER_LEVELS: [u32; 6] = [0, 35, 40, 44, 50, 70];
/// Number of level filters: each level, and the Mark's, with and without the exemption.
const N_FILTERS: usize = 2 * (FILTER_LEVELS.len() + 1);

/// The members of a `Similar` set that are not on an item, seen from one of them.
struct Absent {
    /// Is it the first of them? It stands for all.
    first: bool,
    number: usize,
    /// Average (good, bad) weight.
    weight: (f64, f64),
}

/// Targets that are only counted although their weights differ.
struct Similar {
    members: Vec<usize>,
    /// Average (good, bad) weight of a member that is not on the item, by level filter and by the
    /// number of members on it at a good and at a bad tier.
    weights: Vec<Vec<Vec<(f64, f64)>>>,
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

/// Averages over the members of a `Similar` set that are not on an item with `good` + `bad` of
/// them. Which ones it has is unknown; a combination is as likely as the product of the weights
/// `on_item` of its mods. For draws one after the other this is not exact, because every draw also
/// changes the total weight of the pool, but the set is a small part of the pool.
///
/// `on_item` and `new`: (good, bad) weight per member, without and with the level filter.
fn average_absent(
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

/// Desecration-only mods of one side that share a family with the same regular groups (of either
/// side), so that they exclude each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FamilyClash {
    /// Regular groups; several for a mod like "Strength and Dexterity".
    pub groups: Vec<usize>,
    /// Side of the desecration-only mods.
    pub side: Side,
    /// Their number per Lich.
    pub per_lich: [usize; 3],
}

/// What the player takes from a reveal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Pick {
    Good(usize),
    Bad(usize),
    Class(usize),
    Exclusive,
    /// Index into `Model::clashes`.
    ExclusiveFamily(usize),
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

    /// Minimum level of a reveal that replaces the Abyssal Mark: 40% of the item level.
    pub fn mark_min_level(&self) -> u32 {
        (self.ilvl * 2).div_ceil(5)
    }

    fn filter_at(&self, k: usize) -> LevelFilter {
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
        Some(catalyst * N_FILTERS + 2 * k + usize::from(f.top_tier_exempt))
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

    /// For a member of a set that is only counted: the number of members that are not on the item,
    /// and the average (good, bad) weight of one of them.
    fn similar_weight(&self, s: &State, i: usize, f: LevelFilter) -> Option<Absent> {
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

    /// Is a group on the item? Only for targets and groups with a junk class of their own.
    fn group_present(&self, s: &State, g: usize) -> bool {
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
    fn clash_present(&self, s: &State, c: &FamilyClash) -> bool {
        c.groups.iter().any(|&g| self.group_present(s, g))
    }

    /// Groups that can't be added because the item has another mod of their family. Such a group
    /// is a target or has a junk class of its own.
    fn blocked_groups(&self, s: &State) -> SmallVec<[usize; 4]> {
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
    fn class_blocked(&self, blocked: &[usize], ci: usize) -> bool {
        !blocked.is_empty() && self.classes[ci].groups.iter().all(|g| blocked.contains(g))
    }

    /// Is the target a mod that no random draw gives?
    fn is_special(&self, i: usize) -> bool {
        let source = self.pool.groups[self.targets[i].group].source;
        !matches!(source, Source::Normal | Source::Rune(_))
    }

    fn is_bloodforged(&self, i: usize) -> bool {
        self.pool.groups[self.targets[i].group].source == Source::Bloodforged
    }

    /// Desecration-only targets a reveal on `side` can offer.
    fn available_special_targets(
        &self,
        s: &State,
        side: Side,
        lich: Option<usize>,
    ) -> SmallVec<[usize; 4]> {
        let blocked = self.blocked_groups(s);
        let fits = |i: usize| match self.pool.groups[self.targets[i].group].source {
            Source::Desecration(l) => {
                lich.is_none_or(|x| Some(x) == l)
                    && self.target_side(i) == side
                    && s.tgt[i] == ABSENT
                    && !blocked.contains(&self.targets[i].group)
            }
            _ => false,
        };
        (0..self.targets.len()).filter(|&i| fits(i)).collect()
    }

    /// Desecration-only mods a reveal on `side` can offer: number without a clash, and per clash.
    /// Those whose family is on the item are out, and so are the other Liches' with a Lich omen.
    fn available_exclusives(
        &self,
        s: &State,
        side: Side,
        lich: Option<usize>,
    ) -> (usize, Vec<usize>) {
        let count = |per: [usize; 3]| lich.map_or(per.iter().sum(), |l| per[l]);
        let all = count(if side == Side::Prefix {
            self.options.exclusive_prefix
        } else {
            self.options.exclusive_suffix
        });
        let clashing: Vec<usize> = self
            .clashes
            .iter()
            .map(|c| if c.side == side { count(c.per_lich) } else { 0 })
            .collect();
        let plain = all - clashing.iter().sum::<usize>();
        (
            plain,
            self.clashes
                .iter()
                .zip(clashing)
                .map(|(c, n)| if self.clash_present(s, c) { 0 } else { n })
                .collect(),
        )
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

    fn dead_example(&self) -> Option<State> {
        (0..self.classes.len()).find_map(|ci| {
            let mut s = self.start();
            s.rarity = Rarity::Rare;
            s.junk[ci] = 1;
            s.frac = self.encode_fractured(Fractured::Class(ci));
            self.is_dead(&s).then_some(s)
        })
    }

    /// Can one fractured junk mod make the target impossible? Needed for `with_merged_dead_states`.
    pub fn junk_can_be_fatal(&self) -> bool {
        self.dead_example().is_some()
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

    /// Built with `with_explored_picks`, so it needs `set_pick_values`?
    pub fn uses_pick_values(&self) -> bool {
        self.explore_picks
    }

    /// True if the item already has as many crafted mods (the Mark included) as it may have.
    fn crafted_blocked(&self, s: &State) -> bool {
        self.crafted_limit
            && s.crafted != TWO_CRAFTED
            && (s.crafted != 0 || matches!(self.abyss(s), Abyss::Mark(_)))
    }

    /// Record that the mod with this code (see `State::crafted`) was crafted.
    fn set_crafted(&self, s: &mut State, code: usize) {
        if self.crafted_limit && s.crafted != TWO_CRAFTED {
            s.crafted = code as u8;
        }
    }

    /// Take one mod of junk class `ci` off the item (not its level). A crafted junk mod is alone in
    /// its class, so it is gone once the class is empty.
    fn remove_junk(&self, s: &mut State, ci: usize) {
        s.junk[ci] -= 1;
        if s.junk[ci] == 0 && s.crafted as usize == 1 + self.targets.len() + ci {
            s.crafted = 0;
        }
    }

    /// Representative of the states that differ only by swapping interchangeable targets.
    fn canonical(&self, mut s: State) -> State {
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

    fn remove_target(&self, n: &mut State, i: usize) {
        n.tgt[i] = ABSENT;
        n.tgt_lvl[i] = 0;
        if n.crafted as usize == i + 1 {
            n.crafted = 0;
        }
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

    // ----- modifier levels (for Omen of Whittling) -----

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

    fn hidx(&self, side: Side, b: usize) -> usize {
        (if side == Side::Prefix { 0 } else { 1 }) * self.n_buckets() + b
    }

    /// Filtered tier weights of a target group, split by (good tier, level bucket).
    fn target_tiers(&self, i: usize, f: LevelFilter) -> Vec<(bool, usize, f64)> {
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
    fn class_bucket_props(&self, ci: usize, f: LevelFilter) -> Vec<f64> {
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
    fn take_junk_level(&self, n: &State, ci: usize) -> Dist {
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
    fn without_a_mark(&self, s: &State, side: Option<Side>) -> Dist {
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

    // ----- encodings -----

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

    // ----- basic queries -----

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
                add(c.groups.len(), |_| 1);
            }
            kinds.iter().sum::<usize>()
        };
        side(Side::Prefix) * side(Side::Suffix)
    }

    /// Affix slots on a side of this item.
    pub fn slots(&self, s: &State, side: Side) -> usize {
        let present = self
            .room_groups
            .iter()
            .filter(|&&g| self.group_present(s, g));
        let more = present.map(|&g| self.pool.groups[g].more_affixes[side as usize]);
        self.capacity_with(s.rarity, side, s.runes) + more.sum::<usize>()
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
    fn room(&self, s: &State, side: Side) -> usize {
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
        let (mut needed, mut wasted) = ([0; 2], [0; 2]);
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

    fn projected(&self, d: Dist) -> Dist {
        merge(d.into_iter().map(|(x, p)| (self.project(x), p)).collect())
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
        self.class_free_weight(ci, LevelFilter::NONE, 0) / self.classes[ci].groups.len() as f64
    }

    pub fn is_success(&self, s: &State) -> bool {
        let ready = |i: usize| s.tgt[i] == GOOD && !self.before_aldur.contains(&i);
        s.runes & ALDUR_RUNE != 0 || self.all_met(ready)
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
        s.rarity == Rarity::Rare && !self.before_aldur.is_empty() && self.all_met(ready)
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

    pub fn tier_allowed(&self, group: usize, tier: usize, f: LevelFilter) -> bool {
        let tiers = &self.pool.groups[group].tiers;
        let t = &tiers[tier];
        if t.level > self.ilvl {
            return false;
        }
        if t.level >= f.min_level {
            return true;
        }
        if f.top_tier_exempt {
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
    fn split_weight(&self, group: usize, f: LevelFilter, threshold: u32) -> (f64, f64) {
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
    fn class_free_weight(&self, ci: usize, f: LevelFilter, present: usize) -> f64 {
        match self.filter_index(f) {
            Some(k) if present < 6 => self.free_weights[ci][k][present],
            _ => self.compute_free_weight(ci, f, present),
        }
    }

    /// Total filtered weight of the groups of junk class `ci` that are not on the item, when
    /// `present` of its groups are on it.
    ///
    /// Exact for a symmetric class (all groups have the same tiers). For a lumped class (groups
    /// differ) we do not know *which* groups are present; we use the expected remaining weight
    /// assuming the present ones were drawn by weighted sampling without replacement, with the
    /// standard approximation of inclusion probabilities pi_i = 1 - exp(-lambda w_i),
    /// sum pi_i = present (successive-sampling approximation).
    fn compute_free_weight(&self, ci: usize, f: LevelFilter, present: usize) -> f64 {
        let g = &self.classes[ci].groups;
        // If all share a family, only one of them fits on an item.
        let families = |g: usize| &self.pool.groups[g].families;
        if present > 0 && g.len() > 1 && g.iter().all(|&x| families(x) == families(g[0])) {
            return 0.0;
        }
        let fw: Vec<f64> = g.iter().map(|&gi| self.split_weight(gi, f, 0).0).collect();
        let bw: Vec<f64> = g
            .iter()
            .map(|&gi| self.split_weight(gi, LevelFilter::NONE, 0).0)
            .collect();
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
    fn side_pool_weight(&self, s: &State, f: LevelFilter, side: Side) -> f64 {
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

    // ----- primitive kernels -----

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

    /// Well of Souls reveal of a desecrated mod on `side` (with the exclusive-option rule).
    /// Returns (chosen good target or None = take a non-target option, probability).
    ///
    /// [ASSUMPTION, see research notes] 3 options; if exclusive mods exist for this side one
    /// option is exclusive and the other two are drawn without replacement (by group) from the
    /// regular pool with regular weights. The player takes a good target that is still needed if
    /// one is offered (the rarer one if two are), otherwise a non-target option. Echoes: reroll
    /// once if no needed target is offered. With `set_pick_values` the best option is taken.
    pub fn reveal(
        &self,
        s: &State,
        side: Side,
        f: LevelFilter,
        echoes: bool,
        lich: Option<usize>,
    ) -> Vec<(Option<usize>, f64)> {
        let mut out: Vec<(Option<usize>, f64)> = Vec::new();
        for (pick, p) in self.reveal_picks(s, side, f, echoes, lich) {
            let key = if let Pick::Good(i) = pick {
                Some(i)
            } else {
                None
            };
            match out.iter_mut().find(|x| x.0 == key) {
                Some(x) => x.1 += p,
                None => out.push((key, p)),
            }
        }
        out.sort_by_key(|(k, _)| k.map_or(usize::MAX, |i| i));
        out
    }

    /// Like `reveal`, but says which non-target option is taken.
    fn reveal_picks(
        &self,
        s: &State,
        side: Side,
        f: LevelFilter,
        echoes: bool,
        lich: Option<usize>,
    ) -> Vec<(Pick, f64)> {
        let (plain, clashing) = self.available_exclusives(s, side, lich);
        let special = self.available_special_targets(s, side, lich);
        let blocked = self.blocked_groups(s);
        let exclusive = plain + clashing.iter().sum::<usize>() + special.len();
        // One option is a forced exclusive; the other slots draw from regular + remaining exclusives.
        let slots = if exclusive > 0 { 2 } else { 3 };
        // Everything that can be offered: (outcome, group id, weight, multiplicity). A group
        // is offered at most once per copy.
        struct Entity {
            weight: f64,
            left: usize,
            /// (index into `outcomes`, probability given that this group is offered)
            outcomes: Vec<(usize, f64)>,
        }
        let mut outcomes: Vec<Pick> = Vec::new();
        let mut ents: Vec<Entity> = Vec::new();
        for (i, t) in self.targets.iter().enumerate() {
            if s.tgt[i] != ABSENT || self.target_side(i) != side || blocked.contains(&t.group) {
                continue;
            }
            let similar = self.similar_weight(s, i, f);
            if similar.as_ref().is_some_and(|x| !x.first) {
                continue;
            }
            let left = similar.as_ref().map_or(1, |x| x.number);
            let (g, b) =
                similar.map_or_else(|| self.split_weight(t.group, f, t.min_level), |x| x.weight);
            if g + b > 0.0 {
                let mut o = Vec::new();
                for (w, pick) in [(g, Pick::Good(i)), (b, Pick::Bad(i))] {
                    if w > 0.0 {
                        o.push((outcomes.len(), w / (g + b)));
                        outcomes.push(pick);
                    }
                }
                ents.push(Entity {
                    weight: g + b,
                    left,
                    outcomes: o,
                });
            }
        }
        for (ci, c) in self.classes.iter().enumerate() {
            let free = c.groups.len() - s.junk[ci] as usize;
            if c.side != side || free == 0 || self.class_blocked(&blocked, ci) {
                continue;
            }
            let w = self.class_free_weight(ci, f, s.junk[ci] as usize);
            if w > 0.0 {
                ents.push(Entity {
                    weight: w / free as f64,
                    left: free,
                    outcomes: vec![(outcomes.len(), 1.0)],
                });
                outcomes.push(Pick::Class(ci));
            }
        }
        // Kinds of desecration-only mods: (index into `ents`, outcome, number).
        let mut kinds: Vec<(usize, usize, usize)> = Vec::new();
        let clash_kinds = clashing
            .iter()
            .enumerate()
            .map(|(k, &n)| (Pick::ExclusiveFamily(k), n));
        let wanted_kinds = special.iter().map(|&i| (Pick::Good(i), 1));
        for (pick, left) in std::iter::once((Pick::Exclusive, plain))
            .chain(clash_kinds)
            .chain(wanted_kinds)
            .filter(|x| x.1 > 0)
        {
            kinds.push((ents.len(), outcomes.len(), left));
            ents.push(Entity {
                weight: self.options.exclusive_weight,
                left,
                outcomes: vec![(outcomes.len(), 1.0)],
            });
            outcomes.push(pick);
        }
        // Rank the outcomes, best first.
        let good_weight = |i: usize| {
            self.split_weight(self.targets[i].group, f, self.targets[i].min_level)
                .0
        };
        let needed = |i: usize| {
            self.requirements
                .iter()
                .any(|r| r.members.contains(&i) && self.good_count(s, r) < r.count)
        };
        // Fixed rule: needed good target (rarest first), one that a flux can use, desecration-only
        // mod, junk, anything else.
        let rule_key = |p: Pick| match p {
            Pick::Good(i) if needed(i) => (0, good_weight(i)),
            Pick::Good(i) if self.is_helper(i) => (1, -1.0),
            // Rather not one that blocks a needed target.
            Pick::ExclusiveFamily(k)
                if self
                    .targets
                    .iter()
                    .enumerate()
                    .any(|(i, t)| self.clashes[k].groups.contains(&t.group) && needed(i)) =>
            {
                (1, 1.0)
            }
            Pick::Exclusive | Pick::ExclusiveFamily(_) => (1, 0.0),
            Pick::Class(_) => (2, 0.0),
            Pick::Good(_) => (3, 0.0),
            Pick::Bad(i) => (4, good_weight(i)),
        };
        let values: Option<Vec<f64>> = self.pick_values.as_ref().map(|map| {
            let value = |p: Pick| -> Option<f64> {
                self.after_reveal(s, side, p, f)
                    .into_iter()
                    .map(|(x, q)| map(&self.canonical(x)).map(|v| v * q))
                    .sum()
            };
            outcomes
                .iter()
                .map(|&p| value(p).unwrap_or(f64::INFINITY))
                .collect()
        });
        // Without any known value (possible only without `with_explored_picks`), use the fixed rule.
        let values = values.filter(|v| v.iter().any(|x| x.is_finite()));
        let mut order: Vec<usize> = (0..outcomes.len()).collect();
        let cmp = |a: usize, b: usize| match &values {
            Some(v) => v[a].total_cmp(&v[b]),
            None => rule_key(outcomes[a])
                .partial_cmp(&rule_key(outcomes[b]))
                .unwrap(),
        };
        order.sort_by(|&a, &b| cmp(a, b));
        // Equally good outcomes share a rank; of those, the one offered first is taken.
        let mut rank = vec![0; outcomes.len()];
        for r in 1..order.len() {
            let tie = cmp(order[r - 1], order[r]).is_eq();
            rank[order[r]] = if tie { rank[order[r - 1]] } else { r };
        }
        // Recursive draw without replacement; `best` = best outcome offered so far.
        fn draw(
            ents: &mut [Entity],
            rank: &[usize],
            left: usize,
            prob: f64,
            best: Option<usize>,
            out: &mut [f64],
        ) {
            let total: f64 = ents.iter().map(|e| e.weight * e.left as f64).sum();
            if left == 0 || total <= 0.0 {
                if let Some(o) = best {
                    out[o] += prob;
                }
                return;
            }
            for k in 0..ents.len() {
                if ents[k].left == 0 {
                    continue;
                }
                let pk = prob * ents[k].weight * ents[k].left as f64 / total;
                ents[k].left -= 1;
                for j in 0..ents[k].outcomes.len() {
                    let (o, q) = ents[k].outcomes[j];
                    let best = best.filter(|&b| rank[b] <= rank[o]).unwrap_or(o);
                    draw(ents, rank, left - 1, pk * q, Some(best), out);
                }
                ents[k].left += 1;
            }
        }
        let mut p_pick = vec![0.0; outcomes.len()];
        if kinds.is_empty() {
            draw(&mut ents, &rank, slots, 1.0, None, &mut p_pick);
        }
        // The forced option is any of the available desecration-only mods, with equal odds.
        for (e, o, n) in kinds {
            ents[e].left -= 1;
            draw(
                &mut ents,
                &rank,
                slots,
                n as f64 / exclusive as f64,
                Some(o),
                &mut p_pick,
            );
            ents[e].left += 1;
        }
        if echoes {
            // Outcomes that are kept; anything worse is rerolled.
            let keep: Vec<bool> = match &values {
                Some(v) => {
                    let mean: f64 = v
                        .iter()
                        .zip(&p_pick)
                        .filter(|(_, p)| **p > 0.0)
                        .map(|(v, p)| v * p)
                        .sum();
                    v.iter().map(|&x| x <= mean).collect()
                }
                None => outcomes
                    .iter()
                    .map(|&o| matches!(o, Pick::Good(i) if needed(i) || self.is_helper(i)))
                    .collect(),
            };
            let reroll: f64 = p_pick
                .iter()
                .zip(&keep)
                .filter(|(_, k)| !**k)
                .map(|(p, _)| p)
                .sum();
            p_pick = p_pick
                .iter()
                .zip(&keep)
                .map(|(p, k)| if *k { p * (1.0 + reroll) } else { p * reroll })
                .collect();
        }
        if self.explore_picks {
            // With a forced desecration-only option, junk and bad tiers are never worth taking.
            for (o, p) in outcomes.iter().zip(&mut p_pick) {
                if exclusive == 0 || matches!(o, Pick::Good(_)) {
                    *p += EXPLORE;
                }
            }
        }
        outcomes
            .into_iter()
            .zip(p_pick)
            .filter(|(_, p)| *p > 0.0)
            .collect()
    }

    /// Item state after taking `pick` from a reveal on `side`. The level of a target is drawn
    /// from its good or bad tiers under the reveal's filter.
    fn after_reveal(&self, s: &State, side: Side, pick: Pick, f: LevelFilter) -> Dist {
        let mut n = s.clone();
        match pick {
            Pick::Good(i) if self.is_special(i) => {
                n.tgt[i] = GOOD;
                n.tgt_lvl[i] = self.target_bucket(i, EXCLUSIVE_LEVEL) as u8;
                n.abyss = self.encode_abyss(Abyss::Target(i));
                vec![(n, 1.0)]
            }
            Pick::Good(i) | Pick::Bad(i) if self.similar_weight(s, i, f).is_some() => {
                n.tgt[i] = if pick == Pick::Good(i) { GOOD } else { BAD };
                n.abyss = self.encode_abyss(Abyss::Target(i));
                vec![(n, 1.0)]
            }
            Pick::Good(i) | Pick::Bad(i) => {
                let good = matches!(pick, Pick::Good(_));
                n.tgt[i] = if good { GOOD } else { BAD };
                n.abyss = self.encode_abyss(Abyss::Target(i));
                normalize(
                    self.target_tiers(i, f)
                        .into_iter()
                        .filter(|x| x.0 == good)
                        .map(|(_, b, w)| {
                            let mut m = n.clone();
                            m.tgt_lvl[i] = b as u8;
                            (m, w)
                        })
                        .collect(),
                )
            }
            Pick::Class(ci) => {
                n.junk[ci] += 1;
                n.abyss = self.encode_abyss(Abyss::Class(ci));
                vec![(n, 1.0)]
            }
            Pick::Exclusive | Pick::ExclusiveFamily(_) => {
                n.abyss = self.encode_abyss(match pick {
                    Pick::ExclusiveFamily(k) => Abyss::ExclusiveFamily(side, k),
                    _ => Abyss::Exclusive(side),
                });
                vec![(n, 1.0)]
            }
        }
    }

    /// Take `count` unwanted mods off `side`, as a player placing Forgemarks would choose them:
    /// bad-tier targets first (they block a target group), then a desecration-only mod or the
    /// Mark, then junk, lightest class first (heavy junk groups that stay on the item are
    /// excluded from the draw, which helps the targets). Good targets are never marked. Empty if
    /// the side has fewer unwanted mods. Desecrated mods and the Mark can be marked [GUESS].
    fn unmark_dist(&self, s: &State, side: Side, count: usize) -> Dist {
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
    fn forgemark_dist(&self, s: &State, on: Markable, min_level: u32) -> Dist {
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
    fn add_locked_dist(&self, s: &State, f: LevelFilter, side: Side) -> Dist {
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
    fn add_bloodforged_dist(&self, s: &State, groups: &[usize]) -> Dist {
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
    fn normalize_locked(&self, s: &mut State) {
        if s.locked.iter().sum::<u8>() == 1 {
            s.frac = 1 + s.locked.iter().position(|&k| k == 1).unwrap() as u8;
            s.locked = Counts::new();
        }
    }

    /// Can a Lich omen be used for a reveal on `side`? Only if that Lich has a mod to offer (Ben).
    fn lich_available(&self, s: &State, side: Side, lich: Option<usize>) -> bool {
        let (plain, clashing) = self.available_exclusives(s, side, lich);
        lich.is_none()
            || plain + clashing.iter().sum::<usize>() > 0
            || !self.available_special_targets(s, side, lich).is_empty()
    }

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

    /// Add the mod of a Perfect Essence.
    fn with_crafted(&self, s: &State, group: usize, level: u32) -> State {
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

    /// The state that stands for `s` among those that are merged with it.
    pub fn project(&self, s: State) -> State {
        match &self.dead_state {
            Some(rep) if self.is_dead(&s) => rep.clone(),
            _ => self.canonical(s),
        }
    }

    /// Compose a distribution with a follow-up kernel. If the kernel is empty for some state,
    /// that state is kept unchanged (e.g. no room left for a second mod).
    fn then(&self, d: Dist, k: impl Fn(&State) -> Dist) -> Dist {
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

    fn side_name(side: Side) -> &'static str {
        if side == Side::Prefix {
            "prefix"
        } else {
            "suffix"
        }
    }

    /// Report text for two or more fractured mods, e.g. "fractured % phys", "2 fractured junk suffix".
    fn locked_parts(&self, s: &State) -> Vec<String> {
        if s.locked.is_empty() {
            return Vec::new();
        }
        let mut parts: Vec<String> = (0..self.targets.len())
            .filter(|&i| s.locked[i] > 0)
            .map(|i| {
                format!(
                    "fractured {}{}",
                    if s.tgt[i] == GOOD { "" } else { "bad-tier " },
                    self.targets[i].label
                )
            })
            .collect();
        for side in [Side::Prefix, Side::Suffix] {
            let k: u8 = (0..self.classes.len())
                .filter(|&ci| self.classes[ci].side == side)
                .map(|ci| s.locked[self.targets.len() + ci])
                .sum();
            if k > 0 {
                parts.push(format!("{k} fractured junk {}", Self::side_name(side)));
            }
        }
        parts
    }

    /// Text for the Forgemarks that wait for the reforge, e.g. "2 Forgemark prefix".
    fn mark_parts(s: &State) -> Vec<String> {
        let sides = [Side::Prefix, Side::Suffix].map(|x| (x, s.marks_on(x)));
        let some = sides.iter().filter(|x| x.1 > 0);
        some.map(|&(side, k)| format!("{k} Forgemark {}", Self::side_name(side)))
            .collect()
    }

    /// Human-readable description of a projected state.
    pub fn describe(&self, s: &State) -> String {
        let mut parts = vec![format!("{:?}", s.rarity)];
        for (i, t) in self.targets.iter().enumerate() {
            let g = &t.label;
            match s.tgt[i] {
                GOOD => parts.push(format!("{g} good")),
                BAD => parts.push(format!("{g} bad tier")),
                _ => {}
            }
        }
        let jp: usize = self
            .classes
            .iter()
            .enumerate()
            .filter(|(_, c)| c.side == Side::Prefix)
            .map(|(ci, _)| s.junk[ci] as usize)
            .sum();
        let js: usize = self
            .classes
            .iter()
            .enumerate()
            .filter(|(_, c)| c.side == Side::Suffix)
            .map(|(ci, _)| s.junk[ci] as usize)
            .sum();
        if jp > 0 {
            parts.push(format!("{jp} junk prefix"));
        }
        if js > 0 {
            parts.push(format!("{js} junk suffix"));
        }
        parts.extend(Self::mark_parts(s));
        match s.crafted as usize {
            0 => {}
            _ if s.crafted == TWO_CRAFTED => parts.push("rune for a second crafted mod".into()),
            c if c <= self.targets.len() => {
                parts.push(format!("crafted {}", self.targets[c - 1].label))
            }
            c => parts.push(format!(
                "crafted {}",
                self.pool.groups[self.classes[c - 1 - self.targets.len()].groups[0]].name
            )),
        }
        for (rune, text) in [
            (POOL_RUNE, "rune for more kinds of mods"),
            (SUFFIX_RUNE, "rune for one more suffix"),
            (ALDUR_RUNE, "transformed by a rune of Aldur"),
        ] {
            if s.runes & rune != 0 {
                parts.push(text.into());
            }
        }
        match self.fractured(s) {
            Fractured::None => {}
            Fractured::Target(i) => parts.push(format!("fractured {}", self.targets[i].label)),
            Fractured::Class(c) => parts.push(format!(
                "fractured junk {}",
                Self::side_name(self.classes[c].side)
            )),
        }
        parts.extend(self.locked_parts(s));
        match self.abyss(s) {
            Abyss::None => {}
            Abyss::Target(i) => parts.push(format!("desecrated {}", self.targets[i].label)),
            Abyss::Class(c) => parts.push(format!(
                "desecrated junk {}",
                Self::side_name(self.classes[c].side)
            )),
            Abyss::Exclusive(x) => parts.push(format!("desecration-only {}", Self::side_name(x))),
            Abyss::ExclusiveFamily(x, k) => parts.push(format!(
                "desecration-only {} ({})",
                Self::side_name(x),
                self.pool.groups[self.clashes[k].groups[0]].name
            )),
            Abyss::Mark(x) => parts.push(format!("Abyssal Mark {}", Self::side_name(x))),
        }
        parts.join(", ")
    }

    /// Category of a discarded ("missed") item: rarity, which target mods are present at a good
    /// tier, and what is fractured.
    pub fn miss_category(&self, s: &State) -> String {
        let good: Vec<&str> = (0..self.targets.len())
            .filter(|&i| s.tgt[i] == GOOD)
            .map(|i| self.targets[i].label.as_str())
            .collect();
        let good = if good.is_empty() {
            "no good target mods".to_string()
        } else {
            format!("good: {}", good.join(" + "))
        };
        let frac = match self.fractured(s) {
            Fractured::None => String::new(),
            Fractured::Target(i) if s.tgt[i] == GOOD => {
                format!(", fractured {}", self.targets[i].label)
            }
            Fractured::Target(i) => format!(", fractured bad-tier {}", self.targets[i].label),
            Fractured::Class(c) => {
                format!(", fractured junk {}", Self::side_name(self.classes[c].side))
            }
        };
        let locked: String = self
            .locked_parts(s)
            .iter()
            .map(|p| format!(", {p}"))
            .collect();
        let marks = Self::mark_parts(s)
            .iter()
            .map(|p| format!(", {p}"))
            .collect::<String>();
        format!("{:?}, {}{}{}{}", s.rarity, good, frac, locked, marks)
    }
}

fn normalize(mut d: Dist) -> Dist {
    let total: f64 = d.iter().map(|(_, p)| p).sum();
    if total > 0.0 {
        for (_, p) in &mut d {
            *p /= total;
        }
    }
    d
}

fn merge(d: Dist) -> Dist {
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

#[cfg(test)]
mod tests {
    use super::{average_absent, first_of_sets};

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
