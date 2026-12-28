//! Reading the texts of mods.

use super::transform::TRANSFORMED;
use crate::craft::side_name;
use crate::data::{Group, Source};
use crate::tr;

/// Text without its numbers: "+(41—45)% to Fire Resistance" gives "to Fire Resistance".
pub(super) fn without_numbers(stat: &str) -> String {
    let text: String = stat
        .chars()
        .filter(|c| !(c.is_ascii_digit() || "()—–-+%.".contains(*c)))
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Only the numbers of a stat, e.g. "41 45".
pub(super) fn numbers(stat: &str) -> String {
    let text: String = stat
        .chars()
        .map(|c| if c.is_ascii_digit() { c } else { ' ' })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The stat with X for every range: "+(41—45)% to Fire Resistance" gives "+X% to Fire Resistance".
fn with_x(stat: &str) -> String {
    let mut out = String::new();
    let mut rest = stat;
    while let Some((before, after)) = rest.split_once('(') {
        out += before;
        rest = match after.split_once(')') {
            Some((range, tail))
                if range
                    .chars()
                    .all(|c| c.is_ascii_digit() || "—–-.".contains(c)) =>
            {
                out.push('X');
                tail
            }
            _ => {
                out.push('(');
                after
            }
        };
    }
    out + rest
}

/// Readable name of a mod group, e.g. "Fire Resistance".
pub fn group_label(g: &Group) -> String {
    if g.source == Source::Transformed {
        return g.name[TRANSFORMED.len()..].to_string();
    }
    if g.source != Source::Normal {
        return with_x(&g.tiers[0].stat);
    }
    let parts: Vec<String> =
        without_numbers(&g.tiers.last().map_or(String::new(), |t| t.stat.clone()))
            .split(',')
            .map(|p| {
                p.trim()
                    .trim_start_matches("to ")
                    .replace("Adds to ", "Adds ")
            })
            .collect();
    parts.join(", ").replace(" ,", ",")
}

/// The same with its side. Some mods exist as a prefix and as a suffix, like item rarity on rings.
pub fn label_with_side(g: &Group) -> String {
    tr!("common.with_side", mod = group_label(g), side = side_name(g.side))
}

/// Does the group contain different mods (e.g. ignite, chill and shock duration)?
pub fn is_mixed_group(g: &Group) -> bool {
    g.tiers
        .iter()
        .any(|t| without_numbers(&t.stat) != without_numbers(&g.tiers[0].stat))
}

/// A stat without spaces and punctuation, to compare texts from different sources.
pub(super) fn plain(stat: &str) -> String {
    let keep = stat
        .chars()
        .filter(|c| c.is_alphanumeric() || "%+".contains(*c));
    keep.collect::<String>().to_lowercase()
}
