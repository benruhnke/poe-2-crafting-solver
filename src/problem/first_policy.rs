//! A first plan for policy iteration to improve.

use crate::data::{Side, Source};
use crate::model::{Action, Marks, Model, Op, POOL_RUNE, Rarity, SUFFIX_RUNE, State};
use crate::solve::{Choice, Mdp, Policy};
use crate::tr;

/// The actions that the first plan uses, in their plainest version.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Restart,
    Bloodmark,
    Transmute,
    Alchemy,
    Regal,
    Exalt,
    Essence,
    PerfectEssence,
    CraftedRune,
    PoolRune,
    SuffixRune,
    AldurRune,
    Bone,
}

/// What gives a wanted mod.
fn source(model: &Model, target: usize) -> Source {
    let t = &model.targets[target];
    match &model.pool.groups[t.group] {
        // Only an essence gives a tier that needs a higher item level.
        g if g.source == Source::Normal && !g.has_tier(t.min_level, model.ilvl) => Source::Essence,
        g => g.source,
    }
}

/// Is this wanted or unwanted mod one that only an essence gives?
fn from_essence(model: &Model, group: usize) -> bool {
    match model.target_of_group(group) {
        Some(i) => source(model, i) == Source::Essence,
        None => model.pool.groups[group].source == Source::Essence,
    }
}

fn kind(model: &Model, op: &Op) -> Option<Kind> {
    let kind = match *op {
        Op::Restart => Kind::Restart,
        Op::Reforge {
            prefix: Marks::NONE,
            suffix: Marks::NONE,
            ref bloodmark,
        } if !bloodmark.is_empty() => Kind::Bloodmark,
        Op::Transmute(f) if f.min_level == 0 => Kind::Transmute,
        Op::Alchemy => Kind::Alchemy,
        Op::Regal(f) if f.min_level == 0 => Kind::Regal,
        Op::Exalt {
            filter,
            side: None,
            count: 1,
        } if filter.min_level == 0 && filter.catalyst.is_none() => Kind::Exalt,
        Op::Essence { group, .. } if from_essence(model, group) => Kind::Essence,
        Op::PerfectEssence {
            group, side: None, ..
        } if from_essence(model, group) => Kind::PerfectEssence,
        Op::CraftedRune => Kind::CraftedRune,
        Op::PoolRune => Kind::PoolRune,
        Op::SuffixRune => Kind::SuffixRune,
        Op::AldurRune => Kind::AldurRune,
        Op::Desecrate {
            min_level: 0,
            side: None,
            echoes: false,
            lich: None,
        } => Kind::Bone,
        _ => return None,
    };
    Some(kind)
}

/// What to do in a state: the first of these that is possible.
fn choose(model: &Model, s: &State) -> Vec<Kind> {
    // Special targets that are still useful.
    let missing = |wanted: fn(Source) -> bool| {
        model
            .requirements
            .iter()
            .filter(|r| model.good_count(s, r) < r.count)
            .flat_map(|r| &r.members)
            .any(|&i| s.tgt[i] == 0 && wanted(source(model, i)))
    };
    let slots = [Side::Prefix, Side::Suffix].map(|x| model.slots(s, x));
    let open: usize = model.open.iter().sum();
    let room = slots.iter().sum::<usize>().saturating_sub(open);
    let rune = missing(|s| matches!(s, Source::Rune(_))) && s.runes & POOL_RUNE == 0;
    let mut needed = model.open;
    for r in &model.requirements {
        needed[model.target_side(r.members[0]) as usize] += r.count;
    }
    let max = model.options.max_affixes;
    let suffix = model.most_affixes(Side::Suffix) > max[1]
        && needed[1] > max[1]
        && s.runes & SUFFIX_RUNE == 0;
    // Potent Liquid Contempt makes room on a jewel.
    let contempt = s.rarity == Rarity::Rare && (0..2).any(|i| needed[i] > slots[i]);
    let essence = contempt || missing(|s| s == Source::Essence);
    let bone = missing(|s| matches!(s, Source::Desecration(_)));
    let blood = missing(|s| s == Source::Bloodforged);
    if model.is_dead(s) {
        return vec![Kind::Restart];
    }
    if model.aldur_finishes(s) {
        return vec![Kind::AldurRune];
    }
    if rune {
        return vec![Kind::PoolRune];
    }
    if suffix {
        return vec![Kind::SuffixRune];
    }
    match s.rarity {
        // On some bases a Magic item has no room for mods.
        Rarity::Normal => vec![Kind::Transmute, Kind::Alchemy],
        Rarity::Magic if essence => vec![Kind::Essence, Kind::Regal],
        Rarity::Magic => vec![Kind::Regal],
        // Too many mods for the slots that must stay open.
        Rarity::Rare
            if ![Side::Prefix, Side::Suffix]
                .iter()
                .all(|&x| model.fits_open(s, x)) =>
        {
            vec![Kind::Restart]
        }
        Rarity::Rare if model.total_mods(s) < room => vec![Kind::Exalt, Kind::Restart],
        Rarity::Rare if essence => vec![
            Kind::PerfectEssence,
            Kind::CraftedRune,
            if bone { Kind::Bone } else { Kind::Restart },
            Kind::Restart,
        ],
        Rarity::Rare if bone => vec![Kind::Bone, Kind::Restart],
        // Last, because the others may remove a suffix that is still needed.
        Rarity::Rare if blood => vec![Kind::Bloodmark, Kind::Restart],
        Rarity::Rare => vec![Kind::Restart],
    }
}

