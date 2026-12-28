//! The Well of Souls: what it offers, and what the player takes.

use super::state::normalize;
use super::{ABSENT, Abyss, BAD, Dist, EXCLUSIVE_LEVEL, GOOD, LevelFilter, Model, State};
use crate::data::{Side, Source};
use smallvec::SmallVec;

const EXPLORE: f64 = 1e-9;

/// What the player takes from a reveal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Pick {
    Good(usize),
    Bad(usize),
    Class(usize),
    Exclusive,
    /// Index into `Model::clashes`.
    ExclusiveFamily(usize),
}

impl Model {
    /// Desecration-only targets a reveal on `side` can offer.
    fn available_special_targets(
        &self,
        s: &State,
        side: Side,
        lich: Option<usize>,
    ) -> SmallVec<[usize; 4]> {
        let blocked = self.blocked_groups(s);
        let fits = |i: usize| match self.pool.groups[self.targets[i].group].source {
            Source::Desecration(l) => {
                lich.is_none_or(|x| Some(x) == l)
                    && self.target_side(i) == side
                    && s.tgt[i] == ABSENT
                    && !blocked.contains(&self.targets[i].group)
            }
            _ => false,
        };
        (0..self.targets.len()).filter(|&i| fits(i)).collect()
    }

    /// Desecration-only mods a reveal on `side` can offer: number without a clash, and per clash.
    /// Those whose family is on the item are out, and so are the other Liches' with a Lich omen.
    fn available_exclusives(
        &self,
        s: &State,
        side: Side,
        lich: Option<usize>,
    ) -> (usize, Vec<usize>) {
        let count = |per: [usize; 3]| lich.map_or(per.iter().sum(), |l| per[l]);
        let all = count(if side == Side::Prefix {
            self.options.exclusive_prefix
        } else {
            self.options.exclusive_suffix
        });
        let clashing: Vec<usize> = self
            .clashes
            .iter()
            .map(|c| if c.side == side { count(c.per_lich) } else { 0 })
            .collect();
        let plain = all - clashing.iter().sum::<usize>();
        (
            plain,
            self.clashes
                .iter()
                .zip(clashing)
                .map(|(c, n)| if self.clash_present(s, c) { 0 } else { n })
                .collect(),
        )
    }

    /// Well of Souls reveal of a desecrated mod on `side` (with the exclusive-option rule).
    /// Returns (chosen good target or None = take a non-target option, probability).
    ///
    /// [ASSUMPTION, see research notes] 3 options; if exclusive mods exist for this side one
    /// option is exclusive and the other two are drawn without replacement (by group) from the
    /// regular pool with regular weights. The player takes a good target that is still needed if
    /// one is offered (the rarer one if two are), otherwise a non-target option. Echoes: reroll
    /// once if no needed target is offered. With `set_pick_values` the best option is taken.
    pub fn reveal(
        &self,
        s: &State,
        side: Side,
        f: LevelFilter,
        echoes: bool,
        lich: Option<usize>,
    ) -> Vec<(Option<usize>, f64)> {
        let mut out: Vec<(Option<usize>, f64)> = Vec::new();
        for (pick, p) in self.reveal_picks(s, side, f, echoes, lich) {
            let key = if let Pick::Good(i) = pick {
                Some(i)
            } else {
                None
            };
            match out.iter_mut().find(|x| x.0 == key) {
                Some(x) => x.1 += p,
                None => out.push((key, p)),
            }
        }
        out.sort_by_key(|(k, _)| k.map_or(usize::MAX, |i| i));
        out
    }

