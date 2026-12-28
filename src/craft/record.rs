//! Asking what an action did, until the new item is known.

use super::advice::other_group;
use super::{Bench, Item, ItemMod, ItemRarity, Kind, side_name};
use crate::data::{Group, Side, Source};
use crate::model::{ALDUR_RUNE, Dist, LevelFilter, MARK_GRADES, Op, POOL_RUNE, SUFFIX_RUNE};
use crate::tr;

/// What the player has said so far about the result of the current action.
#[derive(Clone, Debug, Default)]
pub struct Answers {
    /// Indices into `Item::mods`: removed, marked or fractured, depending on the action.
    pub picked: Vec<usize>,
    pub added: Vec<ItemMod>,
}

/// The next thing to ask the player.
#[derive(Clone, Debug)]
pub enum Step {
    /// Click one of these mods (indices into `Item::mods`).
    Pick {
        question: String,
        from: Vec<usize>,
    },
    /// Choose the mod that appeared.
    Add {
        question: String,
        options: Vec<Candidate>,
        reveal: Option<Reveal>,
    },
    Done(Item),
}

/// Advice for the Well of Souls.
#[derive(Clone, Debug)]
pub struct Reveal {
    /// With Abyssal Echoes: use the reroll if the best option costs more than this to finish from,
    /// for a prefix and a suffix.
    pub reroll_above: [Option<f64>; 2],
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub new: ItemMod,
    /// Chance of exactly this mod. `None` at the Well of Souls, where the player chooses.
    pub chance: Option<f64>,
}

/// A mod that will be added.
struct Slot {
    side: Option<Side>,
    filter: LevelFilter,
    /// Reveal at the Well of Souls, with the Lich of the omen.
    reveal: Option<Option<usize>>,
    fractured: bool,
    /// For a Bloodmark: the groups it can become.
    bloodmark: Vec<usize>,
}

impl Slot {
    /// `k`: how many of the `count` new mods are known.
    fn question(&self, k: usize, count: usize) -> String {
        let nth = if count > 1 {
            tr!("question.nth", number = k + 1, count = count)
        } else {
            String::new()
        };
        let what = self.side.map_or(tr!("question.any_mod"), side_name);
        if self.reveal.is_some() {
            tr!("question.revealed").to_string()
        } else if !self.bloodmark.is_empty() {
            tr!("question.bloodmark", nth = nth)
        } else if self.fractured {
            tr!("question.fractured", what = what, nth = nth)
        } else {
            tr!("question.new", what = what, nth = nth)
        }
    }
}

impl Bench {
    /// Can the action be used on this item?
    pub fn usable(&self, it: &Item, action: usize) -> bool {
        self.kernel(it, action).is_some()
    }

    /// Possible states after an action, or `None` if it can't be used on this item.
    pub fn kernel(&self, it: &Item, action: usize) -> Option<Dist> {
        let s = self.state(it);
        self.model.apply(
            &s,
            &self.recipes[self.solver_action(it, &s, action)?].action.op,
        )
    }

    /// The next question about the result of `action`, or the new item.
    pub fn step(&self, it: &Item, action: usize, ans: &Answers) -> Step {
        let op = &self.recipes[action].action.op;
        // 1. Mods that leave (or get fractured).
        if let Some((question, from)) = self.pick_step(it, op, &ans.picked) {
            return Step::Pick { question, from };
        }
        if let Some(done) = self.without_new_mods(it, op, &ans.picked) {
            return Step::Done(done);
        }
        let mut cur = self.before_new_mods(it, op, &ans.picked);
        // 2. Mods that are certain, or one of two.
        if let Some((question, options)) = self.fixed_options(&cur, op) {
            let chosen = ans.added.first().copied();
            let Some(new) = chosen.or_else(|| (options.len() == 1).then(|| options[0])) else {
                let chance = Some(1.0 / options.len() as f64);
                let options = options.into_iter();
                return Step::Add {
                    question,
                    options: options.map(|new| Candidate { new, chance }).collect(),
                    reveal: None,
                };
            };
            cur.mods.push(new);
            return Step::Done(cur);
        }
        // 3. Mods that the player has to name, one after another.
        let slots = self.new_slots(it, &cur, op, &ans.picked);
        for (k, slot) in slots.iter().enumerate() {
            if let Some(new) = ans.added.get(k) {
                cur.mods.push(*new);
                continue;
            }
            let options = self.candidates(&cur, slot);
            if options.is_empty() {
                break; // nothing can be added, e.g. no room
            }
            let reveal = slot.reveal.map(|lich| Reveal {
                reroll_above: self.reroll_above(it, &cur, op, slot, lich),
            });
            return Step::Add {
                question: slot.question(k, slots.len()),
                options,
                reveal,
            };
        }
        Step::Done(cur)
    }

