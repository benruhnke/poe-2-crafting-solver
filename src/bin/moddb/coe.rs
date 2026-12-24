//! Reads `coe.json`, the data export of Craft of Exile.
//!
//! The export has the modifiers, weights and base items of every item class, but no affix names.

use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::path::Path;

/// `id_mgroup` of the normal and the desecrated modifiers. Essence-only ones come with the essences.
const NORMAL: &str = "1";
const DESECRATED: &str = "10";
const LICHES: [&str; 3] = ["Amanamu", "Ulaman", "Kurgal"];
const UNKNOWN_WEIGHTS: &str =
    "The weights of its modifiers are unknown, so all of them count as equally likely.";

#[derive(Deserialize)]
struct Seq<T> {
    seq: Vec<T>,
}

#[derive(Deserialize)]
struct Modifier {
    id_modifier: String,
    /// The families, as a JSON list in a string.
    modgroups: Option<String>,
    affix: String,
    id_mgroup: String,
    /// The stat, with # for the numbers.
    name_modifier: String,
    /// Tag numbers, e.g. "|33|13|".
    mtypes: Option<String>,
}

#[derive(Deserialize)]
struct Tag {
    id_mtype: String,
    poedb_id: String,
}

#[derive(Deserialize)]
struct Tier {
    ilvl: String,
    weighting: String,
    /// One number or range for each # of the stat, as a JSON list in a string.
    nvalues: Option<String>,
}

#[derive(Deserialize)]
struct Essence {
    name_essence: String,
    /// `{class: [[tier, ...]]}`, as JSON in a string. Several tiers mean a random one of them.
    tiers: String,
}

#[derive(Deserialize)]
struct EssenceTier {
    #[serde(rename = "mod")]
    modifier: String,
    ilvl: String,
}

#[derive(Deserialize)]
struct Base {
    id_base: String,
    name_bitem: String,
    drop_level: String,
    implicits: Option<String>,
}

#[derive(Deserialize)]
struct Raw {
    modifiers: Seq<Modifier>,
    mtypes: Seq<Tag>,
    basemods: HashMap<String, Vec<String>>,
    tiers: HashMap<String, HashMap<String, Vec<Tier>>>,
    essences: Seq<Essence>,
    bitems: Seq<Base>,
}

pub struct Export {
    raw: Raw,
    /// Position in `raw.modifiers` by id.
    index: HashMap<String, usize>,
    tags: HashMap<String, String>,
    essences: Vec<(String, HashMap<String, Vec<Vec<EssenceTier>>>)>,
    /// The Lich of desecrated modifiers whose tags do not tell, by side, family and stat.
    liches: HashMap<[String; 3], String>,
}

/// A base item as stored in the database.
#[derive(Debug, PartialEq)]
pub struct BaseItem {
    pub name: String,
    pub level: u32,
    pub implicits: Vec<String>,
    pub max_quality: u32,
    pub max_prefixes: u32,
    pub max_suffixes: u32,
    pub rare_only: bool,
    pub unsupported: Option<String>,
}

type Res<T> = Result<T, Box<dyn Error>>;

fn json_list(text: Option<&str>) -> Res<Vec<serde_json::Value>> {
    match text {
        None | Some("") => Ok(Vec::new()),
        Some(t) => Ok(serde_json::from_str(t)?),
    }
}

/// `[Key|Text]` becomes Text, and line breaks become ", ".
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('[') {
        out += before;
        rest = match after.split_once(']') {
            Some((link, tail)) => {
                out += link.rsplit('|').next().unwrap_or(link);
                tail
            }
            None => after,
        };
    }
    out += rest;
    let parts = out.replace("\\n", "\n").replace("SEP", "\n");
    let parts: Vec<&str> = parts
        .split('\n')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(", ")
}

/// Puts the numbers into a stat, e.g. "+(5—8) to Strength".
fn stat(template: &str, values: &[serde_json::Value]) -> Res<String> {
    let number = |v: &serde_json::Value| {
        v.as_f64()
            .map(|x| x.to_string())
            .ok_or_else(|| format!("no number: {v}"))
    };
    let mut out = String::new();
    let mut values = values.iter();
    for c in template.chars() {
        if c != '#' {
            out.push(c);
            continue;
        }
        match values
            .next()
            .ok_or_else(|| format!("too few numbers for '{template}'"))?
        {
            serde_json::Value::Array(range) => match range.as_slice() {
                [a, b] if a != b => out += &format!("({}—{})", number(a)?, number(b)?),
                [a, ..] => out += &number(a)?,
                [] => return Err(format!("empty range for '{template}'").into()),
            },
            v => out += &number(v)?,
        }
    }
    Ok(clean(&out))
}