    /// Like `reveal`, but says which non-target option is taken.
    pub(super) fn reveal_picks(
        &self,
        s: &State,
        side: Side,
        f: LevelFilter,
        echoes: bool,
        lich: Option<usize>,
    ) -> Vec<(Pick, f64)> {
        let mut offers = Offers::default();
        self.offer_targets(s, side, f, &mut offers);
        self.offer_junk(s, side, f, &mut offers);
        let kinds = self.offer_exclusives(s, side, lich, &mut offers);
        let exclusive: usize = kinds.iter().map(|k| k.number).sum();
        let Offers {
            outcomes,
            mut groups,
        } = offers;
        let values = self.values_of_picks(s, side, f, &outcomes);
        let rank = self.rank_picks(s, f, &outcomes, values.as_deref());
        let mut p_pick = vec![0.0; outcomes.len()];
        if kinds.is_empty() {
            draw(&mut groups, &rank, 3, 1.0, None, &mut p_pick);
        }
        // The forced option is any of the available desecration-only mods, with equal odds. The
        // two others are drawn from the regular mods and the remaining desecration-only ones.
        for k in kinds {
            let prob = k.number as f64 / exclusive as f64;
            groups[k.group].left -= 1;
            draw(&mut groups, &rank, 2, prob, Some(k.outcome), &mut p_pick);
            groups[k.group].left += 1;
        }
        if echoes {
            // Outcomes that are kept; anything worse is rerolled.
            let keep: Vec<bool> = match &values {
                Some(v) => {
                    let mean: f64 = v
                        .iter()
                        .zip(&p_pick)
                        .filter(|(_, p)| **p > 0.0)
                        .map(|(v, p)| v * p)
                        .sum();
                    v.iter().map(|&x| x <= mean).collect()
                }
                None => outcomes
                    .iter()
                    .map(|&o| matches!(o, Pick::Good(i) if self.needed(s, i) || self.is_helper(i)))
                    .collect(),
            };
            p_pick = reroll_once(&p_pick, &keep);
        }
        if self.explore_picks {
            // With a forced desecration-only option, junk and bad tiers are never worth taking.
            for (o, p) in outcomes.iter().zip(&mut p_pick) {
                if exclusive == 0 || matches!(o, Pick::Good(_)) {
                    *p += EXPLORE;
                }
            }
        }
        outcomes
            .into_iter()
            .zip(p_pick)
            .filter(|(_, p)| *p > 0.0)
            .collect()
    }

    /// The targets that aren't on the item yet.
    fn offer_targets(&self, s: &State, side: Side, f: LevelFilter, offers: &mut Offers) {
        let blocked = self.blocked_groups(s);
        for (i, t) in self.targets.iter().enumerate() {
            if s.tgt[i] != ABSENT || self.target_side(i) != side || blocked.contains(&t.group) {
                continue;
            }
            let similar = self.similar_weight(s, i, f);
            if similar.as_ref().is_some_and(|x| !x.first) {
                continue;
            }
            let left = similar.as_ref().map_or(1, |x| x.number);
            let (g, b) =
                similar.map_or_else(|| self.split_weight(t.group, f, t.min_level), |x| x.weight);
            if g + b > 0.0 {
                let mut o = Vec::new();
                for (w, pick) in [(g, Pick::Good(i)), (b, Pick::Bad(i))] {
                    if w > 0.0 {
                        o.push((offers.outcomes.len(), w / (g + b)));
                        offers.outcomes.push(pick);
                    }
                }
                offers.groups.push(Offered {
                    weight: g + b,
                    left,
                    outcomes: o,
                });
            }
        }
    }

    /// Unwanted regular mods.
    fn offer_junk(&self, s: &State, side: Side, f: LevelFilter, offers: &mut Offers) {
        let blocked = self.blocked_groups(s);
        for (ci, c) in self.classes.iter().enumerate() {
            let free = c.units.len() - s.junk[ci] as usize;
            if c.side != side || free == 0 || self.class_blocked(&blocked, ci) {
                continue;
            }
            // Options of one reveal can share a family, so each mod of the unit is one of its own.
            if let [unit] = &c.units[..]
                && unit.len() > 1
            {
                for &g in unit {
                    let weight = self.split_weight(g, f, 0).0;
                    if weight > 0.0 {
                        offers.groups.push(Offered {
                            weight,
                            left: 1,
                            outcomes: vec![(offers.outcomes.len(), 1.0)],
                        });
                    }
                }
                offers.outcomes.push(Pick::Class(ci));
                continue;
            }
            let w = self.class_free_weight(ci, f, s.junk[ci] as usize);
            if w > 0.0 {
                offers.groups.push(Offered {
                    weight: w / free as f64,
                    left: free,
                    outcomes: vec![(offers.outcomes.len(), 1.0)],
                });
                offers.outcomes.push(Pick::Class(ci));
            }
        }
    }