    /// The new item after an action that adds no mods. `None` for the others.
    fn without_new_mods(&self, it: &Item, op: &Op, picked: &[usize]) -> Option<Item> {
        let mut cur = it.clone();
        cur.foresight = matches!(op, Op::Lock);
        match op {
            Op::Lock | Op::ClearForesight => {}
            Op::Restart => cur = Item::base(),
            Op::CraftedRune => cur.rune = true,
            Op::PoolRune => cur.runes |= POOL_RUNE,
            Op::SuffixRune => cur.runes |= SUFFIX_RUNE,
            Op::AldurRune => cur.runes |= ALDUR_RUNE,
            Op::Fracture => cur.mods[picked[0]].fractured = true,
            Op::Flux { conversions, .. } => {
                let changed = &mut cur.mods[picked[0]];
                let from = match changed.kind {
                    Kind::Regular { group, tier } => Some((group, tier)),
                    kind => self.group(kind).map(|group| (group, 0)),
                };
                let (group, tier) = from.expect("only these can be picked");
                let c = conversions.iter().find(|c| c.from == group);
                let c = c.expect("only these can be picked");
                changed.kind = Kind::Regular {
                    group: c.to,
                    tier: c.tiers[tier],
                };
            }
            Op::Forgemark { on, min_level } => {
                let grade = MARK_GRADES.iter().position(|x| x == min_level);
                if let Some((i, grade)) = self.marked_mod(it, *on).zip(grade) {
                    let side = self.side(it.mods[i].kind).into();
                    cur.mods[i] = ItemMod::new(Kind::Forgemark(side, grade));
                }
            }
            _ => return None,
        }
        Some(cur)
    }

    /// The item with its new rarity and without the mods that leave, before others are added.
    fn before_new_mods(&self, it: &Item, op: &Op, picked: &[usize]) -> Item {
        let mut cur = it.clone();
        cur.foresight = false;
        // The reforge also reveals the Forgemarks that are on the item already.
        let reforge = matches!(op, Op::Reforge { .. });
        let mut n = 0..;
        cur.mods.retain(|m| {
            let gone = picked.contains(&n.next().expect("no end"));
            !gone && !(reforge && matches!(m.kind, Kind::Forgemark(..)))
        });
        match op {
            Op::Transmute(_) => cur.rarity = ItemRarity::Magic,
            Op::Regal(_) | Op::Essence { .. } => cur.rarity = ItemRarity::Rare,
            Op::Alchemy => {
                cur.rarity = ItemRarity::Rare;
                cur.mods.retain(|m| m.fractured);
            }
            Op::Desecrate { .. } => cur.mods.retain(|m| !matches!(m.kind, Kind::Mark(_))),
            _ => {}
        }
        cur
    }

