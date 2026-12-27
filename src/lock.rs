//! Hinekora's Lock: see what the next currency would do before using it.
//!
//! With foresight on the item, the player compares the results of several currencies and uses the
//! one that leaves the lowest expected remaining cost. If none is good enough, a harmless change
//! clears the foresight, and the next Lock shows new results.
//!
//! So a Lock is not one more kernel: which result gets accepted depends on the remaining costs V.
//! For a state s, with price L, the cost D of the harmless change, and results s'_a of currency a:
//!
//! V(s) = L + E[ min( min_a (c_a + V(s'_a)), D + V(s) ) ]
//!
//! `Mdp::optimize_with_lock` turns the best choice under the current V into an ordinary
//! transition, solves again, and repeats until nothing improves.

use crate::data::Side;
use crate::model::{Action, Model, Op, State};
use std::collections::HashMap;

/// Actions with the same currency that differ only in the side omen.
///
/// Different currencies and tiers show unrelated results. A side omen shows a new one only if it
/// forces the change to the other side; otherwise it shows the same as the currency alone (Ben, from
/// PoE 1, assumed for PoE 2). A Chaos Orb with an omen that changes which mod it removes still adds the
/// same mod, if there is room on both sides.
#[derive(Clone, Debug, Default)]
pub struct Variants {
    /// Without a side omen.
    pub plain: Option<usize>,
    /// With the omen for prefixes and for suffixes.
    pub sided: [Option<usize>; 2],
}

/// What a player can compare with one Lock.
#[derive(Clone, Debug)]
pub struct Foresight {
    actions: Vec<Action>,
    variants: Vec<Variants>,
    /// Sets of variants that are compared; the player picks one set per Lock.
    setups: Vec<Vec<usize>>,
    /// Cost of clearing the foresight without changing the modifiers.
    pub clear_cost: f64,
}

/// A Lock as an action of the solver.
#[derive(Clone, Debug)]
pub struct LockRule {
    pub foresight: Foresight,
    /// Index of `Op::Lock` and `Op::ClearForesight`.
    pub action: usize,
    pub clear: usize,
    pub price: f64,
}

/// The best way to use one Lock on an item, given the remaining costs.
#[derive(Clone, Debug)]
pub struct Use {
    /// Results that get accepted, with the chance that this happens.
    pub accepted: Vec<Seen>,
    /// Chance that the foresight gets cleared.
    pub clear: f64,
    /// Expected remaining cost, without the price of the Lock.
    pub cost: f64,
    /// The action that saves the most.
    pub main: usize,
}

/// One result of an action: remaining cost afterwards, chance, and the caller's id.
pub type Outcome = (f64, f64, usize);

/// Can a Lock show the result of this action? Only that of a single currency item: bones are
/// revealed later at the Well of Souls, and a reforge happens at a bench.
pub fn can_foresee(op: &Op) -> bool {
    match op {
        Op::Transmute(_)
        | Op::Augment(_)
        | Op::Regal(_)
        | Op::Alchemy
        | Op::Essence { .. }
        | Op::Exalt { .. }
        | Op::Annul { .. }
        | Op::Chaos { .. }
        | Op::Fracture
        | Op::EssenceOfAbyss { .. }
        | Op::PerfectEssence { .. }
        | Op::Flux { .. } => true,
        Op::Desecrate { .. }
        | Op::Forgemark { .. }
        | Op::Reforge { .. }
        | Op::CraftedRune
        | Op::PoolRune
        | Op::SuffixRune
        | Op::AldurRune
        | Op::Restart
        | Op::Lock
        | Op::ClearForesight => false,
    }
}

/// The side omen of an action, and the action without it.
fn without_side(op: &Op) -> (Op, Option<Side>) {
    let mut plain = op.clone();
    let side = match &mut plain {
        Op::Exalt { side, .. }
        | Op::Annul { side, .. }
        | Op::Chaos { side, .. }
        | Op::EssenceOfAbyss { side }
        | Op::PerfectEssence { side, .. } => side.take(),
        _ => None,
    };
    (plain, side)
}