    /// The desecration-only mods, of which one is always offered.
    fn offer_exclusives(
        &self,
        s: &State,
        side: Side,
        lich: Option<usize>,
        offers: &mut Offers,
    ) -> Vec<ExclusiveKind> {
        let (plain, clashing) = self.available_exclusives(s, side, lich);
        let clashing = clashing.into_iter().enumerate();
        let wanted = self.available_special_targets(s, side, lich).into_iter();
        let mut kinds = Vec::new();
        for (pick, number) in std::iter::once((Pick::Exclusive, plain))
            .chain(clashing.map(|(k, n)| (Pick::ExclusiveFamily(k), n)))
            .chain(wanted.map(|i| (Pick::Good(i), 1)))
            .filter(|x| x.1 > 0)
        {
            let outcome = offers.outcomes.len();
            kinds.push(ExclusiveKind {
                group: offers.groups.len(),
                outcome,
                number,
            });
            offers.groups.push(Offered {
                weight: self.options.exclusive_weight,
                left: number,
                outcomes: vec![(outcome, 1.0)],
            });
            offers.outcomes.push(pick);
        }
        kinds
    }

    /// Is another good target `i` still needed?
    fn needed(&self, s: &State, i: usize) -> bool {
        self.requirements
            .iter()
            .any(|r| r.members.contains(&i) && self.good_count(s, r) < r.count)
    }

    /// Expected cost to finish after each pick. `None` if no value is known (possible only without
    /// `with_explored_picks`): then the fixed rule applies.
    fn values_of_picks(
        &self,
        s: &State,
        side: Side,
        f: LevelFilter,
        outcomes: &[Pick],
    ) -> Option<Vec<f64>> {
        let map = self.pick_values.as_ref()?;
        let value = |p: Pick| -> Option<f64> {
            self.after_reveal(s, side, p, f)
                .into_iter()
                .map(|(x, q)| map(&self.canonical(x)).map(|v| v * q))
                .sum()
        };
        let values: Vec<f64> = outcomes
            .iter()
            .map(|&p| value(p).unwrap_or(f64::INFINITY))
            .collect();
        values.iter().any(|x| x.is_finite()).then_some(values)
    }

    /// Rank per outcome, 0 = best. Equally good ones share a rank; of those, the one offered first
    /// is taken.
    fn rank_picks(
        &self,
        s: &State,
        f: LevelFilter,
        outcomes: &[Pick],
        values: Option<&[f64]>,
    ) -> Vec<usize> {
        let cmp = |a: usize, b: usize| match values {
            Some(v) => v[a].total_cmp(&v[b]),
            None => self
                .rule_key(s, f, outcomes[a])
                .partial_cmp(&self.rule_key(s, f, outcomes[b]))
                .unwrap(),
        };
        let mut order: Vec<usize> = (0..outcomes.len()).collect();
        order.sort_by(|&a, &b| cmp(a, b));
        let mut rank = vec![0; outcomes.len()];
        for r in 1..order.len() {
            let tie = cmp(order[r - 1], order[r]).is_eq();
            rank[order[r]] = if tie { rank[order[r - 1]] } else { r };
        }
        rank
    }

    /// Fixed rule, lowest first: needed good target (rarest first), one that a flux can use,
    /// desecration-only mod, junk, anything else.
    fn rule_key(&self, s: &State, f: LevelFilter, pick: Pick) -> (u8, f64) {
        let good_weight = |i: usize| {
            self.split_weight(self.targets[i].group, f, self.targets[i].min_level)
                .0
        };
        let needed = |i: usize| self.needed(s, i);
        match pick {
            Pick::Good(i) if needed(i) => (0, good_weight(i)),
            Pick::Good(i) if self.is_helper(i) => (1, -1.0),
            // Rather not one that blocks a needed target.
            Pick::ExclusiveFamily(k)
                if self
                    .targets
                    .iter()
                    .enumerate()
                    .any(|(i, t)| self.clashes[k].groups.contains(&t.group) && needed(i)) =>
            {
                (1, 1.0)
            }
            Pick::Exclusive | Pick::ExclusiveFamily(_) => (1, 0.0),
            Pick::Class(_) => (2, 0.0),
            Pick::Good(_) => (3, 0.0),
            Pick::Bad(i) => (4, good_weight(i)),
        }
    }

