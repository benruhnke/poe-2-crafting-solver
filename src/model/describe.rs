//! States as text.

use super::{
    ALDUR_RUNE, Abyss, BAD, Fractured, GOOD, Model, POOL_RUNE, SUFFIX_RUNE, State, TWO_CRAFTED,
};
use crate::data::Side;

impl Model {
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
                self.pool.groups[self.classes[c - 1 - self.targets.len()].units[0][0]].name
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
