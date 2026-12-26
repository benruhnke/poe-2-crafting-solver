//! Last gambles on a finished item, with and without Hinekora's Lock: a Vaal Orb, or a Divine Orb
//! with an Omen of Sanctification. Both end the craft: the item can't be changed any more.
//!
//! The goal is an item with a wanted result. A failed gamble costs the item; what it still sells for
//! is not counted.

use crate::problem::ItemClass;

/// A gamble with a fixed chance of a wanted result.
#[derive(Clone, Copy, Debug)]
pub struct Gamble {
    pub chance: f64,
    /// Price of one try.
    pub price: f64,
}

/// Average cost of an item with a wanted result, with the item itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GambleCost {
    pub without_lock: f64,
    pub with_lock: f64,
    /// Price of a Lock at which both cost the same.
    pub limit: f64,
}

impl Gamble {
    /// `item`: cost of another finished item. `clear`: cost of a harmless change after a preview
    /// that shows nothing useful. `None` if the gamble can't succeed.
    ///
    /// Without a Lock every try takes a finished item: (item + price) / chance. With Locks one item
    /// is enough, and only the gamble that works is paid for.
    pub fn cost(&self, item: f64, lock: f64, clear: f64) -> Option<GambleCost> {
        let (p, once) = (self.chance, item + self.price);
        (p > 0.0).then(|| GambleCost {
            without_lock: once / p,
            with_lock: once + (lock + (1.0 - p) * clear) / p,
            limit: ((1.0 - p) * (once - clear)).max(0.0),
        })
    }
}

/// Each of the four outcomes of a Vaal Orb on a Rare item: nothing, 1 to 3 mods replaced, an
/// enchantment, a socket or quality. Community tests: about 1 in 4 each.
const VAAL_OUTCOME: f64 = 0.25;

/// Which results of a Vaal Orb are fine.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VaalWish {
    /// Number of wanted enchantments, out of `ItemClass::corruptions`.
    pub enchantments: usize,
    pub socket: bool,
    /// Everything that keeps the mods.
    pub any_harmless: bool,
}

/// Can a Vaal Orb add an augment socket? For armour and martial weapons.
pub fn vaal_adds_socket(class: &ItemClass) -> bool {
    let caster = class.id == "sceptre"
        || ["wand", "staff"]
            .iter()
            .any(|c| class.id == *c || class.id.starts_with(&format!("{c}_")));
    !caster && class.id != "quiver" && class.category != "Jewellery" && !class.is_jewel()
}

/// Chance that a Vaal Orb gives something from the wish. All enchantments are equally likely.
pub fn vaal_chance(class: &ItemClass, ilvl: u32, wish: VaalWish) -> f64 {
    if wish.any_harmless {
        return 3.0 * VAAL_OUTCOME;
    }
    let all = class.corruptions.iter().filter(|c| c.0 <= ilvl).count();
    let enchantment = wish.enchantments.min(all) as f64 / all.max(1) as f64;
    let socket = f64::from(wish.socket && vaal_adds_socket(class));
    VAAL_OUTCOME * (enchantment + socket)
}

/// Sanctification multiplies the values of each mod by a random factor in this range.
pub const SANCTIFY: (f64, f64) = (0.78, 1.22);

/// Chance that `mods` mods all get at least this factor. The factor is uniform in the range
/// (community testing). Assumes one factor per mod.
pub fn sanctify_chance(mods: u32, factor: f64) -> f64 {
    let (lo, hi) = SANCTIFY;
    ((hi - factor) / (hi - lo))
        .clamp(0.0, 1.0)
        .powi(mods as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn costs_by_hand() {
        let g = Gamble {
            chance: 0.25,
            price: 1.0,
        };
        // 4 items without; with: 1 item, 4 Locks, 3 clearings.
        let c = g.cost(99.0, 20.0, 2.0).unwrap();
        assert_eq!(c.without_lock, 400.0);
        assert_eq!(c.with_lock, 100.0 + 80.0 + 6.0);
        assert_eq!(c.limit, 73.5);
        let same = g.cost(99.0, c.limit, 2.0).unwrap();
        assert!((same.with_lock - same.without_lock).abs() < 1e-9);
        assert!(Gamble { chance: 0.0, ..g }.cost(1.0, 1.0, 1.0).is_none());
    }

    #[test]
    fn sanctification_odds() {
        assert_eq!(sanctify_chance(3, 0.78), 1.0);
        assert!((sanctify_chance(2, 1.0) - 0.25).abs() < 1e-12);
        assert_eq!(sanctify_chance(1, 1.3), 0.0);
    }
}
