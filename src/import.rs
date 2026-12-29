//! Reads the text the game puts on the clipboard for an item, and finds its mods in the database.
//!
//! Ctrl+Alt+C gives a line in braces before each mod, with its side, and the range of each roll:
//!
//! ```text
//! { Fractured Suffix Modifier "of the Ice" (Tier: 2) — Elemental, Cold, Resistance }
//! +37(36-40)% to Cold Resistance
//! ```
//!
//! Ctrl+C, and the trade site, only give the second line without the range. Then the side follows from
//! the mod, and the tier from the roll. That can be wrong if two mods add up to one line.

use crate::craft::{Item, ItemMod, ItemRarity, Kind};
use crate::data::{Side, Source};
use crate::problem::{GameData, ItemClass, Line, Problem, Wanted};
use crate::tr;

/// An item read from a text.
#[derive(Clone, Debug)]
pub struct Imported {
    pub item: Item,
    /// The base as in `ItemClass::bases`, or `None` if the class has no such base.
    pub base: Option<String>,
    pub item_level: Option<u32>,
    /// Price in the seller's note, with the currency as the trade site writes it.
    pub price: Option<(f64, String)>,
    /// What could not be read for sure, for the player to check.
    pub notes: Vec<String>,
}

impl Imported {
    /// Why the costs of this plan are not exact for the item.
    pub fn differences(&self, plan: &Problem, class: &ItemClass) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        let base = class
            .bases
            .iter()
            .find(|b| Some(&b.name) == self.base.as_ref());
        if let Some(b) = base {
            let quality = b.max_quality != plan.max_quality(class)? && !class.catalysts.is_empty();
            if quality || b.max_affixes() != plan.max_affixes(class)? {
                out.push(tr!("import.other_base", base = b.name));
            }
        }
        let level = self.item_level.filter(|_| !class.is_jewel());
        if let Some(level) = level {
            let needed = plan.min_ilvl(class);
            let between = |l: u32| l > level.min(plan.ilvl) && l <= level.max(plan.ilvl);
            let groups = class
                .pool
                .groups
                .iter()
                .filter(|g| g.source == Source::Normal);
            if level < needed {
                out.push(tr!("import.level_too_low", level = level, needed = needed));
            } else if groups.flat_map(|g| &g.tiers).any(|t| between(t.level)) {
                out.push(tr!("import.level_differs", level = level, plan = plan.ilvl));
            }
        }
        Ok(out)
    }
}

/// Does the text look like an item?
pub fn is_item(text: &str) -> bool {
    text.lines().any(|l| l.starts_with("Rarity: "))
}

/// Read an item that should be of this class. The other classes in `data` are only used to say what
/// it is instead.
pub fn read_item(text: &str, class: &ItemClass, data: &GameData) -> Result<Imported, String> {
    let copied = Copied::new(text)?;
    let lines = &copied.lines;
    for (line, why) in [
        ("Corrupted", tr!("import.corrupted")),
        ("Twice Corrupted", tr!("import.corrupted")),
        ("Mirrored", tr!("import.mirrored")),
        ("Sanctified", tr!("import.sanctified")),
        ("Unmodifiable", tr!("import.unmodifiable")),
        ("Desecrated Prefix", tr!("import.reveal_first")),
        ("Desecrated Suffix", tr!("import.reveal_first")),
    ] {
        if lines.contains(&line) {
            return Err(why.into());
        }
    }

    let mut notes = Vec::new();
    let title = copied.title();
    let base = find_base(class, &copied);
    if base.is_none() {
        let other = data
            .classes
            .iter()
            .find(|c| find_base(c, &copied).is_some());
        match other {
            Some(c) => {
                let (c, class) = (&c.name, &class.name);
                return Err(tr!("import.other_type", other = c, class = class));
            }
            None => notes.push(tr!(
                "import.unknown_base",
                title = title,
                class = class.name
            )),
        }
    }

    let mut mods = Vec::new();
    if lines.iter().any(|l| affix_side(l).is_some()) {
        for (header, stats) in described_mods(lines) {
            let Some(side) = affix_side(header) else {
                continue; // implicits and enchantments
            };
            mods.push(described_mod(class, header, side, &stats, &mut notes));
        }
    } else {
        mods = plain_mods(class, &copied.sections(), &mut notes);
        if !mods.is_empty() {
            notes.push(tr!("import.no_details").into());
        }
    }
    if lines.contains(&"Fractured Item") && !mods.iter().any(|m| m.fractured) {
        notes.push(tr!("import.which_fractured").into());
    }
    Ok(Imported {
        item: Item {
            rarity: copied.rarity,
            // Nothing else allows a second crafted mod.
            rune: mods.iter().filter(|m| m.crafted).count() > 1,
            mods,
            ..Item::base()
        },
        base: base.map(str::to_string),
        item_level: copied.item_level(),
        price: copied.value("Note: ").and_then(price),
        notes,
    })
}