    /// For essences: a question, and the mods of which one is added, with equal odds. `cur` has lost
    /// its old mods already.
    fn fixed_options(&self, cur: &Item, op: &Op) -> Option<(String, Vec<ItemMod>)> {
        match op {
            Op::Essence { group, level } | Op::PerfectEssence { group, level, .. } => {
                let crafted = |group: usize| {
                    let g = &self.class.pool.groups[group];
                    let tier = g.tiers.iter().position(|t| t.level == *level);
                    let tier = tier.expect("essences are matched to a tier");
                    ItemMod {
                        crafted: true,
                        fractured: g.always_fractured(),
                        ..ItemMod::new(Kind::Regular { group, tier })
                    }
                };
                let mut options = vec![crafted(*group)];
                if let Some(other) = other_group(op) {
                    options.push(crafted(other));
                    options.retain(|m| self.room(cur, self.side(m.kind)) > 0);
                }
                Some((tr!("question.which_added").into(), options))
            }
            Op::EssenceOfAbyss { .. } => {
                let sides = [Side::Prefix, Side::Suffix].into_iter();
                let mark = |s: Side| ItemMod {
                    crafted: true,
                    ..ItemMod::new(Kind::Mark(s.into()))
                };
                let options = sides.filter(|&s| self.room(cur, s) > 0).map(mark);
                Some((tr!("question.mark_side").into(), options.collect()))
            }
            _ => None,
        }
    }

    fn open_side(&self, it: &Item) -> Side {
        if self.room(it, Side::Prefix) > 0 {
            Side::Prefix
        } else {
            Side::Suffix
        }
    }

    /// What the action adds to `cur`, which was `it` before mods left.
    fn new_slots(&self, it: &Item, cur: &Item, op: &Op, picked: &[usize]) -> Vec<Slot> {
        let one = |side, filter: &LevelFilter| Slot {
            side,
            filter: *filter,
            reveal: None,
            fractured: false,
            bloodmark: vec![],
        };
        match op {
            Op::Transmute(f) | Op::Augment(f) | Op::Regal(f) => vec![one(None, f)],
            Op::Alchemy => (cur.mods.len()..4)
                .map(|_| one(None, &LevelFilter::NONE))
                .collect(),
            Op::Exalt {
                filter,
                side,
                count,
            } => (0..*count).map(|_| one(*side, filter)).collect(),
            Op::Chaos { filter, .. } => vec![one(None, filter)],
            Op::Desecrate {
                min_level,
                side,
                lich,
                ..
            } => {
                let is_mark = |m: &&ItemMod| matches!(m.kind, Kind::Mark(_));
                let mark = it.mods.iter().find(is_mark).map(|m| self.side(m.kind));
                let full = self.room(it, Side::Prefix) + self.room(it, Side::Suffix) == 0;
                let (side, min) = match mark {
                    Some(s) => (Some(s), (*min_level).max(self.model.mark_min_level())),
                    None if full => (Some(self.open_side(cur)), *min_level),
                    None => (*side, *min_level),
                };
                vec![Slot {
                    side,
                    filter: LevelFilter::min(min, true),
                    reveal: Some(*lich),
                    fractured: false,
                    bloodmark: vec![],
                }]
            }
            Op::Reforge {
                prefix,
                suffix,
                bloodmark,
            } => {
                let slot = |side, min_level, bloodmark| Slot {
                    side: Some(side),
                    filter: LevelFilter::min(min_level, false),
                    reveal: None,
                    fractured: true,
                    bloodmark,
                };
                let marked = |side| {
                    let sides = picked.iter().map(|&i| self.side(it.mods[i].kind));
                    sides.filter(|&s| s == side).count()
                };
                let mut waiting: Vec<(Side, usize)> = (it.mods.iter())
                    .filter_map(|m| match m.kind {
                        Kind::Forgemark(side, grade) => Some((side.into(), grade)),
                        _ => None,
                    })
                    .collect();
                waiting.sort_by_key(|x| x.1);
                let blood = usize::from(!bloodmark.is_empty());
                let marks = |side, new: usize, min_level| {
                    let old = waiting.iter().filter(move |x| x.0 == side);
                    let levels = old.map(|x| MARK_GRADES[x.1]);
                    let levels = levels.chain(std::iter::repeat_n(min_level, new));
                    levels.map(move |level| slot(side, level, vec![]))
                };
                let mut slots = Vec::new();
                slots.extend((0..blood).map(|_| slot(Side::Suffix, 0, bloodmark.clone())));
                slots.extend(marks(Side::Prefix, marked(Side::Prefix), prefix.min_level));
                let suffixes = marked(Side::Suffix).saturating_sub(blood);
                slots.extend(marks(Side::Suffix, suffixes, suffix.min_level));
                slots
            }
            _ => Vec::new(),
        }
    }