impl Foresight {
    pub fn new(actions: &[Action], clear_cost: f64) -> Foresight {
        let mut keys: Vec<String> = Vec::new();
        let mut variants: Vec<Variants> = Vec::new();
        // Number of mods and catalyst, for Exalted Orbs.
        let mut kinds: Vec<Option<(u8, Option<usize>)>> = Vec::new();
        for (a, x) in actions.iter().enumerate().filter(|x| can_foresee(&x.1.op)) {
            let (plain, side) = without_side(&x.op);
            let key = format!("{plain:?}");
            let i = keys.iter().position(|k| *k == key).unwrap_or_else(|| {
                keys.push(key);
                variants.push(Variants::default());
                kinds.push(match &x.op {
                    Op::Exalt { filter, count, .. } => Some((*count, filter.catalyst)),
                    _ => None,
                });
                variants.len() - 1
            });
            match side {
                None => variants[i].plain = Some(a),
                Some(s) => variants[i].sided[s as usize] = Some(a),
            }
        }
        // How an Exalt with Greater or Catalysing Exaltation is related to the same orb without is
        // unknown, so a Lock counts for one of these ways only. Catalysts also have to be on the item
        // before the Lock.
        let mut ways: Vec<(u8, Option<usize>)> = kinds.iter().flatten().copied().collect();
        ways.sort_unstable();
        ways.dedup();
        let set = |way: Option<(u8, Option<usize>)>| -> Vec<usize> {
            (0..variants.len())
                .filter(|&i| kinds[i].is_none() || kinds[i] == way)
                .collect()
        };
        let setups = if ways.is_empty() {
            vec![set(None)]
        } else {
            ways.into_iter().map(|w| set(Some(w))).collect()
        };
        Foresight {
            actions: actions.to_vec(),
            variants,
            setups,
            clear_cost,
        }
    }

    pub fn actions(&self) -> impl Iterator<Item = usize> {
        let of = |f: &Variants| f.sided.into_iter().chain([f.plain]).flatten();
        self.variants.iter().flat_map(of)
    }

