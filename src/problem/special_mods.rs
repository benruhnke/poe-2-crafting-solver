//! The mods of an item class that an ordinary orb can't add. Each becomes a group of its own, after the
//! normal ones.

use super::texts::{numbers, plain};
use super::transform::{Changes, TRANSFORMED};
use super::{Bloodvial, EssenceMod, is_alloy};
use crate::data::{
    Exclusive, Group, ModPool, ModRow, Side, Source, Tier, UNKNOWN_WEIGHT, same_mod,
    without_numbers,
};
use crate::model::EXCLUSIVE_LEVEL;

fn special(
    name: String,
    families: Vec<String>,
    source: Source,
    side: Side,
    tiers: Vec<Tier>,
) -> Group {
    Group {
        tiers,
        name,
        families,
        source,
        side,
        max_quality: 0,
        more_affixes: [0, 0],
    }
}

/// The only tier of a mod that no random draw can give.
fn weightless(level: u32, stat: &str, tags: &[String]) -> Tier {
    Tier {
        level,
        weight: 0.0,
        name: String::new(),
        stat: stat.to_string(),
        tags: tags.to_vec(),
    }
}

/// Index of the new group.
fn add(pool: &mut ModPool, group: Group) -> usize {
    pool.groups.push(group);
    pool.groups.len() - 1
}

/// The desecration-only mods.
pub(super) fn add_exclusives(pool: &mut ModPool, exclusives: &[Exclusive]) -> Vec<usize> {
    let group = |e: &Exclusive| {
        let name = format!("Desecrated: {}", e.stat);
        let source = Source::Desecration(e.lich);
        let tier = weightless(EXCLUSIVE_LEVEL, &e.stat, &[]);
        special(name, e.families.clone(), source, e.side, vec![tier])
    };
    exclusives.iter().map(|e| add(pool, group(e))).collect()
}

/// The mods of all essences and liquid emotions, or of all alloys. A mod that is not a tier of one of
/// the `normal` groups becomes a group of its own.
pub(super) fn add_essences(
    pool: &mut ModPool,
    normal: usize,
    rows: &[ModRow],
    alloys: bool,
) -> Result<Vec<EssenceMod>, String> {
    let mut out: Vec<EssenceMod> = Vec::new();
    for r in rows
        .iter()
        .filter(|r| r.section == "essence" || r.section == "perfect_essence")
        .filter(|r| is_alloy(&r.name) == alloys)
    {
        // "Strength, Dexterity or Intelligence" gives a random one of three. The Mark is a step on
        // the way, not a mod to keep.
        if r.stat.contains(" or ") || r.family == "EssenceAbyss" {
            continue;
        }
        // The same stat can have another modifier level than when it rolls.
        let known = pool.groups[..normal].iter().position(|g| {
            // Several mods can share the family. (Those of jewels have their numbers in the name.)
            let shared = || format!("{}: {}", r.family, without_numbers(&g.tiers[0].stat));
            g.name == r.family || same_mod(&g.tiers[0].stat, &r.stat) && g.name == shared()
        });
        let tier_like = |g: usize| {
            let tiers = &pool.groups[g].tiers;
            let same = |t: &Tier| numbers(&t.stat) == numbers(&r.stat);
            tiers
                .iter()
                .position(|t| t.level == r.level && same(t))
                .or_else(|| {
                    let text = without_numbers(&r.stat);
                    tiers
                        .iter()
                        .position(|t| same(t) && without_numbers(&t.stat) == text)
                })
        };
        let (group, tier) = match known.and_then(|g| Some((g, tier_like(g)?))) {
            Some(x) => x,
            None => {
                let name = format!("{}: {}", r.name, r.stat);
                let side = r.side()?;
                let group = pool.group_index(&name).unwrap_or_else(|_| {
                    let tier = weightless(r.level, &r.stat, &r.tags);
                    let mut new = special(name, r.families(), Source::Essence, side, vec![tier]);
                    new.max_quality = quality_bonus(&r.stat);
                    new.more_affixes = affix_bonus(&r.stat);
                    add(pool, new)
                });
                (group, 0)
            }
        };
        if !out.iter().any(|e| e.currency == r.name && e.group == group) {
            out.push(EssenceMod {
                currency: r.name.clone(),
                perfect: r.section == "perfect_essence",
                group,
                tier,
            });
        }
    }
    Ok(out)
}