/// The stat without numbers and without the order of its parts, to compare the two sources.
fn stat_key(text: &str) -> String {
    let mut out = String::new();
    for c in clean(text).to_lowercase().chars() {
        let c = if c.is_ascii_digit() { '#' } else { c };
        if !(c == '#' && out.ends_with('#')) {
            out.push(c);
        }
    }
    let mut parts: Vec<&str> = out.split(", ").collect();
    parts.sort_unstable();
    parts.join(", ")
}

fn family_key(families: &str) -> String {
    let mut parts: Vec<&str> = families.split('+').collect();
    parts.sort_unstable();
    parts.join("+")
}

impl Export {
    /// `liches` is the text of `desecrated_lich.tsv`: `lich  side  family  stat`.
    pub fn read(path: &Path, liches: &str) -> Res<Export> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text, liches).map_err(|e| format!("{}: {e}", path.display()).into())
    }

    fn parse(text: &str, liches: &str) -> Res<Export> {
        let mut raw: Raw = serde_json::from_str(text)?;
        let index = raw.modifiers.seq.iter().enumerate();
        let index = index.map(|(i, m)| (m.id_modifier.clone(), i)).collect();
        let tags = std::mem::take(&mut raw.mtypes.seq);
        let essences = std::mem::take(&mut raw.essences.seq);
        let liches = super::build::table_lines(liches)
            .map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
                [lich, side, family, stat] if LICHES.contains(&lich) => Ok((
                    [side.to_string(), family_key(family), stat_key(stat)],
                    lich.to_string(),
                )),
                _ => Err(format!("expected lich, side, family and stat in '{line}'")),
            })
            .collect::<Result<_, _>>()?;
        Ok(Export {
            raw,
            index,
            tags: tags.into_iter().map(|t| (t.id_mtype, t.poedb_id)).collect(),
            essences: essences
                .into_iter()
                .map(|e| Ok((e.name_essence, serde_json::from_str(&e.tiers)?)))
                .collect::<Res<_>>()?,
            liches,
        })
    }

    fn modifier(&self, id: &str) -> Res<&Modifier> {
        let i = self.index.get(id);
        let i = i.ok_or_else(|| format!("unknown modifier {id}"))?;
        Ok(&self.raw.modifiers.seq[*i])
    }

    fn tiers(&self, id: &str, class: &str) -> &[Tier] {
        let tiers = self.raw.tiers.get(id).and_then(|t| t.get(class));
        tiers.map_or(&[], Vec::as_slice)
    }

    fn families(m: &Modifier) -> Res<String> {
        let families = json_list(m.modgroups.as_deref().filter(|g| *g != "null"))?;
        let families: Vec<&str> = families.iter().filter_map(|f| f.as_str()).collect();
        Ok(families.join("+"))
    }

    fn tag_names(&self, m: &Modifier) -> Vec<&str> {
        let ids = m.mtypes.as_deref().unwrap_or("").split('|');
        ids.filter_map(|id| self.tags.get(id).map(String::as_str))
            .collect()
    }

    /// The modifiers of a class (its `id_base`) as a TSV file with a `section` column. Problems
    /// that do not stop the import are added to `warnings`.
    pub fn mods_tsv(&self, class: &str, warnings: &mut Vec<String>) -> Res<String> {
        let ids = self.raw.basemods.get(class);
        let ids = ids.ok_or_else(|| format!("no modifiers for id_base {class}"))?;
        let mut out = String::from(
            "# Source: Craft of Exile data export (coe.json). It has no affix names. Weights of 1 are placeholders.\n\
             section\tside\tfamily\tlevel\tweight\tname\tstat\ttags\n",
        );
        let mut push = |section: &str,
                        side: &str,
                        family: &str,
                        tier: &Tier,
                        name: &str,
                        stat: &str,
                        tags: &str| {
            let (level, weight) = (&tier.ilvl, &tier.weighting);
            let weight = if section.ends_with("essence") {
                "0"
            } else {
                weight
            };
            out += &format!(
                "{section}\t{side}\t{family}\t{level}\t{weight}\t{name}\t{stat}\t{tags}\n"
            );
        };
        for id in ids {
            let m = self.modifier(id)?;
            let (section, side) = match (m.affix.as_str(), m.id_mgroup.as_str()) {
                ("corrupted", _) => ("corrupted", "implicit"),
                (side @ ("prefix" | "suffix"), NORMAL) => ("normal", side),
                (side @ ("prefix" | "suffix"), DESECRATED) => ("desecrated", side),
                // Runes, and mods that only an essence gives.
                _ => continue,
            };
            let family = Self::families(m)?;
            for tier in self.tiers(id, class) {
                let text = stat(&m.name_modifier, &json_list(tier.nvalues.as_deref())?)?;
                let mut tags = self.tag_names(m);
                let mut name = String::new();
                let lich_tag;
                if section == "desecrated" {
                    let known = LICHES
                        .iter()
                        .find(|l| tags.iter().any(|t| t.starts_with(&l.to_lowercase())));
                    let key = || [side.into(), family_key(&family), stat_key(&m.name_modifier)];
                    let lich = known
                        .map(|l| l.to_string())
                        .or_else(|| self.liches.get(&key()).cloned());
                    if let Some(l) = lich {
                        name = if side == "prefix" {
                            format!("{l}'s")
                        } else {
                            format!("of {l}")
                        };
                        if known.is_none() {
                            lich_tag = format!("{}_mod", l.to_lowercase());
                            tags.push(&lich_tag);
                        }
                    }
                }
                push(section, side, &family, tier, &name, &text, &tags.join("|"));
            }
        }
        let names: HashSet<&str> = self.essences.iter().map(|e| e.0.as_str()).collect();
        for (name, classes) in &self.essences {
            // These replace a mod of a Rare item, the others turn a Magic item into a Rare one.
            let section = if name.starts_with("Lesser ")
                || name.starts_with("Greater ")
                || names.contains(format!("Lesser {name}").as_str())
            {
                "essence"
            } else {
                "perfect_essence"
            };
            for choices in classes.get(class).into_iter().flatten() {
                let mut found = Vec::new();
                for t in choices {
                    match self.essence_tier(t, class, ids)? {
                        Some((m, tier)) => {
                            let values = json_list(tier.nvalues.as_deref())?;
                            found.push((
                                m,
                                Self::families(m)?,
                                tier,
                                stat(&m.name_modifier, &values)?,
                            ));
                        }
                        None => warnings.push(format!(
                            "{name}: the export has no tier of modifier {} with level {}",
                            t.modifier, t.ilvl
                        )),
                    }
                }
                // One of several mods at random: all of them get the same text, as on PoE2DB. The
                // Abyssal Mark is not random, its two sides have the same text.
                let mut texts: Vec<String> = Vec::new();
                for f in &found {
                    if !texts.contains(&f.3) {
                        texts.push(f.3.clone());
                    }
                }
                let text = texts.join(" or ");
                for (m, family, tier, _) in &found {
                    let tags = self.tag_names(m).join("|");
                    push(section, &m.affix, family, tier, name, &text, &tags);
                }
            }
        }
        Ok(out)
    }

    /// The tier an essence gives. Some essences refer to an outdated modifier; then it is the tier
    /// with the same level of the normal modifier of that family.
    fn essence_tier<'a>(
        &'a self,
        t: &EssenceTier,
        class: &str,
        ids: &'a [String],
    ) -> Res<Option<(&'a Modifier, &'a Tier)>> {
        let of = |id: &str| {
            let mut tiers = self.tiers(id, class).iter();
            tiers.find(|x| x.ilvl == t.ilvl)
        };
        let listed = self.modifier(&t.modifier)?;
        if let Some(tier) = of(&t.modifier) {
            return Ok(Some((listed, tier)));
        }
        for id in ids {
            let m = self.modifier(id)?;
            if m.id_mgroup == NORMAL && m.affix == listed.affix && m.modgroups == listed.modgroups {
                if let Some(tier) = of(id) {
                    return Ok(Some((m, tier)));
                }
            }
        }
        Ok(None)
    }

    /// The base items of a class by level and name. `known_weights` is false if the export has no
    /// real weight for any normal modifier of the class.
    pub fn bases(&self, class: &str, known_weights: bool) -> Res<Vec<BaseItem>> {
        let mut bases: Vec<BaseItem> = Vec::new();
        for b in self.raw.bitems.seq.iter().filter(|b| b.id_base == class) {
            let mut implicits = Vec::new();
            for i in json_list(b.implicits.as_deref())? {
                let text = i.as_str().ok_or("an implicit is not a text")?;
                implicits.extend(text.split("SEP").map(clean).filter(|t| !t.is_empty()));
            }
            let level = b.drop_level.parse()?;
            let base = base_item(&b.name_bitem, level, implicits, known_weights);
            // The export lists some bases twice, with other defences.
            if !bases.contains(&base) {
                bases.push(base);
            }
        }
        distinct_names(&mut bases);
        bases.sort_by(|a, b| (a.level, &a.name).cmp(&(b.level, &b.name)));
        Ok(bases)
    }
}