    /// Expected cost after one more reveal, per side: that is what the reroll of Abyssal Echoes gives.
    fn reroll_above(
        &self,
        it: &Item,
        cur: &Item,
        op: &Op,
        slot: &Slot,
        lich: Option<usize>,
    ) -> [Option<f64>; 2] {
        let Op::Desecrate {
            min_level,
            echoes: true,
            ..
        } = *op
        else {
            return [None; 2];
        };
        // A Mark fixes side and level, so look at the item that still has it.
        let has_mark = it.mods.iter().any(|m| matches!(m.kind, Kind::Mark(_)));
        let s = self.state(if has_mark { it } else { cur });
        [Side::Prefix, Side::Suffix].map(|side| {
            if self.room(cur, side) == 0 || slot.side.is_some_and(|x| x != side) {
                return None;
            }
            let once = Op::Desecrate {
                min_level,
                side: Some(side),
                echoes: false,
                lich,
            };
            self.model
                .apply(&s, &once)?
                .into_iter()
                .map(|(n, p)| Some(p * self.advice_cost(&n)?))
                .sum()
        })
    }

    /// Question about the mods an action takes away, or `None` if that is settled.
    fn pick_step(&self, it: &Item, op: &Op, picked: &[usize]) -> Option<(String, Vec<usize>)> {
        let on = |side: Option<Side>| -> Vec<usize> {
            (0..it.mods.len())
                .filter(|&i| {
                    !it.mods[i].fractured && side.is_none_or(|s| self.side(it.mods[i].kind) == s)
                })
                .collect()
        };
        if let Op::Reforge {
            prefix,
            suffix,
            bloodmark,
        } = op
        {
            // It does not matter which of the marked suffixes gets the Bloodmark.
            let suffixes = suffix.count + u8::from(!bloodmark.is_empty());
            for (side, count) in [(Side::Prefix, prefix.count), (Side::Suffix, suffixes)] {
                let done = picked
                    .iter()
                    .filter(|&&i| self.side(it.mods[i].kind) == side)
                    .count();
                if done < count as usize {
                    // Best mods to mark first, never a good target.
                    let mut from = on(Some(side));
                    from.retain(|i| {
                        !picked.contains(i)
                            && !matches!(it.mods[*i].kind, Kind::Forgemark(..))
                            && self.wanted(it.mods[*i].kind) != Some(true)
                    });
                    from.sort_by(|&a, &b| {
                        self.mark_rank(&it.mods[a])
                            .partial_cmp(&self.mark_rank(&it.mods[b]))
                            .unwrap()
                    });
                    return Some((
                        tr!(
                            "question.forgemark",
                            side = side_name(side),
                            number = done + 1,
                            count = count
                        ),
                        from,
                    ));
                }
            }
            return None;
        }
        if !picked.is_empty() {
            return None;
        }
        let full = self.room(it, Side::Prefix) + self.room(it, Side::Suffix) == 0;
        let from = match op {
            Op::Annul {
                desecrated_only: true,
                ..
            } => on(None)
                .into_iter()
                .filter(|&i| it.mods[i].desecrated || matches!(it.mods[i].kind, Kind::Special(_)))
                .collect(),
            Op::Annul { side, .. } | Op::Chaos { side, .. } | Op::EssenceOfAbyss { side } => {
                on(*side)
            }
            Op::PerfectEssence {
                group, or, side, ..
            } => {
                let own = self.model.pool.groups[*group].side;
                on(if or.is_none() && self.room(it, own) == 0 {
                    Some(own)
                } else {
                    *side
                })
            }
            Op::Desecrate { side, .. }
                if full && !it.mods.iter().any(|m| matches!(m.kind, Kind::Mark(_))) =>
            {
                on(*side)
            }
            Op::Flux { conversions, .. } => {
                let source = |i: &usize| {
                    let group = self.group(it.mods[*i].kind);
                    conversions.iter().any(|c| Some(c.from) == group)
                };
                on(None).into_iter().filter(source).collect()
            }
            Op::Fracture => on(None)
                .into_iter()
                .filter(|&i| {
                    !it.mods[i].desecrated
                        && !matches!(it.mods[i].kind, Kind::Mark(_) | Kind::Special(_))
                })
                .collect(),
            _ => return None,
        };
        let question = match op {
            Op::Fracture => tr!("question.which_fractured"),
            Op::Flux { .. } => tr!("question.which_transformed"),
            _ => tr!("question.which_removed"),
        };
        Some((question.into(), from))
    }

