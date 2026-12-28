//! A concrete item with its mods.

use crate::data::Side;
use crate::model::Rarity;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// Normal mod: group and tier index of the class's pool.
    Regular { group: usize, tier: usize },
    /// Some unwanted normal mod; the player did not say which.
    Other(SideRef),
    /// Desecration-only mod: index into `ItemClass::exclusives`.
    Special(usize),
    /// Mark of the Abyssal Lord.
    Mark(SideRef),
    /// A Forgemark that waits for the reforge, and its grade: index into `MARK_GRADES`.
    Forgemark(SideRef, usize),
}

/// `Side` for saved items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SideRef {
    Prefix,
    Suffix,
}

impl From<Side> for SideRef {
    fn from(s: Side) -> Self {
        if s == Side::Prefix {
            SideRef::Prefix
        } else {
            SideRef::Suffix
        }
    }
}

impl From<SideRef> for Side {
    fn from(s: SideRef) -> Self {
        if s == SideRef::Prefix {
            Side::Prefix
        } else {
            Side::Suffix
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMod {
    pub kind: Kind,
    pub fractured: bool,
    pub desecrated: bool,
    pub crafted: bool,
}

impl ItemMod {
    pub fn new(kind: Kind) -> Self {
        ItemMod {
            kind,
            fractured: false,
            desecrated: false,
            crafted: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemRarity {
    Normal,
    Magic,
    Rare,
}

impl From<ItemRarity> for Rarity {
    fn from(r: ItemRarity) -> Rarity {
        match r {
            ItemRarity::Normal => Rarity::Normal,
            ItemRarity::Magic => Rarity::Magic,
            ItemRarity::Rare => Rarity::Rare,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub rarity: ItemRarity,
    pub mods: Vec<ItemMod>,
    /// Astrid's Creativity is socketed.
    pub rune: bool,
    /// It foresees the result of the next currency (Hinekora's Lock).
    #[serde(default)]
    pub foresight: bool,
    /// Other runes, as in `State::runes`.
    #[serde(default)]
    pub runes: u8,
}

impl Item {
    pub fn base() -> Self {
        Item {
            rarity: ItemRarity::Normal,
            mods: Vec::new(),
            rune: false,
            foresight: false,
            runes: 0,
        }
    }
}
