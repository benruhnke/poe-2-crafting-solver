//! Links to searches on the trade site, for items to start a craft with.
//!
//! The site knows a modifier by the id of its text (`data/trade/stats.tsv`). A link holds the whole
//! search as JSON, in the same form that the site itself sends.

use crate::craft::Kind;
use crate::model::Rarity;
use crate::problem::{ItemClass, Problem};
use crate::tr;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

const SITE: &str = "https://www.pathofexile.com/trade2/search/poe2";
const STATS: &str = include_str!("../data/trade/stats.tsv");

/// An item to look for.
pub struct Wanted<'a> {
    /// For each mod, the ones that are equally good at their lowest good tier.
    pub mods: &'a [Vec<Kind>],
    /// A Rare item on which the mods are fractured, instead of a Magic one.
    pub fractured: bool,
    /// How many mods it may have in total.
    pub max_mods: Option<usize>,
}

/// The address of a search in this league, cheapest items first.
pub fn link(
    class: &ItemClass,
    problem: &Problem,
    wanted: &Wanted,
    league: &str,
) -> Result<String, String> {
    let rarity = if wanted.fractured {
        Rarity::Rare
    } else {
        Rarity::Magic
    };
    Ok(address(league, &search(class, problem, wanted, rarity)?))
}

/// The same for the base that a craft normally starts with.
pub fn base_link(class: &ItemClass, problem: &Problem, league: &str) -> Result<String, String> {
    let any = Wanted {
        mods: &[],
        fractured: false,
        max_mods: None,
    };
    let query = search(class, problem, &any, problem.start_rarity(class)?)?;
    Ok(address(league, &query))
}

fn address(league: &str, query: &Value) -> String {
    format!("{SITE}/{}?q={}", encode(league), encode(&query.to_string()))
}

fn search(
    class: &ItemClass,
    problem: &Problem,
    wanted: &Wanted,
    rarity: Rarity,
) -> Result<Value, String> {
    let kind = ItemKind::of(&class.id)?;
    let filters_of = |k: &Kind| -> Result<Vec<Filter>, String> {
        let Kind::Regular { group, tier } = *k else {
            return Err(tr!("trade.no_filter").into());
        };
        filters(&class.pool.groups[group].tiers[tier].stat, &kind)
    };
    let mut all: Vec<Filter> = Vec::new();
    let mut groups = Vec::new();
    for alternatives in wanted.mods {
        if let [only] = &alternatives[..] {
            for f in filters_of(only)? {
                // The site adds up the values of modifiers with the same text.
                match all.iter_mut().find(|x| x.stat.id == f.stat.id) {
                    Some(x) => x.least = x.least.zip(f.least).map(|(a, b)| a + b),
                    None => all.push(f),
                }
            }
        } else {
            // One of several can't ask for two lines at once, so the first line has to do.
            let mut any = Vec::new();
            for k in alternatives {
                any.extend(filters_of(k)?.first().map(|f| f.json(wanted.fractured)));
            }
            groups.push(json!({"type": "count", "value": {"min": 1}, "filters": any}));
        }
    }
    if wanted.fractured {
        let own: Vec<Kind> = wanted.mods.concat();
        let mut others = Vec::new();
        let own_filters: Vec<Filter> = own
            .iter()
            .flat_map(|k| filters_of(k).unwrap_or_default())
            .collect();
        for k in also_wanted(class, problem, &own) {
            // Of a modifier with two lines, one that the item doesn't have anyway.
            let lines = filters_of(&k).unwrap_or_default();
            let new = |f: &&Filter| own_filters.iter().all(|o| o.stat.id != f.stat.id);
            others.extend(lines.iter().find(new).map(|f| f.json(true)));
        }
        groups.push(only_these_fractured(others));
    }
    let mut all: Vec<Value> = all.iter().map(|f| f.json(wanted.fractured)).collect();
    if let Some(n) = wanted.max_mods {
        all.push(json!({"id": "pseudo.pseudo_number_of_affix_mods", "value": {"max": n}}));
    }
    groups.insert(0, json!({"type": "and", "filters": all}));

    let rarity = match rarity {
        Rarity::Normal => "normal",
        Rarity::Magic => "magic",
        Rarity::Rare => "rare",
    };
    let mut types = json!({"rarity": {"option": rarity}});
    // Every item level is enough for a jewel.
    if !class.is_jewel() {
        types["ilvl"] = json!({"min": problem.ilvl});
    }
    let mut query = json!({
        "status": {"option": "securable"},
        "stats": groups,
        "filters": {
            "misc_filters": {"filters": {
                "corrupted": {"option": "false"},
                "mirrored": {"option": "false"},
                "sanctified": {"option": "false"},
            }},
        },
    });
    // Without a choice of the player, every base of the type.
    match &problem.base {
        // Bases that differ only in their implicits have them behind the name.
        Some(base) => query["type"] = json!(base.split(" (").next()),
        None if kind.name == "Jewel" => query["type"] = json!(class.name),
        None => {
            types["category"] = json!({"option": kind.category});
            let defences = kind.defences(&class.id);
            if !defences.is_empty() {
                let has = defences.iter().map(|d| (d.to_string(), json!({"min": 1})));
                let has: serde_json::Map<String, Value> = has.collect();
                query["filters"]["equipment_filters"] = json!({"filters": has});
            }
        }
    }
    query["filters"]["type_filters"] = json!({"filters": types});
    if !wanted.fractured {
        query["filters"]["misc_filters"]["filters"]["fractured_item"] = json!({"option": "false"});
    }
    Ok(json!({"query": query, "sort": {"price": "asc"}}))
}