    /// Order in which mods should be marked with Forgemarks, as in `Op::Reforge`: low tiers of
    /// wanted mods, then desecration-only mods and the Mark, then the rarest unwanted mods.
    /// Ties are broken as in the modeler, because the solution only knows its choice.
    fn mark_rank(&self, m: &ItemMod) -> (u8, f64, usize, bool) {
        match m.kind {
            Kind::Regular { group, .. } => match (
                self.model.target_of_group(group),
                self.model.class_of_group(group),
            ) {
                // Last: a flux could still turn it into a wanted one.
                (Some(i), _) if self.model.is_helper(i) && self.good_tier(m.kind, i).0 => {
                    (4, 0.0, i, false)
                }
                (Some(i), _) => (0, 0.0, i, false),
                (None, Some(c)) => (2, self.model.class_mark_weight(c), c, !m.desecrated),
                (None, None) => (2, 0.0, 0, false),
            },
            Kind::Special(_) | Kind::Mark(_) => (1, 0.0, 0, false),
            Kind::Other(_) | Kind::Forgemark(..) => (3, 0.0, 0, false),
        }
    }

    /// Every mod that can appear in a slot.
    fn candidates(&self, it: &Item, slot: &Slot) -> Vec<Candidate> {
        let m = &self.model;
        // Is a mod of one of these families on the item?
        let present = |g: &Group| {
            it.mods.iter().any(|x| {
                self.group_data(x.kind)
                    .is_some_and(|y| y.shares_family(&g.families))
            })
        };
        let fits = |s: Side| slot.side.is_none_or(|x| x == s) && self.room(it, s) > 0;
        let mut out: Vec<(Kind, f64)> = Vec::new();
        for &group in &slot.bloodmark {
            let g = &m.pool.groups[group];
            if fits(g.side) && !present(g) && g.tiers[0].level <= m.ilvl {
                out.push((Kind::Regular { group, tier: 0 }, 1.0));
            }
        }
        for (group, g) in m.pool.groups.iter().enumerate() {
            if !slot.bloodmark.is_empty() {
                break;
            }
            let rolls = match g.source {
                Source::Normal => true,
                // Of two runes with mods, only the wanted one is ever socketed.
                Source::Rune(_) => it.runes & POOL_RUNE != 0 && m.pool_rune() == Some(g.source),
                _ => false,
            };
            if rolls && fits(g.side) && !present(g) {
                out.extend(
                    (0..g.tiers.len())
                        .filter(|&t| m.tier_allowed(group, t, slot.filter))
                        .map(|tier| {
                            (
                                Kind::Regular { group, tier },
                                m.tier_weight(&g.tiers[tier], slot.filter),
                            )
                        }),
                );
            }
        }
        if let Some(lich) = slot.reveal {
            for (i, e) in self.class.exclusives.iter().enumerate() {
                if fits(e.side)
                    && (lich.is_none() || lich == e.lich)
                    && !present(&self.class.pool.groups[self.class.exclusive_groups[i]])
                {
                    out.push((Kind::Special(i), 0.0));
                }
            }
        }
        let total: f64 = out.iter().map(|x| x.1).sum();
        out.into_iter()
            .map(|(kind, w)| Candidate {
                new: ItemMod {
                    fractured: slot.fractured,
                    desecrated: slot.reveal.is_some(),
                    ..ItemMod::new(kind)
                },
                chance: slot.reveal.is_none().then_some(w / total),
            })
            .collect()
    }
}