/// Bases that are only found as Rare items (Ben), and nothing makes an item Magic or Normal again:
/// what a Fragmented Mirror offers, then the amulets from Breach. The export doesn't say so.
const RARE_ONLY: [&str; 11] = [
    "Dusk Ring",
    "Gloam Ring",
    "Penumbra Ring",
    "Tenebrous Ring",
    "Dusk Amulet",
    "Gloam Amulet",
    "Penumbra Amulet",
    "Tenebrous Amulet",
    "Lament Amulet",
    "Portent Amulet",
    "Absent Amulet",
];

/// Bases whose limits the export has from before a change of the game, with the current text (Ben,
/// and PoE2DB). The export still has -1 prefix and -1 suffix for this one.
const NEW_LIMITS: [(&str, &str); 1] = [("Distorted Amulet", "-1 Suffix Modifier allowed")];

/// Reads what the implicits say about crafting.
fn base_item(name: &str, level: u32, mut implicits: Vec<String>, known_weights: bool) -> BaseItem {
    if let Some((_, text)) = NEW_LIMITS.iter().find(|(b, _)| *b == name) {
        implicits.retain(|t| !t.ends_with("Modifier allowed"));
        implicits.push(text.to_string());
    }
    let mut item = BaseItem {
        name: name.to_string(),
        level,
        implicits,
        max_quality: 20,
        max_prefixes: 3,
        max_suffixes: 3,
        rare_only: RARE_ONLY.iter().any(|b| name.starts_with(b)),
        unsupported: None,
    };
    for text in &item.implicits {
        let Some((number, what)) = text.split_once(' ') else {
            continue;
        };
        let what = what.replace("Modifiers", "Modifier");
        if what == "to Maximum Quality" {
            let more: u32 = number.trim_matches(['+', '%']).parse().unwrap_or(0);
            item.max_quality += more;
        }
        let limit = match what.as_str() {
            "Prefix Modifier allowed" => &mut item.max_prefixes,
            "Suffix Modifier allowed" => &mut item.max_suffixes,
            _ => continue,
        };
        if let Ok(change) = number.parse::<i32>() {
            *limit = limit.saturating_add_signed(change);
        }
    }
    item.unsupported = (!known_weights).then(|| UNKNOWN_WEIGHTS.to_string());
    item
}

