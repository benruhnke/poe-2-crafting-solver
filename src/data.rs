//! Game data: modifier pools and market prices, loaded from the TSV files in `resources/`.

use std::collections::HashMap;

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
}

/// Where the mods of a group come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The normal pool.
    Normal,
    /// Only from desecration; the number of the Lich as in `Exclusive`.
    Desecration(usize),
    /// Only from an essence.
    Essence,
}

/// A modifier group (family): at most one tier of it can be on an item. A mod outside the normal
/// pool is a group of its own with a single tier of weight 0, so that nothing draws it by chance.
#[derive(Clone, Debug)]
pub struct Group {
    pub name: String,
    /// An item never holds two groups that share a family. Normal groups have one: their name.
    pub families: Vec<String>,
    pub source: Source,
    pub side: Side,
    /// Sorted by ascending level.
    pub tiers: Vec<Tier>,
}

impl Group {
    pub fn shares_family(&self, families: &[String]) -> bool {
        self.families.iter().any(|f| families.contains(f))
    }
}

/// All prefix/suffix groups that can roll on one item class.
#[derive(Clone, Debug, Default)]
pub struct ModPool {
    pub groups: Vec<Group>,
}

impl ModPool {
    /// Parse the TSV format of `resources/*_mods_poe2db.tsv`:
    /// `side  family  level  weight  name  stat  [tags]`, `#` lines are comments, first other line is the header.
    pub fn from_tsv(text: &str) -> Result<Self, String> {
        let mut pool = ModPool::default();
        let mut index: HashMap<String, usize> = HashMap::new();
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
            if cols.len() < 6 {
                return Err(format!("line {}: expected at least 6 columns", n + 1));
            }
            let side = match cols[0] {
                "prefix" => Side::Prefix,
                "suffix" => Side::Suffix,
                s => return Err(format!("line {}: unknown side '{s}'", n + 1)),
            };
            let level: u32 = cols[2]
                .parse()
                .map_err(|e| format!("line {}: level: {e}", n + 1))?;
            let weight: f64 = cols[3]
                .parse()
                .map_err(|e| format!("line {}: weight: {e}", n + 1))?;
            // PoE2DB uses 1 as a placeholder for unknown weights; (2026-12-22):Set to use 1000.
            let weight = if weight <= 1.0 {
                UNKNOWN_WEIGHT
            } else {
                weight
            };
            let gi = match index.get(cols[1]) {
                Some(&i) => i,
                None => {
                    pool.groups.push(Group {
                        name: cols[1].to_string(),
                        families: vec![cols[1].to_string()],
                        source: Source::Normal,
                        side,
                        tiers: Vec::new(),
                    });
                    index.insert(cols[1].to_string(), pool.groups.len() - 1);
                    pool.groups.len() - 1
                }
            };
            if pool.groups[gi].side != side {
                return Err(format!("line {}: group {} has mixed sides", n + 1, cols[1]));
            }
            pool.groups[gi].tiers.push(Tier {
                level,
                weight,
                name: cols[4].to_string(),
                stat: cols[5].to_string(),
            });
        }
        for g in &mut pool.groups {
            g.tiers.sort_by_key(|t| t.level);
        }
        Ok(pool)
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
    /// 0 = Amanamu, 1 = Ulaman, 2 = Kurgal.
    pub lich: usize,
    /// Mod families. An item never holds two mods of one family, whatever their source or side.
    pub families: Vec<String>,
    pub stat: String,
}

/// Desecration-only mods from `resources/*_special_mods_poe2db.tsv`.
pub fn exclusives_from_tsv(text: &str) -> Result<Vec<Exclusive>, String> {
    let mut out = Vec::new();
    for (n, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("desecrated\t"))
    {
        let cols: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
        if cols.len() < 6 {
            return Err(format!("line {}: expected at least 6 columns", n + 1));
        }
        let side = match cols[1] {
            "prefix" => Side::Prefix,
            "suffix" => Side::Suffix,
            s => return Err(format!("line {}: unknown side '{s}'", n + 1)),
        };
        let lich = ["Amanamu", "Ulaman", "Kurgal"]
            .iter()
            .position(|l| cols[5].contains(l));
        let lich = lich.ok_or_else(|| format!("line {}: no Lich in '{}'", n + 1, cols[5]))?;
        out.push(Exclusive {
            side,
            lich,
            families: cols[2].split('+').map(String::from).collect(),
            stat: cols.get(6).unwrap_or(&"").to_string(),
        });
    }
    Ok(out)
}

/// Market prices in Exalted Orbs.
#[derive(Clone, Debug, Default)]
pub struct Prices {
    map: HashMap<String, f64>,
}

impl Prices {
    /// Parse `name  price_ex  [note]`, `#` comments, first other line is the header.
    pub fn from_tsv(text: &str) -> Result<Self, String> {
        let mut map = HashMap::new();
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
}
