//! Craft along: a concrete item that follows a solution step by step.
//!
//! The solver works with item states that merge mods into classes ("junk prefix", "bad tier"). Here
//! the item keeps its real mods. `Bench::state` maps it to the solver's state, and `Bench::step`
//! asks for what the game did (which mod left, which one came), one mod at a time.

mod advice;
mod foresight;
mod item;
mod record;
mod starts;
mod state;
mod text;

pub use advice::{Advice, Outcome, Worth};
pub use foresight::Foreseen;
pub use item::{Item, ItemMod, ItemRarity, Kind, SideRef};
pub use record::{Answers, Candidate, Reveal, Step};
pub use starts::{FracturedStart, MagicStart, Offer};
pub use text::side_name;

use crate::model::Model;
use crate::problem::{ItemClass, Recipe};
use crate::solution::Solution;
use std::sync::Arc;

/// An item class, a solution, and its model: everything needed to craft along.
#[derive(Clone)]
pub struct Bench {
    pub class: Arc<ItemClass>,
    pub model: Arc<Model>,
    pub recipes: Arc<Vec<Recipe>>,
    pub solution: Arc<Solution>,
}