    /// The best use of the foresight on an item, or `None` if it costs `goal` or more.
    /// `outcomes`: results of an action, `None` if it can't be used. `state`: the item after a
    /// result. `limit`: clearing the foresight plus the remaining cost.
    pub fn best_use<'a>(
        &self,
        model: &Model,
        s: &State,
        outcomes: impl Fn(usize) -> Option<Vec<Outcome>>,
        state: impl Fn(usize) -> &'a State,
        limit: f64,
        goal: f64,
    ) -> Option<Use> {
        let variants: Vec<Vec<Seen>> = self
            .variants
            .iter()
            .map(|f| self.variants_minimum(f, model, s, &outcomes, &state, limit))
            .collect();
        let mut best: Option<Use> = None;
        for setup in &self.setups {
            let mut list = Vec::new();
            for (slot, &f) in setup.iter().enumerate() {
                list.extend(variants[f].iter().map(|x| Seen { slot, ..*x }));
            }
            let clear = cheapest(&mut list, setup.len(), limit);
            let cost = list.iter().map(|x| x.chance * x.cost).sum::<f64>() + clear * limit;
            if cost < best.as_ref().map_or(goal, |b| b.cost) {
                let mut saved = vec![0.0; self.actions.len()];
                for x in &list {
                    saved[x.action] += x.chance * (limit - x.cost);
                }
                let main = (0..saved.len()).max_by(|&a, &b| saved[a].total_cmp(&saved[b]));
                best = Some(Use {
                    accepted: list,
                    clear,
                    cost,
                    main: main?,
                });
            }
        }
        best
    }

    /// The cheapest acceptable result within the variants of a currency, as the results of a single slot.
    fn variants_minimum<'a>(
        &self,
        f: &Variants,
        model: &Model,
        s: &State,
        outcomes: &impl Fn(usize) -> Option<Vec<Outcome>>,
        state: &impl Fn(usize) -> &'a State,
        limit: f64,
    ) -> Vec<Seen> {
        let laws = f.sided.map(|a| Some((a?, outcomes(a?)?)));
        let plain = f.plain.and_then(|a| Some((a, outcomes(a)?)));
        // `law` seen through `action`, which is what the player pays for.
        let show = |list: &mut Vec<Seen>, slot: usize, action: usize, law: &[Outcome]| {
            let price = self.actions[action].cost;
            list.extend(law.iter().map(|&(after, chance, id)| Seen {
                cost: price + after,
                chance,
                slot,
                action,
                id,
            }));
        };
        let Some((p, law)) = plain else {
            let mut list = Vec::new();
            for (slot, (a, law)) in laws.iter().flatten().enumerate() {
                show(&mut list, slot, *a, law);
            }
            cheapest(&mut list, 2, limit);
            return list;
        };
        if laws.iter().all(|l| l.is_none()) {
            let mut list = Vec::new();
            show(&mut list, 0, p, &law);
            list.retain(|x| x.cost < limit);
            return list;
        }
        if let Some(cases) = chaos_cases(model, s, &self.actions[p].op, &law, state) {
            let mut out = Vec::new();
            for c in cases {
                let mut list = Vec::new();
                show(&mut list, 0, p, &c.shown);
                if let Some((a, other)) = &laws[1 - c.side] {
                    // The same mod may not fit while the other one is still there.
                    let other = if c.other.is_empty() { other } else { &c.other };
                    show(&mut list, 1, *a, other);
                }
                cheapest(&mut list, 2, limit);
                out.extend(list.into_iter().map(|x| Seen {
                    chance: c.chance * x.chance,
                    ..x
                }));
            }
            return out;
        }
        let (sides, mixed) = split(model, s, &self.actions[p].op, &law, state);
        let mut out = Vec::new();
        let mut case = |chance: f64, mut list: Vec<Seen>| {
            cheapest(&mut list, 3, limit);
            out.extend(list.into_iter().map(|x| Seen {
                chance: chance * x.chance,
                ..x
            }));
        };
        for side in 0..2 {
            if sides[side] <= 0.0 {
                continue;
            }
            // The currency alone shows what the omen of this side would, for less.
            let mut list = Vec::new();
            show(&mut list, 0, p, laws[side].as_ref().map_or(&law, |l| &l.1));
            if let Some((a, other)) = &laws[1 - side] {
                show(&mut list, 1, *a, other);
            }
            case(sides[side], list);
        }
        let rest: f64 = mixed.iter().map(|x| x.1).sum();
        if rest > 0.0 {
            // One new mod per side: both omens change that.
            let mixed: Vec<Outcome> = mixed.iter().map(|x| (x.0, x.1 / rest, x.2)).collect();
            let mut list = Vec::new();
            show(&mut list, 0, p, &mixed);
            for (slot, (a, other)) in laws.iter().flatten().enumerate() {
                show(&mut list, 1 + slot, *a, other);
            }
            case(rest, list);
        }
        out
    }
}

/// What a Chaos Orb shows: it removes a mod of `side` and adds a certain one.
struct ChaosCase {
    chance: f64,
    side: usize,
    /// Results without an omen, and with the omen for the other side. Their chances add up to 1.
    shown: Vec<Outcome>,
    other: Vec<Outcome>,
}

