//! Texts for mods and changes.

use super::{Bench, Kind};
use crate::data::{Side, Source};
use crate::model::{Abyss, BAD, GOOD, Rarity, State, TWO_CRAFTED};
use crate::tr;

impl Bench {
    pub(super) fn difference(&self, a: &State, b: &State) -> String {
        self.difference_of(a, b, true)
    }

    /// With or without wanted mods at too low tiers.
    pub(crate) fn difference_of(&self, a: &State, b: &State, low_tiers: bool) -> String {
        let m = &self.model;
        if m.is_success(b) {
            return tr!("change.finished").into();
        }
        if b.rarity == Rarity::Normal {
            return tr!("change.fresh_base").into();
        }
        if m.is_dead(b) {
            return tr!("change.spoiled").into();
        }
        // Interchangeable targets may swap places, so compare labels and tiers as a list.
        let list = |s: &State| -> Vec<String> {
            (0..m.targets.len())
                .filter(|&i| s.tgt[i] == GOOD || low_tiers && s.tgt[i] == BAD)
                .map(|i| {
                    format!(
                        "{}{}",
                        if s.tgt[i] == GOOD {
                            ""
                        } else {
                            tr!("change.low_tier")
                        },
                        self.target_name(i)
                    )
                })
                .collect()
        };
        let (before, after) = (list(a), list(b));
        let minus = |x: &[String], y: &[String]| -> Vec<String> {
            let mut rest = y.to_vec();
            x.iter()
                .filter(|t| {
                    rest.iter()
                        .position(|r| r == *t)
                        .map(|i| rest.remove(i))
                        .is_none()
                })
                .cloned()
                .collect()
        };
        let mut parts: Vec<String> = minus(&after, &before)
            .iter()
            .map(|t| tr!("change.added", mod = t))
            .collect();
        parts.extend(
            minus(&before, &after)
                .iter()
                .map(|t| tr!("change.removed", mod = t)),
        );
        for i in (0..m.targets.len())
            .filter(|&i| b.tgt[i] == GOOD && m.target_locked(b, i) && !m.target_locked(a, i))
        {
            parts.push(tr!("change.fractured", mod = self.target_name(i)));
        }
        if matches!(m.abyss(b), Abyss::Mark(_)) && m.abyss(a) != m.abyss(b) {
            let Abyss::Mark(side) = m.abyss(b) else {
                unreachable!()
            };
            parts.push(tr!("change.mark", side = side_name(side)));
        }
        if [Side::Prefix, Side::Suffix]
            .iter()
            .any(|&x| b.marks_on(x) > a.marks_on(x))
        {
            parts.push(tr!("change.forgemark").into());
        }
        if a.runes != b.runes || a.crafted != b.crafted && b.crafted == TWO_CRAFTED {
            parts.push(tr!("change.rune").into());
        }
        if parts.is_empty() {
            tr!("change.only_unwanted").into()
        } else {
            parts.join(", ")
        }
    }

    /// Label of a target; interchangeable ones share "A / B / C".
    fn target_name(&self, i: usize) -> String {
        match self.model.twins(i) {
            Some(set) => set
                .iter()
                .map(|&k| self.model.targets[k].label.as_str())
                .collect::<Vec<_>>()
                .join(" / "),
            None => self.model.targets[i].label.clone(),
        }
    }

    pub fn mod_text(&self, k: Kind) -> String {
        match k {
            Kind::Regular { group, tier } => self.class.pool.groups[group].tiers[tier].stat.clone(),
            Kind::Other(s) => tr!("common.some_other", side = side_name(s.into())),
            Kind::Special(i) => self.class.exclusives[i].stat.clone(),
            Kind::Mark(_) => tr!("common.mark").into(),
            Kind::Forgemark(_, grade) => match self.class.forgemarks.get(grade) {
                Some(item) => tr!("common.forgemark_with", item = item),
                None => tr!("common.forgemark").into(),
            },
        }
    }

    /// "T1" for the best tier of a group. Empty if the mod has no tiers.
    pub fn tier_text(&self, k: Kind) -> String {
        match k {
            _ if self.class.is_jewel() => String::new(),
            Kind::Regular { group, tier }
                if self.class.pool.groups[group].source == Source::Normal
                    || self.class.pool.groups[group].tiers.len() > 1 =>
            {
                format!("T{}", self.class.pool.groups[group].tiers.len() - tier)
            }
            _ => String::new(),
        }
    }
}

pub fn side_name(s: Side) -> &'static str {
    if s == Side::Prefix {
        tr!("common.prefix")
    } else {
        tr!("common.suffix")
    }
}