/// No fractured modifier besides the one searched for and `others`: a fractured modifier can't be
/// removed.
///
/// With n of them, the item must have n - 1 of the others. The site can only count how many filters
/// of a group match, so there is one for "at most 1", "at most 2" and so on up to `limit`. Of these,
/// limit + 1 - n match, and with n - 1 of the others that makes `limit`.
fn only_these_fractured(others: Vec<Value>) -> Value {
    // One more than can be right, and never more than an item with 6 modifiers needs.
    let limit = (others.len() + 1).min(5);
    let at_most = (1..=limit)
        .map(|n| json!({"id": "pseudo.pseudo_number_of_fractured_mods", "value": {"max": n}}));
    let filters: Vec<Value> = at_most.chain(others).collect();
    json!({"type": "count", "value": {"min": limit}, "filters": filters})
}

/// The wanted mods that are still of use on an item with one of `own`, at their lowest good tier.
fn also_wanted(class: &ItemClass, problem: &Problem, own: &[Kind]) -> Vec<Kind> {
    let mut out = Vec::new();
    for line in &problem.lines {
        let kinds = line.mods.iter().filter_map(|w| {
            let group = class.pool.group_index(&w.group).ok()?;
            let tiers = &class.pool.groups[group].tiers;
            let tier = tiers.iter().position(|t| t.level >= w.min_level)?;
            Some(Kind::Regular { group, tier })
        });
        let kinds: Vec<Kind> = kinds.collect();
        // A line that needs one mod is done with the one that the item has.
        if line.count > 1 || !kinds.iter().any(|k| own.contains(k)) {
            out.extend(kinds.into_iter().filter(|k| !own.contains(k)));
        }
    }
    out
}

/// What the trade site calls an item type.
struct ItemKind {
    category: &'static str,
    /// As in the column "on" of the stats.
    name: &'static str,
}