/// The cases of a Chaos Orb on an item with room on both sides, where the added mod is the same with
/// and without an omen. `None` for everything else.
fn chaos_cases<'a>(
    model: &Model,
    s: &State,
    op: &Op,
    law: &[Outcome],
    state: &impl Fn(usize) -> &'a State,
) -> Option<Vec<ChaosCase>> {
    let Op::Chaos {
        filter,
        side: None,
        whittle: false,
    } = op
    else {
        return None;
    };
    let sides = [Side::Prefix, Side::Suffix];
    if sides
        .iter()
        .any(|&x| model.count(s, x) >= model.slots(s, x))
    {
        return None;
    }
    let known: HashMap<&State, &Outcome> = law.iter().map(|x| (state(x.2), x)).collect();
    // Per side of the removed mod: the added mod and what the item is then.
    let mut added: [Vec<(Added, Vec<Outcome>)>; 2] = [Vec::new(), Vec::new()];
    let removed = model.remove_dist(s, None, false);
    let before = model.count(s, Side::Prefix);
    for (n, p) in &removed {
        let list = &mut added[usize::from(model.count(n, Side::Prefix) == before)];
        for (x, q) in model.add_dist(n, *filter, None) {
            let key = Added::new(n, &x);
            let (after, _, id) = known.get(&model.project(x))?;
            let result = (*after, p * q, *id);
            match list.iter_mut().find(|l| l.0 == key) {
                Some(l) => l.1.push(result),
                None => list.push((key, vec![result])),
            }
        }
    }
    let scaled = |list: &[Outcome]| -> (f64, Vec<Outcome>) {
        let total: f64 = list.iter().map(|x| x.1).sum();
        let one = list.iter().map(|x| (x.0, x.1 / total, x.2));
        (total, one.collect())
    };
    let mut out = Vec::new();
    for side in 0..2 {
        for (key, list) in &added[side] {
            let (chance, shown) = scaled(list);
            let same = added[1 - side].iter().find(|x| x.0 == *key);
            out.push(ChaosCase {
                chance,
                side,
                shown,
                other: same.map_or(vec![], |x| scaled(&x.1).1),
            });
        }
    }
    Some(out)
}

/// The mod that was added, as far as the states tell.
#[derive(PartialEq)]
enum Added {
    Target(usize, u8, u8),
    Junk(usize, Option<usize>),
}

impl Added {
    fn new(before: &State, after: &State) -> Added {
        let target = (0..after.tgt.len()).find(|&i| after.tgt[i] != before.tgt[i]);
        if let Some(i) = target {
            return Added::Target(i, after.tgt[i], after.tgt_lvl[i]);
        }
        let differs = |x: &[u8], y: &[u8]| x.iter().zip(y).position(|(a, b)| a != b);
        let class = differs(&before.junk, &after.junk).expect("a mod was added");
        Added::Junk(class, differs(&before.hist, &after.hist))
    }
}

/// Chance that a currency without a side omen acts on prefixes only and on suffixes only, and its
/// results that do both. For currencies that remove a mod, the removal is what the omen forces.
fn split<'a>(
    model: &Model,
    s: &State,
    op: &Op,
    law: &[Outcome],
    state: &impl Fn(usize) -> &'a State,
) -> ([f64; 2], Vec<Outcome>) {
    let count = |x: &State| [Side::Prefix, Side::Suffix].map(|side| model.count(x, side));
    let before = count(s);
    let mut sides = [0.0; 2];
    let mut mixed = Vec::new();
    if let Op::Exalt { .. } = op {
        for x in law {
            let after = count(state(x.2));
            match [0, 1].map(|i| after[i] > before[i]) {
                [true, false] => sides[0] += x.1,
                [false, true] => sides[1] += x.1,
                _ => mixed.push(*x),
            }
        }
        return (sides, mixed);
    }
    // Without room for its mod, a Perfect Essence removes one of the same side.
    let forced = match op {
        Op::PerfectEssence {
            group, or: None, ..
        } => {
            let own = model.pool.groups[*group].side;
            (before[own as usize] >= model.slots(s, own)).then_some(own)
        }
        _ => None,
    };
    let removed = model.remove_dist(s, forced, false);
    let total: f64 = removed.iter().map(|x| x.1).sum();
    for (n, p) in &removed {
        let after = count(n);
        sides[usize::from(after[0] == before[0])] += p / total;
    }
    (sides, mixed)
}

impl LockRule {
    /// The rule for a list of actions; `None` if it has no Lock.
    pub fn new(actions: &[Action]) -> Option<LockRule> {
        let action = actions.iter().position(|a| matches!(a.op, Op::Lock))?;
        let clear = actions
            .iter()
            .position(|a| matches!(a.op, Op::ClearForesight))?;
        Some(LockRule {
            foresight: Foresight::new(actions, actions[clear].cost),
            action,
            clear,
            price: actions[action].cost,
        })
    }
}