/// Mods that a rune like Thrud's Might adds to the pool. Returns the runes.
pub(super) fn add_rune_mods(pool: &mut ModPool, rows: &[ModRow]) -> Result<Vec<String>, String> {
    let mut runes: Vec<String> = Vec::new();
    for r in rows.iter().filter(|r| r.section == "rune") {
        let known = runes.iter().position(|x| *x == r.name);
        let rune = known.unwrap_or_else(|| {
            runes.push(r.name.clone());
            runes.len() - 1
        });
        let name = format!("{}: {}", r.name, without_numbers(&r.stat));
        let side = r.side()?;
        let group = pool.group_index(&name).unwrap_or_else(|_| {
            let new = special(name, r.families(), Source::Rune(rune), side, vec![]);
            add(pool, new)
        });
        let tiers = &mut pool.groups[group].tiers;
        let mut tier = weightless(r.level, &r.stat, &r.tags);
        tier.weight = if r.weight <= 1.0 {
            UNKNOWN_WEIGHT
        } else {
            r.weight
        };
        tiers.push(tier);
        tiers.sort_by_key(|t| t.level);
    }
    Ok(runes)
}

/// Chaos mods that only Betrayal of Aldur makes, one per kind of elemental mod.
pub(super) fn add_transformed(pool: &mut ModPool, normal: usize, changes: &Changes) {
    for g in 0..normal {
        let tiers = &pool.groups[g].tiers;
        let stats = tiers.iter().map(|t| changes.after(&t.stat, 3));
        let Some(stats) = stats.collect::<Option<Vec<&str>>>() else {
            continue;
        };
        let name = format!("{TRANSFORMED}{}", without_numbers(stats[0]));
        let has = |x: &Group| x.tiers.iter().any(|t| plain(&t.stat) == plain(stats[0]));
        let known = |x: &Group| x.name == name || x.source == Source::Normal && has(x);
        if pool.groups.iter().any(known) {
            continue;
        }
        let mut new = pool.groups[g].clone();
        new.families = vec![name.clone()];
        new.name = name;
        new.source = Source::Transformed;
        for (t, stat) in new.tiers.iter_mut().zip(stats) {
            t.weight = 0.0;
            t.stat = stat.to_string();
        }
        add(pool, new);
    }
}

/// The bloodforged mods. Returns the Bloodvials that give them.
pub(super) fn add_bloodvials(
    pool: &mut ModPool,
    rows: &[ModRow],
) -> Result<Vec<Bloodvial>, String> {
    let mut vials: Vec<Bloodvial> = Vec::new();
    for r in rows.iter().filter(|r| r.section == "bloodforged") {
        let name = format!("Bloodforged: {}", r.stat);
        let side = r.side()?;
        let group = pool.group_index(&name).unwrap_or_else(|_| {
            let tier = weightless(r.level, &r.stat, &r.tags);
            let new = special(name, r.families(), Source::Bloodforged, side, vec![tier]);
            add(pool, new)
        });
        match vials.iter_mut().find(|v| v.name == r.name) {
            Some(v) => v.groups.push(group),
            None => vials.push(Bloodvial {
                name: r.name.clone(),
                groups: vec![group],
            }),
        }
    }
    Ok(vials)
}

/// 20 for "+20% to Maximum Quality", 0 for all other mods.
fn quality_bonus(stat: &str) -> u32 {
    stat.strip_suffix("% to Maximum Quality")
        .and_then(|x| x.trim_start_matches('+').parse().ok())
        .unwrap_or(0)
}

/// Prefixes and suffixes for which a mod like "+1 Suffix Modifier allowed" makes room.
fn affix_bonus(stat: &str) -> [usize; 2] {
    ["Prefix", "Suffix"].map(|side| {
        stat.strip_suffix(&format!(" {side} Modifier allowed"))
            .and_then(|x| x.trim_start_matches('+').parse().ok())
            .unwrap_or(0)
    })
}