/// Turn an item into a target: its base, its item level, and each of its mods at this tier or a
/// better one. The rest stays as in `plan`. The item can be one that can't be crafted on, because
/// only another one like it gets made. Also returns what the player should check.
pub fn read_target(
    text: &str,
    data: &GameData,
    plan: &Problem,
) -> Result<(Problem, Vec<String>), String> {
    let copied = Copied::new(text)?;
    let bases = data
        .classes
        .iter()
        .filter_map(|c| Some((c, find_base(c, &copied)?)));
    // "Runeforged Shortbow" also contains the name of an ordinary one.
    let (class, base) = bases
        .max_by_key(|(_, base)| plain_name(base).len())
        .ok_or_else(|| tr!("import.unknown_type", title = copied.title()))?;

    let mut notes = Vec::new();
    let mut kinds = Vec::new();
    if copied.lines.iter().any(|l| affix_side(l).is_some()) {
        for (header, stats) in described_mods(&copied.lines) {
            let Some(side) = affix_side(header) else {
                continue; // implicits and enchantments
            };
            let mut unsure = Vec::new();
            match described_mod(class, header, side, &stats, &mut unsure).kind {
                kind @ (Kind::Regular { .. } | Kind::Special(_)) => {
                    kinds.push(kind);
                    notes.extend(unsure);
                }
                _ => notes.push(tr!("import.left_out", text = stats.join(" "))),
            }
        }
    } else {
        let mods = plain_mods(class, &copied.sections(), &mut notes);
        kinds.extend(mods.iter().map(|m| m.kind));
        if !mods.is_empty() {
            notes.push(tr!("import.no_details").into());
        }
    }
    if kinds.is_empty() && copied.rarity != ItemRarity::Normal {
        notes.push(tr!("import.no_mods").into());
    }

    let mut lines: Vec<Line> = Vec::new();
    for kind in kinds {
        let (group, tier) = match kind {
            Kind::Regular { group, tier } => (group, tier),
            Kind::Special(i) => (class.exclusive_groups[i], 0),
            _ => continue,
        };
        let g = &class.pool.groups[group];
        if lines.iter().all(|l| l.mods[0].group != g.name) {
            let mods = vec![Wanted {
                group: g.name.clone(),
                min_level: g.tiers[tier].level,
            }];
            lines.push(Line { count: 1, mods });
        }
    }
    let mut target = Problem {
        class: class.id.clone(),
        base: Some(base.to_string()).filter(|_| !class.is_jewel()),
        lines,
        open: [0; 2],
        ..plan.clone()
    };
    if !class.is_jewel() {
        // The solver does not offer lower ones, and the database can know another level for a mod.
        let level = copied.item_level().unwrap_or(plan.ilvl);
        target.ilvl = level.max(target.min_ilvl(class)).clamp(65, 100);
    }
    if target.check(data).is_err() {
        // Two mods from essences need this rune.
        let mut with_rune = target.clone();
        with_rune.methods.rune = true;
        if with_rune.check(data).is_ok() {
            target = with_rune;
        }
    }
    Ok((target, notes))
}

/// The text of an identified Normal, Magic or Rare item.
struct Copied<'a> {
    rarity: ItemRarity,
    lines: Vec<&'a str>,
}

impl<'a> Copied<'a> {
    fn new(text: &'a str) -> Result<Self, String> {
        if !is_item(text) {
            return Err(tr!("import.not_an_item").into());
        }
        let mut copied = Copied {
            rarity: ItemRarity::Normal,
            lines: text.lines().map(str::trim).collect(),
        };
        copied.rarity = match copied.value("Rarity: ") {
            Some("Normal") => ItemRarity::Normal,
            Some("Magic") => ItemRarity::Magic,
            Some("Rare") => ItemRarity::Rare,
            other => {
                let other = other.unwrap_or(tr!("import.unknown_rarity"));
                return Err(tr!("import.rarity", other = other));
            }
        };
        if copied.lines.iter().any(|l| l.starts_with("Unidentified")) {
            return Err(tr!("import.unidentified").into());
        }
        Ok(copied)
    }