    /// Item state after taking `pick` from a reveal on `side`. The level of a target is drawn
    /// from its good or bad tiers under the reveal's filter.
    pub(super) fn after_reveal(&self, s: &State, side: Side, pick: Pick, f: LevelFilter) -> Dist {
        let mut n = s.clone();
        match pick {
            Pick::Good(i) if self.is_special(i) => {
                n.tgt[i] = GOOD;
                n.tgt_lvl[i] = self.target_bucket(i, EXCLUSIVE_LEVEL) as u8;
                n.abyss = self.encode_abyss(Abyss::Target(i));
                vec![(n, 1.0)]
            }
            Pick::Good(i) | Pick::Bad(i) if self.similar_weight(s, i, f).is_some() => {
                n.tgt[i] = if pick == Pick::Good(i) { GOOD } else { BAD };
                n.abyss = self.encode_abyss(Abyss::Target(i));
                vec![(n, 1.0)]
            }
            Pick::Good(i) | Pick::Bad(i) => {
                let good = matches!(pick, Pick::Good(_));
                n.tgt[i] = if good { GOOD } else { BAD };
                n.abyss = self.encode_abyss(Abyss::Target(i));
                normalize(
                    self.target_tiers(i, f)
                        .into_iter()
                        .filter(|x| x.0 == good)
                        .map(|(_, b, w)| {
                            let mut m = n.clone();
                            m.tgt_lvl[i] = b as u8;
                            (m, w)
                        })
                        .collect(),
                )
            }
            Pick::Class(ci) => {
                n.junk[ci] += 1;
                n.abyss = self.encode_abyss(Abyss::Class(ci));
                vec![(n, 1.0)]
            }
            Pick::Exclusive | Pick::ExclusiveFamily(_) => {
                n.abyss = self.encode_abyss(match pick {
                    Pick::ExclusiveFamily(k) => Abyss::ExclusiveFamily(side, k),
                    _ => Abyss::Exclusive(side),
                });
                vec![(n, 1.0)]
            }
        }
    }

    /// Can a Lich omen be used for a reveal on `side`? Only if that Lich has a mod to offer (Ben).
    pub(super) fn lich_available(&self, s: &State, side: Side, lich: Option<usize>) -> bool {
        let (plain, clashing) = self.available_exclusives(s, side, lich);
        lich.is_none()
            || plain + clashing.iter().sum::<usize>() > 0
            || !self.available_special_targets(s, side, lich).is_empty()
    }
}

/// A mod group, or several equal ones, that a reveal can offer.
struct Offered {
    weight: f64,
    left: usize,
    /// (index into `Offers::outcomes`, probability given that this group is offered)
    outcomes: Vec<(usize, f64)>,
}

/// Everything that a reveal can offer.
#[derive(Default)]
struct Offers {
    outcomes: Vec<Pick>,
    groups: Vec<Offered>,
}

/// Desecration-only mods that lead to the same state.
struct ExclusiveKind {
    /// Index into `Offers::groups`.
    group: usize,
    /// Index into `Offers::outcomes`.
    outcome: usize,
    number: usize,
}

/// Recursive draw without replacement; `best` = best outcome offered so far.
fn draw(
    groups: &mut [Offered],
    rank: &[usize],
    left: usize,
    prob: f64,
    best: Option<usize>,
    out: &mut [f64],
) {
    let total: f64 = groups.iter().map(|e| e.weight * e.left as f64).sum();
    if left == 0 || total <= 0.0 {
        if let Some(o) = best {
            out[o] += prob;
        }
        return;
    }
    for k in 0..groups.len() {
        if groups[k].left == 0 {
            continue;
        }
        let pk = prob * groups[k].weight * groups[k].left as f64 / total;
        groups[k].left -= 1;
        for j in 0..groups[k].outcomes.len() {
            let (o, q) = groups[k].outcomes[j];
            let best = best.filter(|&b| rank[b] <= rank[o]).unwrap_or(o);
            draw(groups, rank, left - 1, pk * q, Some(best), out);
        }
        groups[k].left += 1;
    }
}

/// The odds `p` if everything that isn't kept is rerolled once.
fn reroll_once(p: &[f64], keep: &[bool]) -> Vec<f64> {
    let odds = || p.iter().zip(keep);
    let reroll: f64 = odds().filter(|(_, k)| !**k).map(|(p, _)| p).sum();
    odds()
        .map(|(p, k)| if *k { p * (1.0 + reroll) } else { p * reroll })
        .collect()
}