/// One possible result of a currency.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    /// Price of the currency plus the remaining cost afterwards.
    pub cost: f64,
    pub chance: f64,
    /// Position of the currency among those that are compared.
    pub slot: usize,
    /// The action that gives it.
    pub action: usize,
    /// For the caller: which result this is.
    pub id: usize,
}

/// What a player does who compares independent results of `slots` currencies and accepts the
/// cheapest one if it costs less than `limit`. `list` has the results (any order); chances of one
/// slot add up to 1. Leaves the acceptable results in `list` with the chance that they are taken, and
/// returns the chance that none is.
pub fn cheapest(list: &mut Vec<Seen>, slots: usize, limit: f64) -> f64 {
    list.retain(|x| x.cost < limit);
    list.sort_unstable_by(|a, b| a.cost.total_cmp(&b.cost));
    // Chance per slot that its result is not among the cheaper ones so far, and their product.
    let mut left = vec![1.0f64; slots];
    let mut all = 1.0;
    for x in list.iter_mut() {
        if all <= 0.0 {
            x.chance = 0.0;
            continue;
        }
        let others = all / left[x.slot];
        let rest = left[x.slot] - x.chance;
        left[x.slot] = if rest < 1e-9 { 0.0 } else { rest };
        x.chance *= others;
        all = others * left[x.slot];
    }
    list.retain(|x| x.chance > 0.0);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(cost: f64, chance: f64, slot: usize) -> Seen {
        Seen {
            cost,
            chance,
            slot,
            action: 0,
            id: 0,
        }
    }

    #[test]
    fn cheapest_of_two_by_hand() {
        // A: 1 or 9 (50/50). B: 2 (20%), 5 (30%) or 20 (50%). Limit 8.
        let mut l = vec![
            seen(9.0, 0.5, 0),
            seen(5.0, 0.3, 1),
            seen(1.0, 0.5, 0),
            seen(20.0, 0.5, 1),
            seen(2.0, 0.2, 1),
        ];
        let none = cheapest(&mut l, 2, 8.0);
        let got: Vec<(f64, f64)> = l.iter().map(|x| (x.cost, x.chance)).collect();
        assert_eq!(got.len(), 3);
        for ((c, p), (c0, p0)) in got.into_iter().zip([(1.0, 0.5), (2.0, 0.1), (5.0, 0.15)]) {
            assert!(c == c0 && (p - p0).abs() < 1e-12);
        }
        assert!((none - 0.25).abs() < 1e-12);
    }

    #[test]
    fn a_certain_result_ends_the_search() {
        let mut l = vec![seen(3.0, 1.0, 0), seen(4.0, 0.5, 1), seen(1.0, 0.5, 1)];
        assert_eq!(cheapest(&mut l, 2, 10.0), 0.0);
        assert_eq!(l.len(), 2);
        assert!((l.iter().map(|x| x.chance).sum::<f64>() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn variants_of_an_orb_belong_together() {
        use crate::model::LevelFilter;
        let exalt = |side, count, catalyst| Action {
            name: String::new(),
            op: Op::Exalt {
                filter: LevelFilter::NONE.with_catalyst(catalyst),
                side,
                count,
            },
            cost: 1.0,
        };
        let annul = Action {
            name: String::new(),
            op: Op::Annul {
                side: None,
                desecrated_only: false,
            },
            cost: 1.0,
        };
        let actions = [
            exalt(None, 1, None),
            exalt(Some(Side::Suffix), 1, None),
            exalt(None, 2, None),
            exalt(None, 1, Some(0)),
            annul,
        ];
        let f = Foresight::new(&actions, 1.0);
        assert_eq!(f.variants.len(), 4);
        assert_eq!(f.variants[0].plain, Some(0));
        assert_eq!(f.variants[0].sided, [None, Some(1)]);
        // One way to use Exalted Orbs per Lock, always together with the Annulment.
        assert_eq!(f.setups, [vec![0, 3], vec![2, 3], vec![1, 3]]);
    }
}