    fn sections(&self) -> Vec<&[&'a str]> {
        self.lines.split(|l| l.starts_with("-----")).collect()
    }

    /// The rest of the line that starts like this.
    fn value(&self, key: &str) -> Option<&'a str> {
        let rest = self.lines.iter().find_map(|l| l.strip_prefix(key));
        rest.map(str::trim)
    }

    /// The line with the base.
    fn title(&self) -> &'a str {
        let first = self.sections()[0].iter().rfind(|l| !l.is_empty());
        first.copied().unwrap_or("")
    }

    fn item_level(&self) -> Option<u32> {
        self.value("Item Level: ")?.parse().ok()
    }
}

/// The name of a base in the game. Some have their level or implicits added, see `distinct_names`.
fn plain_name(base: &str) -> &str {
    base.split(" (").next().unwrap_or(base)
}

/// The base of a class with the name of the item. Magic items have their affixes around it. Of
/// several with the same name, the one whose implicits fit best.
fn find_base<'a>(class: &'a ItemClass, item: &Copied) -> Option<&'a str> {
    let title = format!(" {} ", item.title());
    let named = class.bases.iter().filter(|b| {
        let name = format!(" {} ", plain_name(&b.name));
        title.contains(&name)
    });
    let longest = named.clone().map(|b| plain_name(&b.name).len()).max()?;
    let same: Vec<_> = named
        .filter(|b| plain_name(&b.name).len() == longest)
        .collect();
    if let [one] = same[..] {
        return Some(&one.name);
    }
    let words = |l: &str| stat(&l.replace(" (implicit)", "")).words;
    let known: Vec<_> = item.lines.iter().map(|l| words(l)).collect();
    let fit = |implicits: &[String]| -> i32 {
        let found = implicits.iter().map(|i| known.contains(&words(i)));
        found.map(|f| if f { 1 } else { -1 }).sum()
    };
    let best = same.iter().rev().max_by_key(|b| fit(&b.implicits))?;
    Some(&best.name)
}

/// "~b/o 10 divine"
fn price(note: &str) -> Option<(f64, String)> {
    let mut words = note.split_whitespace();
    let kind = words.next()?;
    let amount = words.next()?.parse().ok()?;
    (kind == "~b/o" || kind == "~price").then_some((amount, words.next()?.to_string()))
}

/// The side in the line before a prefix or suffix.
fn affix_side(line: &str) -> Option<Side> {
    let kind = line.strip_prefix('{')?.split(['"', '(', '—']).next()?;
    if kind.contains("Prefix Modifier") {
        Some(Side::Prefix)
    } else if kind.contains("Suffix Modifier") {
        Some(Side::Suffix)
    } else {
        None
    }
}

/// Each line in braces with the lines below it that belong to the mod.
fn described_mods<'a>(lines: &[&'a str]) -> Vec<(&'a str, Vec<&'a str>)> {
    let mut out: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut open = false;
    let mut explanation = false;
    for &l in lines {
        if l.starts_with('{') {
            out.push((l, Vec::new()));
            (open, explanation) = (true, false);
        } else if l.starts_with("-----") {
            open = false;
        } else if open && !l.is_empty() {
            // Explanations of keywords are in parentheses, over one or more lines.
            explanation |= l.starts_with('(') && stat(l).numbers.is_empty();
            if !explanation {
                out.last_mut().expect("open").1.push(l);
            }
            explanation &= !l.ends_with(')');
        }
    }
    out
}

fn described_mod(
    class: &ItemClass,
    header: &str,
    side: Side,
    lines: &[&str],
    notes: &mut Vec<String>,
) -> ItemMod {
    let marked = |kind: &str| {
        let (head, tag) = (format!("{kind} "), format!("({})", kind.to_lowercase()));
        header[1..]
            .trim_start()
            .split('"')
            .next()
            .unwrap_or("")
            .contains(&head)
            || lines.iter().any(|l| l.ends_with(&tag))
    };
    let flags = [marked("Fractured"), marked("Desecrated"), marked("Crafted")];
    let text = lines.join(" ");
    if text.contains("Mark of the Abyssal Lord") {
        return ItemMod {
            crafted: true,
            ..ItemMod::new(Kind::Mark(side.into()))
        };
    }
    let kind = match find_mod(class, Some(side), &stat(&text), flags) {
        Some((kind, SAME)) => kind,
        Some((kind, _)) => {
            let known = match kind {
                Kind::Regular { group, tier } => &class.pool.groups[group].tiers[tier].stat,
                Kind::Special(i) => &class.exclusives[i].stat,
                _ => unreachable!("only mods with a text are found"),
            };
            notes.push(tr!("import.other_ranges", text = text, known = known));
            kind
        }
        None => {
            notes.push(tr!("import.not_in_database", text = text));
            Kind::Other(side.into())
        }
    };
    with_flags(class, kind, flags)
}

