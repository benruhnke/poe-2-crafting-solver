//! What the player can do with an item.

use crate::data::{Side, Tier};

/// Which modifiers can be drawn, and which are more likely: the minimum modifier level imposed by
/// Greater/Perfect currency, bones and the Abyssal Mark, and the catalyst quality that an Omen of
/// Catalysing Exaltation uses up.
#[derive(Clone, Copy, Debug)]
pub struct LevelFilter {
    pub min_level: u32,
    /// If true, a group's best tier (at this item level) is allowed even when it is below
    /// `min_level`. Default behavior of all currencies with a minimum tier.
    top_tier_exempt: bool,
    /// Index into `ModelOptions::catalysts`.
    pub catalyst: Option<usize>,
}

impl LevelFilter {
    pub const NONE: LevelFilter = LevelFilter {
        min_level: 0,
        top_tier_exempt: true,
        catalyst: None,
    };

    pub fn min(min_level: u32, _top_tier_exempt: bool) -> Self {
        LevelFilter {
            min_level,
            top_tier_exempt: true,
            catalyst: None,
        }
    }
    pub fn top_tier_exempt(&self) -> bool {
        self.top_tier_exempt
    }
    /// The same with the weights of `ModelOptions::catalysts[catalyst]`.
    pub fn with_catalyst(self, catalyst: Option<usize>) -> Self {
        LevelFilter { catalyst, ..self }
    }
}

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
    pub(super) fn enhances(&self, t: &Tier) -> bool {
        t.tags.contains(&self.tag)
    }
}