impl ItemKind {
    fn of(class: &str) -> Result<ItemKind, String> {
        let starts = |x: &str| class.starts_with(x);
        let (category, name) = match class {
            "claw" => ("weapon.claw", "Claw"),
            "dagger" => ("weapon.dagger", "Dagger"),
            "flail" => ("weapon.flail", "Flail"),
            "one_hand_axe" => ("weapon.oneaxe", "One Hand Axe"),
            "one_hand_mace" => ("weapon.onemace", "One Hand Mace"),
            "one_hand_sword" => ("weapon.onesword", "One Hand Sword"),
            "sceptre" => ("weapon.sceptre", "Sceptre"),
            "spear" => ("weapon.spear", "Spear"),
            "bow" => ("weapon.bow", "Bow"),
            "crossbow" => ("weapon.crossbow", "Crossbow"),
            "quarterstaff" => ("weapon.warstaff", "Warstaff"),
            "talisman" => ("weapon.talisman", "Talisman"),
            "two_hand_axe" => ("weapon.twoaxe", "Two Hand Axe"),
            "two_hand_mace" => ("weapon.twomace", "Two Hand Mace"),
            "two_hand_sword" => ("weapon.twosword", "Two Hand Sword"),
            "focus" => ("armour.focus", "Focus"),
            "shield_str" => ("armour.towershield", "Shield"),
            "shield_dex" => ("armour.buckler", "Buckler"),
            "shield_str_dex" => ("armour.targe", "Targe"),
            "shield_str_int" => ("armour.crestshield", "CrestShield"),
            "quiver" => ("armour.quiver", "Quiver"),
            "grasping_mail" => ("armour.chest", "Body Armour"),
            "amulet" => ("accessory.amulet", "Amulet"),
            "ring" => ("accessory.ring", "Ring"),
            "belt" => ("accessory.belt", "Belt"),
            "ruby" | "emerald" | "sapphire" | "diamond" => ("jewel", "Jewel"),
            _ if starts("wand") => ("weapon.wand", "Wand"),
            _ if starts("staff") => ("weapon.staff", "Staff"),
            _ if starts("helmet") => ("armour.helmet", "Helmet"),
            _ if starts("body_armour") => ("armour.chest", "Body Armour"),
            _ if starts("gloves") => ("armour.gloves", "Gloves"),
            _ if starts("boots") => ("armour.boots", "Boots"),
            _ => return Err(tr!("trade.no_type").into()),
        };
        Ok(ItemKind { category, name })
    }

    /// Weapons and armour have modifiers that only change the item itself.
    fn is(&self, on: &str) -> bool {
        match on {
            "WEAPON" => self.category.starts_with("weapon."),
            "ARMOUR" => self.category.starts_with("armour.") && self.name != "Quiver",
            _ => self.name == on,
        }
    }

    /// The defences that tell the bases of an armour class from others of the category.
    fn defences(&self, class: &str) -> Vec<&'static str> {
        let parts: Vec<&str> = class.split('_').collect();
        [("str", "ar"), ("dex", "ev"), ("int", "es")]
            .into_iter()
            .filter(|(attribute, _)| self.is("ARMOUR") && parts.contains(attribute))
            .map(|x| x.1)
            .collect()
    }
}

struct Stat {
    id: &'static str,
    on: &'static str,
    /// The site counts the value the other way round.
    negative: bool,
    fractured: bool,
    /// The numbers in the text: `None` is the place of the value.
    numbers: Vec<Option<f64>>,
}

/// By text without numbers.
static BY_TEXT: LazyLock<HashMap<String, Vec<Stat>>> = LazyLock::new(|| {
    let mut map: HashMap<String, Vec<Stat>> = HashMap::new();
    // The comments at the top have no columns.
    for row in STATS.lines() {
        let cols: Vec<&'static str> = row.split('\t').collect();
        let &[text, on, sign, fractured, id] = &cols[..] else {
            continue;
        };
        if id == "id" {
            continue;
        }
        let (key, numbers) = split(text);
        map.entry(key).or_default().push(Stat {
            id,
            on,
            negative: sign == "-1",
            fractured: fractured == "1",
            numbers,
        });
    }
    map
});

struct Filter {
    stat: &'static Stat,
    /// The lowest value of the tier.
    least: Option<f64>,
}

impl Filter {
    fn json(&self, fractured: bool) -> Value {
        // Without a filter for the fractured modifier, the item may have it as an ordinary one.
        let kind = if fractured && self.stat.fractured {
            "fractured"
        } else {
            "explicit"
        };
        let mut filter = json!({"id": format!("{kind}.{}", self.stat.id)});
        if let Some(least) = self.least {
            filter["value"] = if self.stat.negative {
                json!({"max": -least})
            } else {
                json!({"min": least})
            };
        }
        filter
    }
}