/// A proper policy to start policy iteration from: exalt until full, then use what gives the
/// missing special mods, then restart.
pub(super) fn initial_policy(
    model: &Model,
    mdp: &Mdp,
    actions: &[Action],
) -> Result<Policy, String> {
    let kinds: Vec<Option<Kind>> = actions.iter().map(|a| kind(model, &a.op)).collect();
    let mut policy = vec![0; mdp.states.len()];
    for (si, s) in mdp
        .states
        .iter()
        .enumerate()
        .filter(|&(si, _)| !mdp.terminal[si])
    {
        // Among several essences, first the one whose line has the fewest alternatives: with room
        // for one crafted mod, another could block the only essence of a line for good.
        let alternatives = |a: usize| {
            let (Op::Essence { group, .. } | Op::PerfectEssence { group, .. }) = actions[a].op
            else {
                return 0;
            };
            let open = model
                .requirements
                .iter()
                .filter(|r| model.good_count(s, r) < r.count);
            open.filter(|r| r.members.iter().any(|&i| model.targets[i].group == group))
                .map(|r| r.members.len())
                .min()
                .unwrap_or(usize::MAX)
        };
        let find = |k: Kind| {
            (0..mdp.choices[si].len())
                .filter(|&i| kinds[mdp.choices[si][i].action] == Some(k))
                .min_by_key(|&i| alternatives(mdp.choices[si][i].action))
        };
        policy[si] = choose(model, s)
            .into_iter()
            .find_map(find)
            .ok_or_else(|| format!("no first action for state {s:?}"))?;
    }
    make_proper(mdp, &mut policy)?;
    Ok(policy)
}

/// Change the policy where it can never finish the item, which policy iteration can't start from.
/// This happens if slots must stay open and the base already has too many mods.
fn make_proper(mdp: &Mdp, policy: &mut Policy) -> Result<(), String> {
    // States from which the item can get finished.
    let mut ends = mdp.terminal.clone();
    let leads = |ends: &[bool], c: &Choice| {
        let next = &mdp.next_state[c.start..c.end];
        next.iter().any(|&n| ends[n as usize])
    };
    loop {
        let mut changed = false;
        for si in 0..ends.len() {
            if !ends[si] && leads(&ends, &mdp.choices[si][policy[si]]) {
                ends[si] = true;
                changed = true;
            }
        }
        if changed {
            continue;
        }
        // None of the others gets there by itself, so take any action that does.
        let old = ends.clone();
        for si in (0..old.len()).filter(|&si| !old[si]) {
            if let Some(c) = mdp.choices[si].iter().position(|c| leads(&old, c)) {
                policy[si] = c;
                ends[si] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if ends.iter().all(|&e| e) {
        Ok(())
    } else {
        Err(tr!("error.never_finished").into())
    }
}