/// Bases with the same name get their level or their implicits added, so that a name is enough to
/// choose one.
fn distinct_names(bases: &mut [BaseItem]) {
    let mut same: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, b) in bases.iter().enumerate() {
        same.entry(b.name.clone()).or_default().push(i);
    }
    for (name, group) in same.iter().filter(|(_, g)| g.len() > 1) {
        let levels: HashSet<u32> = group.iter().map(|&i| bases[i].level).collect();
        for &i in group {
            let b = &mut bases[i];
            if levels.len() == group.len() {
                b.name = format!("{name} (level {})", b.level);
            } else if !b.implicits.is_empty() {
                b.name = format!("{name} ({})", b.implicits.join(", "));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPORT: &str = r##"{
        "modifiers": {"seq": [
            {"id_modifier": "1", "modgroups": "[\"Life\"]", "affix": "prefix", "id_mgroup": "1", "name_modifier": "+# to [Life|maximum Life]", "mtypes": "|7|"},
            {"id_modifier": "2", "modgroups": "[\"X\",\"Y\"]", "affix": "suffix", "id_mgroup": "10", "name_modifier": "#% more A, # B", "mtypes": ""},
            {"id_modifier": "3", "modgroups": null, "affix": "socket", "id_mgroup": "1", "name_modifier": "rune", "mtypes": null},
            {"id_modifier": "4", "modgroups": "[\"Life\"]", "affix": "prefix", "id_mgroup": "1", "name_modifier": "old", "mtypes": ""}]},
        "mtypes": {"seq": [{"id_mtype": "7", "poedb_id": "life"}]},
        "basemods": {"9": ["1", "2", "3"]},
        "tiers": {
            "1": {"9": [{"ilvl": "1", "weighting": "500", "nvalues": "[[1.5,4]]"}, {"ilvl": "8", "weighting": "250", "nvalues": "[[5,5]]"}]},
            "2": {"9": [{"ilvl": "65", "weighting": "1", "nvalues": "[[1,2],3]"}]},
            "3": {"9": [{"ilvl": "1", "weighting": "1", "nvalues": null}]}},
        "essences": {"seq": [
            {"name_essence": "Lesser Essence of Life", "tiers": "{\"9\":[[{\"mod\":\"4\",\"ilvl\":\"8\"}]]}"},
            {"name_essence": "Essence of Life", "tiers": "{\"9\":[[{\"mod\":\"1\",\"ilvl\":\"99\"}]]}"},
            {"name_essence": "Essence of Woe", "tiers": "{\"9\":[[{\"mod\":\"1\",\"ilvl\":\"1\"},{\"mod\":\"1\",\"ilvl\":\"8\"}]]}"}]},
        "bitems": {"seq": [
            {"id_base": "9", "name_bitem": "B", "drop_level": "5", "implicits": "[\"+20% to Maximum QualitySEP5% less\"]"},
            {"id_base": "9", "name_bitem": "A", "drop_level": "5", "implicits": "[\"+2 Prefix Modifiers allowed\",\"-1 Suffix Modifier allowed\"]"},
            {"id_base": "9", "name_bitem": "C", "drop_level": "1", "implicits": null},
            {"id_base": "9", "name_bitem": "C", "drop_level": "1", "implicits": ""},
            {"id_base": "9", "name_bitem": "C", "drop_level": "2", "implicits": null},
            {"id_base": "8", "name_bitem": "D", "drop_level": "1", "implicits": null}]}}"##;

    fn export() -> Export {
        let liches = "lich\tside\tfamily\tstat\nUlaman\tsuffix\tY+X\t# B, #% more A\n";
        Export::parse(EXPORT, liches).unwrap()
    }

    #[test]
    fn modifiers_as_tsv() {
        let mut warnings = Vec::new();
        let tsv = export().mods_tsv("9", &mut warnings).unwrap();
        let rows: Vec<&str> = tsv.lines().skip(2).collect();
        assert_eq!(
            rows,
            [
                "normal\tprefix\tLife\t1\t500\t\t+(1.5—4) to maximum Life\tlife",
                "normal\tprefix\tLife\t8\t250\t\t+5 to maximum Life\tlife",
                "desecrated\tsuffix\tX+Y\t65\t1\tof Ulaman\t(1—2)% more A, 3 B\tulaman_mod",
                // Modifier 4 has no tiers here, so it is the same tier of the current modifier.
                "essence\tprefix\tLife\t8\t0\tLesser Essence of Life\t+5 to maximum Life\tlife",
                "perfect_essence\tprefix\tLife\t1\t0\tEssence of Woe\t+(1.5—4) to maximum Life or +5 to maximum Life\tlife",
                "perfect_essence\tprefix\tLife\t8\t0\tEssence of Woe\t+(1.5—4) to maximum Life or +5 to maximum Life\tlife",
            ]
        );
        assert_eq!(warnings.len(), 1);
        assert!(export().mods_tsv("8", &mut warnings).is_err());
    }

    #[test]
    fn base_items() {
        let bases = export().bases("9", true).unwrap();
        let names: Vec<&str> = bases.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["C (level 1)", "C (level 2)", "A", "B"]);
        let limits = |b: &BaseItem| (b.max_quality, b.max_prefixes, b.max_suffixes);
        assert_eq!(limits(&bases[0]), (20, 3, 3));
        assert_eq!(bases[0].unsupported, None);
        assert_eq!(limits(&bases[2]), (20, 5, 2));
        assert_eq!(limits(&bases[3]), (40, 3, 3));
        assert_eq!(bases[3].implicits, ["+20% to Maximum Quality", "5% less"]);
        assert_eq!(bases[3].unsupported, None);
        let unknown = export().bases("9", false).unwrap();
        assert_eq!(unknown[3].unsupported.as_deref(), Some(UNKNOWN_WEIGHTS));
    }
}