/// `flags`: fractured, desecrated, crafted.
fn with_flags(class: &ItemClass, kind: Kind, flags: [bool; 3]) -> ItemMod {
    let always_fractured = match kind {
        Kind::Regular { group, .. } => {
            let g = &class.pool.groups[group];
            g.always_fractured() || g.source == Source::Bloodforged
        }
        _ => false,
    };
    let only_essence = matches!(kind, Kind::Regular { group, .. } if class.pool.groups[group].source == Source::Essence);
    ItemMod {
        kind,
        fractured: flags[0] || always_fractured,
        desecrated: flags[1] || matches!(kind, Kind::Special(_)),
        crafted: flags[2] || only_essence,
    }
}

/// Mods from a text without the lines in braces.
fn plain_mods(class: &ItemClass, sections: &[&[&str]], notes: &mut Vec<String>) -> Vec<ItemMod> {
    const TAGS: [&str; 3] = [" (fractured)", " (desecrated)", " (crafted)"];
    let flags = |lines: &[&str]| TAGS.map(|t| lines.iter().any(|l| l.ends_with(t)));
    let find = |lines: &[&str]| {
        let flags = flags(lines);
        // The sum of two mods is out of range, so don't guess.
        let found = find_mod(class, None, &stat(&lines.join(" ")), flags);
        let (kind, _) = found.filter(|x| x.1 >= POSSIBLE)?;
        Some(with_flags(class, kind, flags))
    };
    let after = sections
        .iter()
        .position(|s| s.iter().any(|l| l.starts_with("Item Level: ")));
    let rest = &sections[after.map_or(1, |i| i + 1).min(sections.len())..];
    for section in rest {
        let other = |l: &&&str| {
            !l.is_empty()
                && ![" (implicit)", " (rune)", " (enchant)"]
                    .iter()
                    .any(|t| l.ends_with(t))
        };
        let mut lines: Vec<&str> = section.iter().filter(other).copied().collect();
        let mut mods = Vec::new();
        while !lines.is_empty() {
            // Two lines of one mod first, because each line can be a mod of its own as well.
            let pair = (1..lines.len()).find_map(|i| Some((find(&[lines[0], lines[i]])?, i)));
            if let Some((m, i)) = pair {
                mods.push(Ok(m));
                lines.remove(i);
            } else {
                mods.push(find(&lines[..1]).ok_or(lines[0]));
            }
            lines.remove(0);
        }
        if mods.iter().any(Result::is_ok) {
            let mut out = Vec::new();
            for m in mods {
                match m {
                    Ok(m) => out.push(m),
                    Err(line) => notes.push(tr!("import.not_recognised", line = line)),
                }
            }
            return out;
        }
    }
    Vec::new()
}

/// A number of a stat: its roll, and the range in parentheses if there is one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Number {
    roll: Option<f64>,
    range: Option<[f64; 2]>,
}

/// A stat without the order of its lines, which differs between the game and the database.
struct Stat {
    words: Vec<String>,
    numbers: Vec<Number>,
}

fn stat(text: &str) -> Stat {
    let mut text = text.replace('’', "'");
    for tag in [
        " (fractured)",
        " (desecrated)",
        " (crafted)",
        " — Unscalable Value",
    ] {
        text = text.replace(tag, "");
    }
    let mut out = Stat {
        words: Vec::new(),
        numbers: Vec::new(),
    };
    let mut rest = text.as_str();
    let mut follows = false; // a number ends right here
    while let Some(c) = rest.chars().next() {
        let range = rest.strip_prefix('(').and_then(range);
        if let Some((range, len)) = range {
            match out.numbers.last_mut() {
                Some(n) if follows => n.range = Some(range),
                _ => out.numbers.push(Number {
                    roll: None,
                    range: Some(range),
                }),
            }
            rest = &rest[len + 1..];
            follows = false;
        } else if let Some((roll, len)) = number(rest) {
            out.numbers.push(Number {
                roll: Some(roll),
                range: None,
            });
            rest = &rest[len..];
            follows = true;
        } else {
            follows = false;
            let len = rest
                .find(|c: char| !(c.is_alphabetic() || c == '\''))
                .unwrap_or(rest.len());
            if len > 0 {
                out.words.push(rest[..len].to_lowercase());
            }
            rest = &rest[if len > 0 { len } else { c.len_utf8() }..];
        }
    }
    out.words.sort_unstable();
    out
}

