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

mod action;
mod apply;
mod build;
mod classes;
mod describe;
mod kernels;
mod levels;
mod query;
mod reveal;
mod state;
mod weights;

pub use action::{Action, Catalyst, Conversion, LevelFilter, Markable, Marks, Op, QUALITY_CAP};
pub use state::{
    ABSENT, ALDUR_RUNE, Abyss, BAD, Counts, Dist, EXCLUSIVE_LEVEL, Fractured, GOOD, JEWEL_AFFIXES,
    MARK_GRADES, MARK_LEVEL, MAX_PENDING, NO_ABYSS, NO_FRACTURE, NORMAL_AFFIXES, POOL_RUNE, Rarity,
    Requirement, SUFFIX_RUNE, State, TWO_CRAFTED, TargetMod,
};

use crate::data::{ModPool, Side};
use std::sync::Arc;
use weights::Similar;

#[derive(Clone, Debug)]
pub struct JunkClass {
    pub side: Side,
    /// What the state counts. Mods of the normal pool that share their family are one entry: at most
    /// one of them is on the item.
    pub units: Vec<Vec<usize>>,
}

impl JunkClass {
    pub fn groups(&self) -> impl Iterator<Item = usize> + '_ {
        self.units.iter().flatten().copied()
    }
}

#[derive(Clone, Copy, Debug)]
enum Slot {
    Target(usize),
    Class(usize),
}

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
    /// And the item has room for this many more prefixes and suffixes.
    pub open: [usize; 2],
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
