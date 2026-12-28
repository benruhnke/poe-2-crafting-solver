//! Game data: modifier pools and market prices.
//!
//! The solver reads mods from the database (`moddata.rs`). The TSV format is what `moddb build`
//! imports; here it is only used for small pools in tests.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Prefix,
    Suffix,
}

/// Weight used for tiers whose PoE2DB weight is unknown (listed as 1).
pub const UNKNOWN_WEIGHT: f64 = 1000.0;

/// One tier of a modifier group.
#[derive(Clone, Debug)]
pub struct Tier {
    /// Modifier level (minimum item level for this tier).
    pub level: u32,
    /// Spawn weight (PoE2DB estimate).
    pub weight: f64,
    pub name: String,
    pub stat: String,
    /// Mod types, e.g. "life". A catalyst enhances one of them.
    pub tags: Vec<String>,
}

/// Where the mods of a group come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The normal pool.
    Normal,
    /// Only from desecration; the Lich as in `Exclusive`.
    Desecration(Option<usize>),
    /// Only from an essence or a liquid emotion.
    Essence,
    /// Only from reforging a Bloodmark.
    Bloodforged,
    /// Joins the normal pool once a rune like Thrud's Might is socketed; the index of the rune in
    /// `ItemClass::pool_runes`. Then also at the Well of Souls and from Forgemarks [UNCERTAIN].
    Rune(usize),
    /// Never on an item before a rune of Aldur transforms another mod into it.
    Transformed,
}

/// A modifier group: the tiers of one mod. A mod outside the normal
/// pool is a group of its own with a single tier of weight 0, so that nothing draws it by chance.
#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    /// Mods that share a family can't be on the same item. The groups of the normal pool have one
    /// family. It is their name, unless different mods share it.
    pub families: Vec<String>,
    pub source: Source,
    pub side: Side,
    /// Sorted by ascending level.
    pub tiers: Vec<Tier>,
    /// By how much the mod raises the item's maximum quality.
    pub max_quality: u32,
    /// Prefixes and suffixes for which the mod makes room.
    pub more_affixes: [usize; 2],
}

impl Group {
    /// Essence of the Breach and Potent Liquid Contempt add a mod that is always fractured.
    pub fn always_fractured(&self) -> bool {
        self.max_quality > 0 || self.more_affixes != [0, 0]
    }

    /// Is there a tier with a level from `min` to `max`?
    pub fn has_tier(&self, min: u32, max: u32) -> bool {
        self.tiers.iter().any(|t| (min..=max).contains(&t.level))
    }

    pub fn shares_family(&self, families: &[String]) -> bool {
        self.families.iter().any(|f| families.contains(f))
    }
}

/// All prefix/suffix groups that can roll on one item class.
#[derive(Clone, Debug, Default)]
pub struct ModPool {
    pub groups: Vec<Group>,
}

/// One modifier as listed on PoE2DB, with its raw weight.
#[derive(Clone, Debug, PartialEq)]
pub struct ModRow {
    /// normal, desecrated, essence, perfect_essence, corrupted, bloodforged or rune.
    pub section: String,
    /// prefix, suffix or implicit.
    pub side: String,
    /// As on PoE2DB: several families are joined with '+'.
    pub family: String,
    pub level: u32,
    pub weight: f64,
    /// For essences, bloodforged mods and those of runes the currency.
    pub name: String,
    pub stat: String,
    pub tags: Vec<String>,
}

/// Tags as in the source files, separated by '|'.
pub fn split_tags(tags: &str) -> Vec<String> {
    let tags = tags.split('|').filter(|t| !t.is_empty());
    tags.map(String::from).collect()
}

impl ModRow {
    pub fn side(&self) -> Result<Side, String> {
        match self.side.as_str() {
            "prefix" => Ok(Side::Prefix),
            "suffix" => Ok(Side::Suffix),
            s => Err(format!(
                "{} '{}': unknown side '{s}'",
                self.family, self.name
            )),
        }
    }

    pub fn families(&self) -> Vec<String> {
        self.family.split('+').map(String::from).collect()
    }
}