/// A number without its sign at the start of a text, and its length. "1,043" is one number.
fn number(text: &str) -> Option<(f64, usize)> {
    let bytes = text.as_bytes();
    let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
    if !digit(0) {
        return None;
    }
    let mut len = 0;
    while digit(len) || matches!(bytes.get(len), Some(b'.' | b',')) && digit(len + 1) {
        len += 1;
    }
    Some((text[..len].replace(',', "").parse().ok()?, len))
}

/// "36-40)" after an opening parenthesis, and its length.
fn range(text: &str) -> Option<([f64; 2], usize)> {
    let sign = |t: &str| usize::from(t.starts_with(['+', '-']));
    let mut len = sign(text);
    let (a, n) = number(&text[len..])?;
    len += n;
    let dash = text[len..].chars().next().filter(|c| "-–—".contains(*c))?;
    len += dash.len_utf8();
    len += sign(&text[len..]);
    let (b, n) = number(&text[len..])?;
    len += n;
    text[len..]
        .starts_with(')')
        .then_some(([a.min(b), a.max(b)], len + 1))
}

/// How well the numbers of an item's mod fit a tier, better ones are higher: the same ranges, then
/// possible rolls, then how close they are. `None` if there are more or fewer numbers.
fn fit(item: &Stat, tier: &Stat) -> Option<(u8, f64)> {
    let limits = |n: &Number| n.range.unwrap_or([n.roll.unwrap_or(0.0); 2]);
    // How far away the roll is, relative to its size.
    let miss = |x: &Number, t: &Number| {
        let [low, high] = limits(t);
        let roll = x.roll.unwrap_or(limits(x)[0]);
        (low - roll).max(roll - high).max(0.0) / roll.max(1.0)
    };
    let mut left: Vec<&Number> = tier.numbers.iter().collect();
    if left.len() != item.numbers.len() {
        return None;
    }
    let (mut same, mut total) = (true, 0.0);
    for x in &item.numbers {
        // Mostly in the same order, then this takes the right one.
        let i = left.iter().position(|t| limits(x) == limits(t));
        let i = i.unwrap_or_else(|| {
            same = false;
            let misses = left.iter().map(|t| miss(x, t)).enumerate();
            misses
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .expect("as many numbers")
                .0
        });
        total += if same { 0.0 } else { miss(x, left[i]) };
        left.remove(i);
    }
    Some(match (same, total) {
        (true, _) => (SAME, 0.0),
        (_, 0.0) => (POSSIBLE, 0.0),
        _ => (CLOSEST, -total),
    })
}

const SAME: u8 = 2;
const POSSIBLE: u8 = 1;
const CLOSEST: u8 = 0;

/// The mod with this text, and how well its numbers fit.
fn find_mod(
    class: &ItemClass,
    side: Option<Side>,
    text: &Stat,
    [_, desecrated, crafted]: [bool; 3],
) -> Option<(Kind, u8)> {
    let mut best: Option<((u8, f64, u8), Kind)> = None;
    for (group, g) in class.pool.groups.iter().enumerate() {
        // Of mods with the same text, the most likely one.
        let rank = match g.source {
            Source::Transformed => continue,
            Source::Desecration(_) if desecrated => 5,
            Source::Essence if crafted => 4,
            Source::Normal => 3,
            Source::Rune(_) => 2,
            Source::Desecration(_) => 1,
            // The game always marks the mods of essences.
            Source::Bloodforged | Source::Essence => 0,
        };
        if side.is_some_and(|s| s != g.side) {
            continue;
        }
        for (tier, t) in g.tiers.iter().enumerate() {
            let known = stat(&t.stat);
            if known.words != text.words {
                continue;
            }
            let Some((quality, closeness)) = fit(text, &known) else {
                continue;
            };
            let key = (quality, closeness, rank);
            if best.as_ref().is_none_or(|b| key > b.0) {
                let special = class.exclusive_groups.iter().position(|&x| x == group);
                let kind = special.map_or(Kind::Regular { group, tier }, Kind::Special);
                best = Some((key, kind));
            }
        }
    }
    best.map(|(key, kind)| (kind, key.0))
}