/// The filters for a modifier. Its lines are joined with commas, but a line can contain some too.
fn filters(stat: &str, kind: &ItemKind) -> Result<Vec<Filter>, String> {
    let parts: Vec<&str> = stat.split(", ").collect();
    let mut out = Vec::new();
    let mut from = 0;
    while from < parts.len() {
        let found = (from + 1..=parts.len())
            .rev()
            .find_map(|to| Some((to, filter(&parts[from..to].join(", "), kind)?)));
        let Some((to, f)) = found else {
            return Err(tr!("trade.no_filter_for", mod = parts[from]));
        };
        out.push(f);
        from = to;
    }
    Ok(out)
}

fn filter(line: &str, kind: &ItemKind) -> Option<Filter> {
    let (key, numbers) = split(line);
    let fits = |s: &&&'static Stat| {
        let same = |(a, b): (&Option<f64>, &Option<f64>)| a.is_none() || a == b;
        s.numbers.len() == numbers.len() && s.numbers.iter().zip(&numbers).all(same)
    };
    let stats: Vec<&'static Stat> = BY_TEXT.get(&key)?.iter().collect();
    let stats: Vec<&'static Stat> = stats.iter().filter(fits).copied().collect();
    let special = stats.iter().find(|s| !s.on.is_empty() && kind.is(s.on));
    let stat = *special.or_else(|| stats.iter().find(|s| s.on.is_empty()))?;
    // "Adds 5 to 10 damage" is searched by the average.
    let values = numbers.iter().zip(&stat.numbers);
    let values: Vec<f64> = values
        .filter(|x| x.1.is_none())
        .filter_map(|x| *x.0)
        .collect();
    let least = (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64);
    Some(Filter { stat, least })
}

/// Splits a text into its words and its numbers, of a range the lower one: "+(5—7)% to Fire
/// Resistance" gives "#% to fire resistance" and 5. A "#" in the text gives `None`.
fn split(text: &str) -> (String, Vec<Option<f64>>) {
    let mut words = String::new();
    let mut numbers = Vec::new();
    let mut rest = text.trim();
    let mut previous = ' ';
    while let Some(c) = rest.chars().next() {
        let start = if previous.is_alphanumeric() {
            None
        } else {
            number(rest)
        };
        if let Some((value, length)) = start {
            words.push('#');
            numbers.push(value);
            previous = '#';
            rest = &rest[length..];
        } else {
            words.extend(c.to_lowercase());
            previous = c;
            rest = &rest[c.len_utf8()..];
        }
    }
    (words, numbers)
}

/// A number, a range in brackets or "#" at the start of the text, and its length.
fn number(text: &str) -> Option<(Option<f64>, usize)> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    let sign = if text.starts_with('-') { -1.0 } else { 1.0 };
    let skipped = text.len() - unsigned.len();
    if unsigned.starts_with('#') {
        return Some((None, skipped + 1));
    }
    let plain = |t: &str| {
        let minus = usize::from(t.starts_with('-'));
        let digits = t[minus..].find(|c: char| !c.is_ascii_digit() && c != '.');
        let end = minus + digits.unwrap_or(t.len() - minus);
        // The point at the end of a sentence isn't part of the number.
        let end = minus + t[minus..end].trim_end_matches('.').len();
        Some((t[..end].parse::<f64>().ok()?, end))
    };
    let Some(range) = unsigned.strip_prefix('(') else {
        let (value, length) = plain(unsigned)?;
        return Some((Some(sign * value), skipped + length));
    };
    let (a, length) = plain(range)?;
    let second = range[length..].strip_prefix(['—', '–', '-'])?;
    let (b, length) = plain(second)?;
    let after = second[length..].strip_prefix(')')?;
    Some((Some((sign * a).min(sign * b)), text.len() - after.len()))
}