/// Text without its numbers: "+(41—45)% to Fire Resistance" gives "to Fire Resistance".
pub(crate) fn without_numbers(stat: &str) -> String {
    let text: String = stat
        .chars()
        .filter(|c| !(c.is_ascii_digit() || "()—–-+%.".contains(*c)))
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Are these tiers of one mod? "Loads an additional bolt" and "Loads 2 additional bolts" are.
pub(crate) fn same_mod(a: &str, b: &str) -> bool {
    let words = |stat: &str| -> Vec<String> {
        let text = without_numbers(stat);
        let words = text.split(' ').filter(|w| *w != "an");
        words.map(|w| w.trim_end_matches('s').into()).collect()
    };
    words(a) == words(b)
}

impl ModPool {
    /// The normal pool: all rows of the section `normal`, in the given order.
    pub fn from_rows(rows: &[ModRow]) -> Result<Self, String> {
        let mut pool = ModPool::default();
        // Per family, its groups.
        let mut index: HashMap<&str, Vec<usize>> = HashMap::new();
        for r in rows.iter().filter(|r| r.section == "normal") {
            let side = r.side()?;
            let groups = index.entry(&r.family).or_default();
            let own = |g: &&usize| same_mod(&pool.groups[**g].tiers[0].stat, &r.stat);
            let gi = groups.iter().find(own).copied().unwrap_or_else(|| {
                groups.push(pool.groups.len());
                pool.groups.push(Group {
                    name: r.family.clone(),
                    families: vec![r.family.clone()],
                    source: Source::Normal,
                    side,
                    tiers: Vec::new(),
                    max_quality: 0,
                    more_affixes: [0, 0],
                });
                pool.groups.len() - 1
            });
            if pool.groups[gi].side != side {
                return Err(format!("group {} has mixed sides", r.family));
            }
            pool.groups[gi].tiers.push(Tier {
                level: r.level,
                // PoE2DB uses 1 as a placeholder for unknown weights.
                weight: if r.weight <= 1.0 {
                    UNKNOWN_WEIGHT
                } else {
                    r.weight
                },
                name: r.name.clone(),
                stat: r.stat.clone(),
                tags: r.tags.clone(),
            });
        }
        for &g in index.values().filter(|x| x.len() > 1).flatten() {
            let g = &mut pool.groups[g];
            g.name = format!("{}: {}", g.name, without_numbers(&g.tiers[0].stat));
        }
        for g in &mut pool.groups {
            g.tiers.sort_by_key(|t| t.level);
        }
        Ok(pool)
    }

    /// The normal pool of a jewel. Its mods have no tiers, so each one is a group of its own, also
    /// if it shares its family with others. Those can even be on the other side.
    pub fn without_tiers(rows: &[ModRow]) -> Result<Self, String> {
        let mut pool = ModPool::default();
        let normal: Vec<&ModRow> = rows.iter().filter(|r| r.section == "normal").collect();
        for r in &normal {
            let shared = normal.iter().filter(|x| x.family == r.family).count() > 1;
            let one = Self::from_rows(std::slice::from_ref(*r))?;
            pool.groups.extend(one.groups.into_iter().map(|g| Group {
                name: if shared {
                    format!("{}: {}", r.family, r.stat)
                } else {
                    r.family.clone()
                },
                ..g
            }));
        }
        Ok(pool)
    }

    /// Parse a normal pool from text:
    /// `side  family  level  weight  name  stat  [tags]`, `#` lines are comments, first other line is the header.
    pub fn from_tsv(text: &str) -> Result<Self, String> {
        let mut rows = Vec::new();
        let lines = text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#'));
        for (n, line) in lines.skip(1) {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 6 {
                return Err(format!("line {}: expected at least 6 columns", n + 1));
            }
            rows.push(ModRow {
                section: "normal".into(),
                side: cols[0].into(),
                family: cols[1].into(),
                level: cols[2]
                    .parse()
                    .map_err(|e| format!("line {}: level: {e}", n + 1))?,
                weight: cols[3]
                    .parse()
                    .map_err(|e| format!("line {}: weight: {e}", n + 1))?,
                name: cols[4].into(),
                stat: cols[5].into(),
                tags: split_tags(cols.get(6).unwrap_or(&"")),
            });
        }
        Self::from_rows(&rows)
    }

    pub fn group_index(&self, name: &str) -> Result<usize, String> {
        self.groups
            .iter()
            .position(|g| g.name == name)
            .ok_or_else(|| format!("unknown modifier group '{name}'"))
    }
}

/// A desecration-only mod.
#[derive(Clone, Debug)]
pub struct Exclusive {
    pub side: Side,
    /// 0 = Amanamu, 1 = Ulaman, 2 = Kurgal. `None` on jewels.
    pub lich: Option<usize>,
    /// Mod families. An item never holds two mods of one family, whatever their source or side.
    pub families: Vec<String>,
    pub stat: String,
}

impl Exclusive {
    /// Where to count the mod in a list per Lich. Those without a Lich go to the first one: no class
    /// has both kinds, and without Liches no Lich omen is offered.
    pub fn lich_slot(&self) -> usize {
        self.lich.unwrap_or(0)
    }
}

/// The desecration-only mods: all rows of the section `desecrated`.
pub fn exclusives_from_rows(rows: &[ModRow]) -> Result<Vec<Exclusive>, String> {
    rows.iter()
        .filter(|r| r.section == "desecrated")
        .map(|r| {
            let lich = ["Amanamu", "Ulaman", "Kurgal"]
                .iter()
                .position(|l| r.name.contains(l));
            if lich.is_none() && !r.families().iter().any(|f| f == "AbyssJewelMod") {
                return Err(format!("no Lich in '{}'", r.name));
            }
            Ok(Exclusive {
                side: r.side()?,
                lich,
                families: r.families(),
                stat: r.stat.clone(),
            })
        })
        .collect()
}

/// Market prices in Exalted Orbs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Prices {
    map: BTreeMap<String, f64>,
}

impl Prices {
    /// Parse `name  price_ex  [note]`, `#` comments, first other line is the header.
    pub fn from_tsv(text: &str) -> Result<Self, String> {
        let mut map = BTreeMap::new();
        let mut header_seen = false;
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim_end_matches('\r');
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            if !header_seen {
                header_seen = true;
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 2 {
                return Err(format!("line {}: expected at least 2 columns", n + 1));
            }
            let p: f64 = cols[1]
                .parse()
                .map_err(|e| format!("line {}: price: {e}", n + 1))?;
            map.insert(cols[0].to_string(), p);
        }
        Ok(Prices { map })
    }

    pub fn get(&self, name: &str) -> Result<f64, String> {
        self.map
            .get(name)
            .copied()
            .ok_or_else(|| format!("no price for '{name}'"))
    }

    pub fn set(&mut self, name: &str, price: f64) {
        self.map.insert(name.to_string(), price);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, f64)> {
        self.map.iter().map(|(n, p)| (n.as_str(), *p))
    }
}