/// Percent-encoding for an address.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Source;
    use crate::prices::PriceSet;
    use crate::problem::{self, Detail, GameData, Methods};
    use std::path::Path;

    fn data() -> GameData {
        let db = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mods.sqlite");
        GameData::load(&db, &PriceSet::built_in()).unwrap()
    }

    /// Id, the filter's sign and the lowest value for each line.
    fn found(stat: &str, class: &str) -> Vec<(&'static str, bool, Option<f64>)> {
        let kind = ItemKind::of(class).unwrap();
        let all = filters(stat, &kind).unwrap();
        all.iter()
            .map(|f| (f.stat.id, f.stat.negative, f.least))
            .collect()
    }

    #[test]
    fn numbers_are_split_from_the_text() {
        let (key, n) = split("Adds (1—2) to +(5-7) Physical Damage, -(10—5)% x per 1.5. T2 (a)");
        assert_eq!(key, "adds # to # physical damage, #% x per #. t2 (a)");
        assert_eq!(n, [1.0, 5.0, -10.0, 1.5].map(Some));
        assert_eq!(split("(-25—-15)% to #").1, [Some(-25.0), None]);
    }

    #[test]
    fn stats_of_items() {
        // The same text on a weapon changes only the weapon.
        let speed = "(17—19)% increased Attack Speed";
        assert_eq!(found(speed, "bow"), [("stat_210067635", false, Some(17.0))]);
        assert_eq!(
            found(speed, "ring"),
            [("stat_681332047", false, Some(17.0))]
        );
        // Two lines, and one line with a comma.
        let hybrid = "(15—19)% increased Physical Damage, +(16—20) to Accuracy Rating";
        assert_eq!(
            found(hybrid, "bow"),
            [
                ("stat_1509134228", false, Some(15.0)),
                ("stat_691932474", false, Some(16.0))
            ]
        );
        let all = "(101—110)% increased Armour, Evasion and Energy Shield";
        assert_eq!(found(all, "grasping_mail").len(), 1);
        // The average of both numbers.
        let flat = "Adds (10—15) to (21—25) Physical Damage";
        assert_eq!(found(flat, "crossbow")[0].2, Some(15.5));
        // The site has only the increase.
        let slow = "6% reduced Slowing Potency of Debuffs on You";
        assert_eq!(
            found(slow, "emerald"),
            [("stat_924253255", true, Some(6.0))]
        );
    }

    /// Everything that can be on an item to start with.
    #[test]
    fn nearly_all_mods_have_a_filter() {
        let mut missing = Vec::new();
        for class in &data().classes {
            let kind = ItemKind::of(&class.id).unwrap();
            for g in &class.pool.groups {
                if matches!(g.source, Source::Normal | Source::Bloodforged) {
                    for t in &g.tiers {
                        missing.extend(filters(&t.stat, &kind).err());
                    }
                }
            }
        }
        missing.sort();
        missing.dedup();
        println!("{}", missing.join("\n"));
        assert_eq!(missing.len(), 4);
    }

    #[test]
    fn further_fractured_mods_must_be_wanted() {
        let data = data();
        let class = data.class("ring").unwrap();
        let wanted = |family: &str| problem::Wanted {
            group: family.into(),
            min_level: 1,
        };
        let line = |count, families: &[&str]| problem::Line {
            count,
            mods: families.iter().map(|f| wanted(f)).collect(),
        };
        let own = Kind::Regular {
            group: class.pool.group_index("FireResistance").unwrap(),
            tier: 0,
        };
        // The ids in the group that begins with the number of fractured mods.
        let ids = |count: usize| -> Vec<String> {
            let resistances = line(count, &["FireResistance", "ColdResistance"]);
            let p = ring(vec![line(1, &["IncreasedLife"]), resistances]);
            let mods = [vec![own]];
            let w = Wanted {
                mods: &mods,
                fractured: true,
                max_mods: None,
            };
            let q = search(class, &p, &w, Rarity::Rare).unwrap();
            let group = &q["query"]["stats"][1];
            let filters = group["filters"].as_array().unwrap();
            let id = |f: &Value| f["id"].as_str().unwrap().to_string();
            let ids = filters.iter().map(id);
            ids.filter(|x| x.starts_with("fractured")).collect()
        };
        let life = "fractured.stat_3299347043";
        assert_eq!(ids(1), [life]);
        assert_eq!(ids(2), [life, "fractured.stat_4220027924"]);
    }

    #[test]
    fn useless_fractured_mods_are_counted_exactly() {
        for others in 0..=5 {
            let group = only_these_fractured(vec![json!({"id": "other"}); others]);
            let filters = group["filters"].as_array().unwrap();
            for useful in 0..=others {
                for useless in 0..=5 - useful {
                    let fractured = 1 + useful + useless;
                    let at_most = filters.iter().filter_map(|f| f["value"]["max"].as_u64());
                    let matches = useful + at_most.filter(|&n| fractured as u64 <= n).count();
                    let found = matches as u64 >= group["value"]["min"].as_u64().unwrap();
                    assert_eq!(found, useless == 0, "{others} {useful} {useless}");
                }
            }
        }
    }

    fn ring(lines: Vec<problem::Line>) -> Problem {
        Problem {
            base: Some("Sapphire Ring (x)".into()),
            class: "ring".into(),
            ilvl: 82,
            base_price: 1.0,
            rising: None,
            open: [0; 2],
            lines,
            methods: Methods::default(),
            detail: Detail::Fast,
        }
    }

    #[test]
    fn normal_bases() {
        let data = data();
        let query = |class: &str, base: Option<&str>| -> Value {
            let p = Problem {
                class: class.into(),
                base: base.map(str::to_string),
                ..ring(Vec::new())
            };
            let url = base_link(data.class(class).unwrap(), &p, "Standard").unwrap();
            println!("{url}");
            let (_, query) = url.split_once("?q=").unwrap();
            let mut bytes = Vec::new();
            let mut parts = query.split('%');
            bytes.extend(parts.next().unwrap().bytes());
            for p in parts {
                bytes.push(u8::from_str_radix(&p[..2], 16).unwrap());
                bytes.extend(p[2..].bytes());
            }
            serde_json::from_slice(&bytes).unwrap()
        };
        let types = |q: &Value| q["query"]["filters"]["type_filters"]["filters"].clone();
        let q = query("ring", Some("Sapphire Ring"));
        assert_eq!(q["query"]["type"], "Sapphire Ring");
        assert_eq!(types(&q)["rarity"]["option"], "normal");
        assert_eq!(types(&q)["ilvl"]["min"], 82);
        assert_eq!(q["query"]["stats"][0]["filters"], json!([]));
        assert_eq!(
            types(&query("ring", None))["category"]["option"],
            "accessory.ring"
        );
        let q = query("ring", Some("Penumbra Ring"));
        assert_eq!(types(&q)["rarity"]["option"], "rare");
        // The item level of a jewel doesn't matter.
        let q = query("ruby", None);
        assert_eq!(types(&q)["rarity"]["option"], "magic");
        assert_eq!(types(&q)["ilvl"], Value::Null);
    }

    #[test]
    fn a_link_holds_the_whole_search() {
        let data = data();
        let class = data.class("ring").unwrap();
        let first = |family: &str| Kind::Regular {
            group: class.pool.group_index(family).unwrap(),
            tier: 0,
        };
        let problem = ring(Vec::new());
        let mods = [
            vec![first("IncreasedLife")],
            vec![first("FireResistance"), first("ColdResistance")],
        ];
        let wanted = Wanted {
            mods: &mods,
            fractured: true,
            max_mods: Some(4),
        };
        let q = search(class, &problem, &wanted, Rarity::Rare).unwrap();
        assert_eq!(q["query"]["type"], "Sapphire Ring");
        let stats = &q["query"]["stats"];
        assert_eq!(stats[0]["filters"][0]["id"], "fractured.stat_3299347043");
        assert_eq!(stats[0]["filters"][1]["value"]["max"], 4);
        assert_eq!(stats[1]["filters"].as_array().unwrap().len(), 2);
        let url = link(class, &problem, &wanted, "HC Conquerors of Wraeclast").unwrap();
        println!("{url}");
        assert!(url.starts_with(&format!("{SITE}/HC%20Conquerors%20of%20Wraeclast?q=%7B%22")));
        assert!(
            url.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b":/?=%-._~".contains(&b))
        );
    }
}
