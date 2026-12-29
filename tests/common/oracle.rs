//! A second, independent implementation of the rules in `03_systems.md`, used to check the modeler.
//!
//! It works on concrete items (named mods with tiers) and enumerates every outcome by brute force:
//! no lumping, no projection, no code shared with `model`. `project` maps a concrete item to the
//! modeler's state, so the modeler is right exactly when
//! `project(oracle.apply(item)) == model.apply(project(item))` for every item and operation.

use poe_calc::data::{ModPool, Side, Source};
use poe_calc::model::{
    Abyss, BAD, Catalyst, Fractured, GOOD, LevelFilter, Markable, Model, Op, Rarity, State,
    TWO_CRAFTED,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// (group, tier) of the normal pool.
    Regular(usize, usize),
    /// Desecration-only mod: true = prefix, and the regular group of the same family, if any (two for
    /// a mod with two families, else the same one twice).
    Exclusive(bool, Families),
    /// Mark of the Abyssal Lord; true = prefix.
    Mark(bool),
    /// Forgemark that waits for the reforge: true = prefix, and the minimum modifier level.
    Forgemark(bool, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mod {
    pub kind: Kind,
    pub fractured: bool,
    pub desecrated: bool,
    /// Came from an essence (the Mark too).
    pub crafted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Item {
    pub rarity: Rarity,
    /// Sorted, so equal items compare equal.
    pub mods: Vec<Mod>,
    /// Astrid's Creativity is socketed: two crafted mods instead of one.
    pub rune: bool,
    /// Bits as in the modeler: 1 = Thrud's Might or similar, 2 = Serle's Triumph.
    pub runes: u8,
}

/// Regular groups that share a family with a desecration-only mod: two, or one twice.
type Families = Option<(usize, usize)>;
type Dist = Vec<(Item, f64)>;

pub struct Oracle {
    /// Prefixes and suffixes that must stay open.
    open: [usize; 2],
    catalysts: Vec<Catalyst>,
    max_quality: u32,
    /// Prefixes and suffixes of a Rare item.
    max_affixes: [usize; 2],
    jewel: bool,
    pub pool: ModPool,
    pub ilvl: u32,
    /// (group, min level)
    pub targets: Vec<(usize, u32)>,
    /// Every desecration-only mod: (prefix?, Lich, regular groups of the same families).
    pub exclusive: Vec<(bool, usize, Families)>,
    /// Junk class of each group, for choosing which mods to Forgemark.
    pub classes: Vec<Vec<usize>>,
    /// Groups among the targets that only a flux can use, and whether Serle's Triumph is offered.
    pub helpers: Vec<usize>,
    pub suffix_rune: bool,
}

fn plain(g: usize, t: usize) -> Mod {
    Mod {
        kind: Kind::Regular(g, t),
        fractured: false,
        desecrated: false,
        crafted: false,
    }
}

fn is(side: Side, prefix: bool) -> bool {
    (side == Side::Prefix) == prefix
}

impl Item {
    fn with(&self, m: Mod) -> Item {
        let mut n = self.clone();
        n.mods.push(m);
        n.mods.sort();
        n
    }
    fn without(&self, i: usize) -> Item {
        let mut n = self.clone();
        n.mods.remove(i);
        n
    }
}

impl Oracle {
    pub fn new(m: &Model) -> Oracle {
        let mut exclusive = Vec::new();
        for (prefix, per_lich) in [
            (true, m.options.exclusive_prefix),
            (false, m.options.exclusive_suffix),
        ] {
            for lich in 0..3 {
                let clashes = m
                    .clashes
                    .iter()
                    .filter(|c| is(c.side, prefix))
                    .flat_map(|c| {
                        let pair = (c.groups[0], *c.groups.last().unwrap());
                        vec![Some(pair); c.per_lich[lich]]
                    });
                let of_lich: Vec<_> = clashes
                    .chain(std::iter::repeat(None))
                    .take(per_lich[lich])
                    .collect();
                exclusive.extend(of_lich.into_iter().map(|g| (prefix, lich, g)));
            }
        }
        Oracle {
            pool: m.pool.clone(),
            catalysts: m.options.catalysts.clone(),
            max_quality: m.options.max_quality,
            max_affixes: m.options.max_affixes,
            jewel: m.options.jewel,
            ilvl: m.ilvl,
            targets: m.targets.iter().map(|t| (t.group, t.min_level)).collect(),
            exclusive,
            open: m.open,
            helpers: (0..m.targets.len())
                .filter(|&i| m.is_helper(i))
                .map(|i| m.targets[i].group)
                .collect(),
            suffix_rune: m.most_affixes(Side::Suffix) > m.options.max_affixes[1],
            classes: m.classes.iter().map(|c| c.groups().collect()).collect(),
        }
    }

    fn prefix(&self, k: Kind) -> bool {
        match k {
            Kind::Regular(g, _) => self.pool.groups[g].side == Side::Prefix,
            Kind::Exclusive(p, _) | Kind::Mark(p) | Kind::Forgemark(p, _) => p,
        }
    }
    fn on_side(&self, it: &Item, prefix: bool) -> usize {
        it.mods
            .iter()
            .filter(|m| self.prefix(m.kind) == prefix)
            .count()
    }
    /// Changes to the number of mods allowed are applied to the limit of each rarity.
    fn cap(&self, rarity: Rarity, prefix: bool) -> usize {
        let rare = self.max_affixes[usize::from(!prefix)];
        match rarity {
            Rarity::Normal => 0,
            Rarity::Magic if self.jewel => rare.saturating_sub(1),
            Rarity::Magic if rare < 3 => 0,
            Rarity::Magic => rare - 2,
            Rarity::Rare => rare,
        }
    }
    fn cap_of(&self, it: &Item, prefix: bool) -> usize {
        let rune = it.runes & 2 != 0 && !prefix && it.rarity != Rarity::Normal;
        let more = it.mods.iter().map(|m| match m.kind {
            Kind::Regular(g, _) => self.pool.groups[g].more_affixes[usize::from(!prefix)],
            _ => 0,
        });
        self.cap(it.rarity, prefix) + usize::from(rune) + more.sum::<usize>()
    }
    fn room(&self, it: &Item, prefix: bool) -> bool {
        self.on_side(it, prefix) < self.cap_of(it, prefix)
    }
    fn level(&self, k: Kind) -> u32 {
        match k {
            Kind::Regular(g, t) => self.pool.groups[g].tiers[t].level,
            Kind::Exclusive(..) => 65,
            Kind::Mark(_) | Kind::Forgemark(..) => 1,
        }
    }
    fn good_target(&self, k: Kind) -> bool {
        matches!(k, Kind::Regular(g, _) if self.targets.iter().any(|&(tg, l)| tg == g && self.level(k) >= l))
    }
    fn is_target(&self, k: Kind) -> bool {
        matches!(k, Kind::Regular(g, _) if self.targets.iter().any(|t| t.0 == g))
    }

    /// Does the item have a mod of this regular group's family (regular or desecration-only)?
    fn has_family(&self, it: &Item, g: usize) -> bool {
        let same = |x: usize| self.pool.groups[x].shares_family(&self.pool.groups[g].families);
        it.mods.iter().any(|m| {
            matches!(m.kind, Kind::Regular(x, _) if same(x))
                || matches!(m.kind, Kind::Exclusive(_, Some(x)) if same(x.0) || same(x.1))
        })
    }

    /// Desecration-only mods that a reveal can offer.
    fn exclusives(&self, it: &Item, prefix: bool, lich: Option<usize>) -> Vec<Families> {
        let ok = |x: &&(bool, usize, Families)| {
            x.0 == prefix
                && lich.is_none_or(|l| l == x.1)
                && !x
                    .2
                    .is_some_and(|g| self.has_family(it, g.0) || self.has_family(it, g.1))
        };
        self.exclusive.iter().filter(ok).map(|x| x.2).collect()
    }

    /// Weighted tiers of the normal pool that may be drawn on one side: §2 "Adding a mod",
    /// "Item level" and "Level filters".
    fn draws(&self, it: &Item, prefix: bool, f: LevelFilter) -> Vec<(usize, usize, f64)> {
        let mut out = Vec::new();
        for (g, group) in self.pool.groups.iter().enumerate() {
            // One mod per family, whatever its source.
            // Only essences and Bloodmarks give the others.
            if self.has_family(it, g)
                || !is(group.side, prefix)
                || !(group.source == Source::Normal
                    || matches!(group.source, Source::Rune(_)) && it.runes & 1 != 0)
            {
                continue;
            }
            let rollable: Vec<usize> = (0..group.tiers.len())
                .filter(|&t| group.tiers[t].level <= self.ilvl)
                .collect();
            for &t in &rollable {
                let best = Some(&t) == rollable.last();
                if group.tiers[t].level >= f.min_level || (f.top_tier_exempt() && best) {
                    let enhanced = f
                        .catalyst
                        .is_some_and(|c| group.tiers[t].tags.contains(&self.catalysts[c].tag));
                    let factor = if enhanced {
                        self.catalysts[f.catalyst.unwrap()].factor
                    } else {
                        1.0
                    };
                    out.push((g, t, group.tiers[t].weight * factor));
                }
            }
        }
        out
    }

    fn add(&self, it: &Item, f: LevelFilter, side: Option<Side>) -> Dist {
        let mut c = Vec::new();
        for prefix in [true, false] {
            if self.room(it, prefix) && side.is_none_or(|s| is(s, prefix)) {
                c.extend(self.draws(it, prefix, f));
            }
        }
        let total: f64 = c.iter().map(|x| x.2).sum();
        c.into_iter()
            .map(|(g, t, w)| (it.with(plain(g, t)), w / total))
            .collect()
    }

    /// Indices of the mods a removal may hit.
    fn removable(&self, it: &Item, side: Option<Side>) -> Vec<usize> {
        (0..it.mods.len())
            .filter(|&i| {
                !it.mods[i].fractured && side.is_none_or(|s| is(s, self.prefix(it.mods[i].kind)))
            })
            .collect()
    }
    fn uniform(it: &Item, ids: &[usize]) -> Dist {
        ids.iter()
            .map(|&i| (it.without(i), 1.0 / ids.len() as f64))
            .collect()
    }

    /// All ordered draws of `left` options without replacement; calls `out(offered, p)`.
    fn options(
        &self,
        prefix: bool,
        reg: &[(usize, usize, f64)],
        excl: &[Families],
        left: usize,
        offered: &mut Vec<Kind>,
        p: f64,
        out: &mut dyn FnMut(&[Kind], f64),
    ) {
        let total: f64 = reg.iter().map(|x| x.2).sum::<f64>() + 1000.0 * excl.len() as f64;
        if left == 0 || total == 0.0 {
            return out(offered, p);
        }
        for &(g, t, w) in reg {
            let rest: Vec<_> = reg.iter().copied().filter(|x| x.0 != g).collect();
            offered.push(Kind::Regular(g, t));
            self.options(prefix, &rest, excl, left - 1, offered, p * w / total, out);
            offered.pop();
        }
        for (g, n, rest) in Self::take_one(excl) {
            offered.push(Kind::Exclusive(prefix, g));
            self.options(
                prefix,
                reg,
                &rest,
                left - 1,
                offered,
                p * 1000.0 * n / total,
                out,
            );
            offered.pop();
        }
    }

    /// Each different kind of desecration-only mod, how many there are, and what is left without one.
    fn take_one(excl: &[Families]) -> Vec<(Families, f64, Vec<Families>)> {
        let mut kinds: Vec<Families> = excl.to_vec();
        kinds.sort();
        kinds.dedup();
        let without = |g| {
            let mut rest = excl.to_vec();
            rest.remove(rest.iter().position(|x| *x == g).unwrap());
            rest
        };
        kinds
            .into_iter()
            .map(|g| {
                (
                    g,
                    excl.iter().filter(|x| **x == g).count() as f64,
                    without(g),
                )
            })
            .collect()
    }

    /// Rule 5 on a side without desecration-only mods: a miss has to take one of the regular
    /// options. The first junk mod offered, else the bad tier of the rarest target.
    fn miss(&self, offered: &[Kind], rarity: &dyn Fn(&Kind) -> f64) -> Option<Kind> {
        let junk = offered.iter().copied().find(|&k| !self.is_target(k));
        junk.or_else(|| {
            offered
                .iter()
                .copied()
                .min_by(|a, b| rarity(a).total_cmp(&rarity(b)))
        })
    }

    /// Reveal rules 4 and 5: `visit(option taken, number of desecration-only options, p)`.
    pub fn reveal(
        &self,
        it: &Item,
        prefix: bool,
        f: LevelFilter,
        lich: Option<usize>,
        visit: &mut dyn FnMut(Kind, usize, f64),
    ) {
        let excl = self.exclusives(it, prefix, lich);
        let reg = self.draws(it, prefix, f);
        let rarity = |k: &Kind| {
            // Weight of the good tiers this reveal can offer.
            let Kind::Regular(g, _) = *k else {
                unreachable!()
            };
            reg.iter()
                .filter(|x| x.0 == g && self.good_target(Kind::Regular(g, x.1)))
                .map(|x| x.2)
                .sum::<f64>()
        };
        let mut out = |offered: &[Kind], p: f64| {
            let pick = offered
                .iter()
                .copied()
                .filter(|&k| self.good_target(k))
                .min_by(|a, b| rarity(a).total_cmp(&rarity(b)));
            // A miss: the first desecration-only option, but rather one that blocks no target.
            let special: Vec<Kind> = offered
                .iter()
                .copied()
                .filter(|k| matches!(k, Kind::Exclusive(..)))
                .collect();
            let harmless = |k: &&Kind| !matches!(k, Kind::Exclusive(_, Some(g)) if self.targets.iter().any(|t| t.0 == g.0 || t.0 == g.1));
            let pick = pick
                .or(special.iter().find(harmless).copied())
                .or(special.first().copied());
            visit(
                pick.or_else(|| self.miss(offered, &rarity))
                    .expect("something is offered"),
                special.len(),
                p,
            );
        };
        if excl.is_empty() {
            self.options(prefix, &reg, &excl, 3, &mut Vec::new(), 1.0, &mut out);
        }
        for (g, n, rest) in Self::take_one(&excl) {
            self.options(
                prefix,
                &reg,
                &rest,
                2,
                &mut vec![Kind::Exclusive(prefix, g)],
                n / excl.len() as f64,
                &mut out,
            );
        }
    }

    fn reveal_onto(
        &self,
        it: &Item,
        prefix: bool,
        f: LevelFilter,
        echoes: bool,
        lich: Option<usize>,
    ) -> Dist {
        let mut picks: HashMap<Kind, f64> = HashMap::new();
        self.reveal(it, prefix, f, lich, &mut |k, _, p| {
            *picks.entry(k).or_default() += p
        });
        if echoes {
            // Reroll once unless a target at a good tier was taken.
            let good = |k: &Kind| self.good_target(*k);
            let miss: f64 = picks.iter().filter(|(k, _)| !good(k)).map(|(_, p)| p).sum();
            for (k, p) in &mut picks {
                *p *= if good(k) { 1.0 + miss } else { miss };
            }
        }
        picks
            .into_iter()
            .map(|(kind, p)| {
                (
                    it.with(Mod {
                        kind,
                        fractured: false,
                        desecrated: true,
                        crafted: false,
                    }),
                    p,
                )
            })
            .collect()
    }

    /// §1: a fractured bad-tier target, or more fractured junk than the side has slots to spare.
    pub fn dead(&self, it: &Item) -> bool {
        let locked: Vec<Kind> = it
            .mods
            .iter()
            .filter(|m| m.fractured)
            .map(|m| m.kind)
            .collect();
        let bad_target = locked.iter().any(|&k| {
            let helper = matches!(k, Kind::Regular(g, _) if self.helpers.contains(&g));
            self.is_target(k) && !helper && !self.good_target(k)
        });
        // Bloodmarks only work before anything is fractured.
        let no_bloodmark = !locked.is_empty()
            && self.targets.iter().any(|t| {
                self.pool.groups[t.0].source == Source::Bloodforged
                    && !it
                        .mods
                        .iter()
                        .any(|m| matches!(m.kind, Kind::Regular(g, _) if g == t.0))
            });
        bad_target
            || no_bloodmark
            || [true, false].into_iter().any(|p| {
                let helper = |g: usize| self.helpers.contains(&g);
                let needed = self
                    .targets
                    .iter()
                    .filter(|t| is(self.pool.groups[t.0].side, p) && !helper(t.0))
                    .count();
                let junk = locked
                    .iter()
                    .filter(|&&k| {
                        let useless = matches!(k, Kind::Regular(g, _) if helper(g));
                        (useless || !self.is_target(k)) && self.prefix(k) == p
                    })
                    .count();
                // A mod that makes room: the one on the item, or whichever may still come.
                let bonus = |g: usize| self.pool.groups[g].more_affixes[usize::from(!p)];
                let present = it.mods.iter().find_map(|m| match m.kind {
                    Kind::Regular(g, _) if self.pool.groups[g].more_affixes != [0, 0] => {
                        Some(bonus(g))
                    }
                    _ => None,
                });
                let possible = (0..self.pool.groups.len()).map(bonus).max().unwrap();
                let more = usize::from(self.suffix_rune && !p) + present.unwrap_or(possible);
                let open = self.open[usize::from(!p)];
                !locked.is_empty() && needed + open + junk > self.cap(Rarity::Rare, p) + more
            })
    }

    /// Items left after taking off the `count` mods a player would Forgemark on one side: bad-tier
    /// targets, then the desecration-only mod or the Mark, then junk from the lightest class.
    fn unmark(&self, it: &Item, prefix: bool, count: usize) -> Dist {
        if count == 0 {
            return vec![(it.clone(), 1.0)];
        }
        let weight = |g: usize| {
            self.pool.groups[g]
                .tiers
                .iter()
                .filter(|t| t.level <= self.ilvl)
                .map(|t| t.weight)
                .sum::<f64>()
        };
        let rank = |k: Kind| -> (u8, f64, usize) {
            match k {
                Kind::Regular(g, _) if self.helpers.contains(&g) && self.good_target(k) => {
                    (3, 0.0, self.targets.iter().position(|t| t.0 == g).unwrap())
                }
                Kind::Regular(g, _) if self.is_target(k) => {
                    (0, 0.0, self.targets.iter().position(|t| t.0 == g).unwrap())
                }
                Kind::Regular(g, _) => (
                    2,
                    weight(g),
                    self.classes.iter().position(|c| c.contains(&g)).unwrap(),
                ),
                Kind::Exclusive(..) | Kind::Mark(_) => (1, 0.0, 0),
                Kind::Forgemark(..) => unreachable!(),
            }
        };
        let unwanted: Vec<usize> = (0..it.mods.len())
            .filter(|&i| {
                let k = it.mods[i].kind;
                let helper = matches!(k, Kind::Regular(g, _) if self.helpers.contains(&g));
                self.prefix(k) == prefix
                    && !matches!(k, Kind::Forgemark(..))
                    && (helper || !self.good_target(k))
            })
            .collect();
        let Some(best) = unwanted
            .iter()
            .map(|&i| rank(it.mods[i].kind))
            .min_by(|a, b| a.partial_cmp(b).unwrap())
        else {
            return vec![];
        };
        let ids: Vec<usize> = unwanted
            .into_iter()
            .filter(|&i| rank(it.mods[i].kind) == best)
            .collect();
        Self::uniform(it, &ids)
            .into_iter()
            .flat_map(|(x, p)| {
                self.unmark(&x, prefix, count - 1)
                    .into_iter()
                    .map(move |(y, q)| (y, p * q))
            })
            .collect()
    }

    pub fn apply(&self, it: &Item, op: &Op) -> Option<Dist> {
        if matches!(op, Op::Restart) {
            return Some(vec![(
                Item {
                    rarity: Rarity::Normal,
                    mods: vec![],
                    rune: false,
                    runes: 0,
                },
                1.0,
            )]);
        }
        if self.dead(it) {
            return None;
        }
        let rarity = |r: Rarity| Item {
            rarity: r,
            mods: it.mods.clone(),
            rune: false,
            runes: it.runes,
        };
        let then = |d: Dist, k: &dyn Fn(&Item) -> Dist| -> Dist {
            d.into_iter()
                .flat_map(|(x, p)| {
                    let n = k(&x);
                    // Nothing can be added: the item stays as it is.
                    if n.is_empty() {
                        vec![(x, p)]
                    } else {
                        n.into_iter().map(|(y, q)| (y, p * q)).collect()
                    }
                })
                .collect()
        };
        let needs = match op {
            Op::Transmute(_) => it.rarity == Rarity::Normal,
            Op::Augment(_) | Op::Regal(_) | Op::Essence { .. } => it.rarity == Rarity::Magic,
            Op::Alchemy if self.jewel => it.rarity == Rarity::Magic,
            Op::Alchemy => it.rarity != Rarity::Rare,
            Op::Reforge { .. } | Op::Forgemark { .. } | Op::Flux { .. } => {
                it.rarity != Rarity::Normal
            }
            Op::PoolRune | Op::SuffixRune => true,
            _ => it.rarity == Rarity::Rare,
        };
        if !needs {
            return None;
        }
        let marked = it.mods.iter().position(|m| matches!(m.kind, Kind::Mark(_)));
        let forgemarks: Vec<(bool, u32)> = (it.mods.iter())
            .filter_map(|m| match m.kind {
                Kind::Forgemark(p, min) => Some((p, min)),
                _ => None,
            })
            .collect();
        let desecrated = it.mods.iter().any(|m| m.desecrated);
        let crafted = it.mods.iter().filter(|m| m.crafted).count();
        let d = match op {
            Op::Transmute(f) => self.add(&rarity(Rarity::Magic), *f, None),
            Op::Augment(f) => self.add(it, *f, None),
            Op::Regal(f) => self.add(&rarity(Rarity::Rare), *f, None),
            Op::Alchemy => {
                let kept: Vec<Mod> = it.mods.iter().copied().filter(|m| m.fractured).collect();
                let missing = 4 - kept.len();
                let mut d = vec![(
                    Item {
                        rarity: Rarity::Rare,
                        mods: kept,
                        rune: false,
                        runes: it.runes,
                    },
                    1.0,
                )];
                for _ in 0..missing {
                    d = then(d, &|x| self.add(x, LevelFilter::NONE, None));
                }
                d
            }
            Op::Essence { group, level } => {
                let t = self.pool.groups[*group]
                    .tiers
                    .iter()
                    .position(|t| t.level == *level)
                    .unwrap();
                if self.has_family(it, *group) {
                    return None;
                }
                vec![(
                    rarity(Rarity::Rare).with(Mod {
                        crafted: true,
                        ..plain(*group, t)
                    }),
                    1.0,
                )]
            }
            Op::Exalt {
                filter,
                side,
                count,
            } => {
                let open = |p: bool| {
                    if side.is_none_or(|s| is(s, p)) {
                        self.cap_of(it, p) - self.on_side(it, p)
                    } else {
                        0
                    }
                };
                if open(true) + open(false) < *count as usize {
                    return None;
                }
                if let Some(c) = filter.catalyst {
                    let raised: u32 = it
                        .mods
                        .iter()
                        .map(|m| match m.kind {
                            Kind::Regular(g, _) => self.pool.groups[g].max_quality,
                            _ => 0,
                        })
                        .sum();
                    if self.catalysts[c].quality > (self.max_quality + raised).min(50) {
                        return None;
                    }
                }
                let mut d = self.add(it, *filter, *side);
                for _ in 1..*count {
                    d = then(d, &|x| self.add(x, *filter, *side));
                }
                d
            }
            Op::Annul {
                side,
                desecrated_only,
            } => {
                let ids: Vec<usize> = self
                    .removable(it, *side)
                    .into_iter()
                    .filter(|&i| !desecrated_only || it.mods[i].desecrated)
                    .collect();
                Self::uniform(it, &ids)
            }
            Op::Chaos {
                filter,
                side,
                whittle,
            } => {
                let mut ids = self.removable(it, *side);
                if *whittle {
                    let low = ids.iter().map(|&i| self.level(it.mods[i].kind)).min();
                    ids.retain(|&i| Some(self.level(it.mods[i].kind)) == low);
                }
                then(Self::uniform(it, &ids), &|x| self.add(x, *filter, None))
            }
            Op::Fracture => {
                let ids: Vec<usize> = (0..it.mods.len())
                    .filter(|&i| !it.mods[i].desecrated && Some(i) != marked)
                    .collect();
                if ids.len() < 4 || !forgemarks.is_empty() || it.mods.iter().any(|m| m.fractured) {
                    return None;
                }
                ids.iter()
                    .map(|&i| {
                        let m = Mod {
                            fractured: true,
                            ..it.mods[i]
                        };
                        (it.without(i).with(m), 1.0 / ids.len() as f64)
                    })
                    .collect()
            }
            Op::EssenceOfAbyss { side } => {
                if marked.is_some() || desecrated || crafted >= 1 + usize::from(it.rune) {
                    return None;
                }
                let mut d = Vec::new();
                for (x, p) in Self::uniform(it, &self.removable(it, *side)) {
                    let open: Vec<bool> = [true, false]
                        .into_iter()
                        .filter(|&s| self.room(&x, s))
                        .collect();
                    for &s in &open {
                        d.push((
                            x.with(Mod {
                                kind: Kind::Mark(s),
                                fractured: false,
                                desecrated: false,
                                crafted: true,
                            }),
                            p / open.len() as f64,
                        ));
                    }
                }
                d
            }
            Op::Desecrate {
                min_level,
                side,
                echoes,
                lich,
            } => {
                if desecrated {
                    return None;
                }
                let mut min_level = *min_level;
                // (item before the reveal, side of the new mod, probability)
                let mut slots: Vec<(Item, bool, f64)> = Vec::new();
                if let Some(i) = marked {
                    min_level = min_level.max((0.4 * self.ilvl as f64).ceil() as u32);
                    slots.push((it.without(i), self.prefix(it.mods[i].kind), 1.0));
                } else if !self.room(it, true) && !self.room(it, false) {
                    let ids = self.removable(it, *side);
                    slots.extend(ids.iter().map(|&i| {
                        (
                            it.without(i),
                            self.prefix(it.mods[i].kind),
                            1.0 / ids.len() as f64,
                        )
                    }));
                } else {
                    let f = LevelFilter::min(min_level, true);
                    let open = [true, false]
                        .into_iter()
                        .filter(|&p| self.room(it, p) && side.is_none_or(|s| is(s, p)));
                    let w: Vec<(bool, f64)> = open
                        .map(|p| (p, self.draws(it, p, f).iter().map(|x| x.2).sum()))
                        .collect();
                    let total: f64 = w.iter().map(|x| x.1).sum();
                    slots.extend(w.into_iter().map(|(p, w)| (it.clone(), p, w / total)));
                }
                if lich.is_some()
                    && slots
                        .iter()
                        .any(|s| self.exclusives(&s.0, s.1, *lich).is_empty())
                {
                    return None;
                }
                let f = LevelFilter::min(min_level, true);
                slots
                    .into_iter()
                    .flat_map(|(x, s, p)| {
                        self.reveal_onto(&x, s, f, *echoes, *lich)
                            .into_iter()
                            .map(move |(y, q)| (y, p * q))
                    })
                    .collect()
            }
            Op::PerfectEssence {
                group,
                or: Some(other),
                level,
                side: None,
            } => {
                // One of two mods, whichever fits.
                if self.has_family(it, *group) || self.has_family(it, *other) || crafted >= 1 {
                    return None;
                }
                let mut d = Vec::new();
                for (x, p) in Self::uniform(it, &self.removable(it, None)) {
                    let free =
                        |g: &&usize| self.room(&x, self.pool.groups[**g].side == Side::Prefix);
                    let fits: Vec<usize> =
                        [group, other].into_iter().filter(free).copied().collect();
                    for &g in &fits {
                        let tiers = &self.pool.groups[g].tiers;
                        let new = Mod {
                            crafted: true,
                            fractured: self.pool.groups[g].more_affixes != [0, 0],
                            ..plain(g, tiers.iter().position(|t| t.level == *level).unwrap())
                        };
                        d.push((x.with(new), p / fits.len() as f64));
                    }
                }
                d
            }
            Op::PerfectEssence {
                group, level, side, ..
            } => {
                let g = &self.pool.groups[*group];
                let own = g.side == Side::Prefix;
                let fractured = g.max_quality > 0;
                if self.has_family(it, *group)
                    || crafted >= 1 + usize::from(it.rune)
                    || fractured && !forgemarks.is_empty()
                {
                    return None;
                }
                let mut ids = self.removable(it, *side);
                if !self.room(it, own) {
                    ids.retain(|&i| self.prefix(it.mods[i].kind) == own);
                }
                let t = g.tiers.iter().position(|t| t.level == *level).unwrap();
                let new = Mod {
                    crafted: true,
                    fractured,
                    ..plain(*group, t)
                };
                Self::uniform(it, &ids)
                    .into_iter()
                    .map(|(x, p)| (x.with(new), p))
                    .collect()
            }
            Op::CraftedRune => {
                // Socketing it early changes nothing, so the modeler only offers it at the limit.
                if it.rune || crafted == 0 {
                    return None;
                }
                vec![(
                    Item {
                        rune: true,
                        ..it.clone()
                    },
                    1.0,
                )]
            }
            Op::Forgemark { on, min_level } => {
                if it.mods.iter().any(|m| m.fractured) {
                    return None;
                }
                let target = |k: Kind| self.is_target(k);
                let i = it.mods.iter().position(|m| match on {
                    Markable::LowTier(g) => {
                        matches!(m.kind, Kind::Regular(x, _) if x == *g)
                            && target(m.kind)
                            && !self.good_target(m.kind)
                    }
                    Markable::Desecrated => {
                        (m.desecrated || matches!(m.kind, Kind::Mark(_))) && !target(m.kind)
                    }
                    // The Mark is the other kind, and with the rune the modeler does not know.
                    Markable::Crafted => {
                        m.crafted && !it.rune && !matches!(m.kind, Kind::Mark(_)) && !target(m.kind)
                    }
                })?;
                let mark = Mod {
                    kind: Kind::Forgemark(self.prefix(it.mods[i].kind), *min_level),
                    fractured: false,
                    desecrated: false,
                    crafted: false,
                };
                vec![(it.without(i).with(mark), 1.0)]
            }
            Op::Reforge {
                prefix,
                suffix,
                bloodmark,
            } => {
                let blood = usize::from(!bloodmark.is_empty());
                if it.mods.iter().any(|m| m.fractured)
                    || prefix.count as usize + suffix.count as usize + blood + forgemarks.len() == 0
                {
                    return None;
                }
                let mut d = vec![(it.clone(), 1.0)];
                for (p, count) in [
                    (true, prefix.count as usize),
                    (false, suffix.count as usize + blood),
                ] {
                    d = d
                        .into_iter()
                        .flat_map(|(x, q)| {
                            self.unmark(&x, p, count)
                                .into_iter()
                                .map(move |(y, r)| (y, q * r))
                        })
                        .collect();
                }
                // All marks get revealed, those of before first.
                for (x, _) in &mut d {
                    x.mods.retain(|m| !matches!(m.kind, Kind::Forgemark(..)));
                }
                if blood > 0 {
                    // One of the mods whose family is not on the item, all equally likely.
                    let mut next = Vec::new();
                    for (x, q) in d {
                        let free: Vec<usize> = (bloodmark.iter().copied())
                            .filter(|&g| !self.has_family(&x, g))
                            .collect();
                        if free.is_empty() {
                            return None;
                        }
                        next.extend(free.iter().map(|&g| {
                            let new = Mod {
                                fractured: true,
                                ..plain(g, 0)
                            };
                            (x.with(new), q / free.len() as f64)
                        }));
                    }
                    d = next;
                }
                for (p, marks) in [(true, prefix), (false, suffix)] {
                    let mut levels: Vec<u32> = forgemarks
                        .iter()
                        .filter(|x| x.0 == p)
                        .map(|x| x.1)
                        .collect();
                    levels.sort();
                    levels.extend((0..marks.count).map(|_| marks.min_level));
                    for min_level in levels {
                        let mut next = Vec::new();
                        for (x, q) in d {
                            let c = self.draws(&x, p, LevelFilter::min(min_level, false));
                            if c.is_empty() {
                                return None;
                            }
                            let total: f64 = c.iter().map(|y| y.2).sum();
                            next.extend(c.into_iter().map(|(g, t, w)| {
                                (
                                    x.with(Mod {
                                        fractured: true,
                                        ..plain(g, t)
                                    }),
                                    q * w / total,
                                )
                            }));
                        }
                        d = next;
                    }
                }
                d
            }
            Op::PoolRune | Op::SuffixRune => {
                let bit = if matches!(op, Op::PoolRune) { 1 } else { 2 };
                if it.runes & bit != 0 || bit == 2 && !self.suffix_rune {
                    return None;
                }
                let runes = it.runes | bit;
                vec![(
                    Item {
                        runes,
                        ..it.clone()
                    },
                    1.0,
                )]
            }
            Op::Flux { conversions, .. } => {
                // One of the other resistances, at random, unless the new one is there already.
                if self.has_family(it, conversions[0].to) {
                    return None;
                }
                let mut d = Vec::new();
                for (i, m) in it.mods.iter().enumerate().filter(|x| !x.1.fractured) {
                    let Kind::Regular(g, t) = m.kind else {
                        continue;
                    };
                    if let Some(c) = conversions.iter().find(|c| c.from == g) {
                        let kind = Kind::Regular(c.to, c.tiers[t]);
                        d.push(it.without(i).with(Mod { kind, ..*m }));
                    }
                }
                let n = d.len() as f64;
                d.into_iter().map(|x| (x, 1.0 / n)).collect()
            }
            Op::Restart | Op::Lock | Op::ClearForesight => unreachable!(),
            #[allow(unreachable_patterns)]
            other => {
                panic!("the oracle has no rules for {other:?} yet: add them from 03_systems.md")
            }
        };
        if d.is_empty() { None } else { Some(d) }
    }

    /// The modeler's projected state of a concrete item (§1).
    pub fn project(&self, m: &Model, it: &Item) -> State {
        let mut s = m.start();
        s.rarity = it.rarity;
        // One fractured mod goes to `frac`, several (only possible by reforging) to `locked`.
        let several = it.mods.iter().filter(|x| x.fractured).count() > 1;
        if several {
            s.locked = vec![0; self.targets.len() + m.classes.len()].into();
        }
        for x in &it.mods {
            if let Kind::Forgemark(p, min) = x.kind {
                let grade = [0, 35, 50].iter().position(|&l| l == min).unwrap();
                let side = if p { Side::Prefix } else { Side::Suffix };
                assert!(s.add_mark(side, grade));
                continue;
            }
            let Kind::Regular(g, _) = x.kind else {
                s.abyss = m.encode_abyss(match x.kind {
                    Kind::Exclusive(p, None) => {
                        Abyss::Exclusive(if p { Side::Prefix } else { Side::Suffix })
                    }
                    Kind::Exclusive(p, Some(g)) => {
                        let k = m
                            .clashes
                            .iter()
                            .position(|c| {
                                c.groups[0] == g.0
                                    && *c.groups.last().unwrap() == g.1
                                    && is(c.side, p)
                            })
                            .unwrap();
                        Abyss::ExclusiveFamily(m.clashes[k].side, k)
                    }
                    Kind::Mark(p) => Abyss::Mark(if p { Side::Prefix } else { Side::Suffix }),
                    Kind::Regular(..) | Kind::Forgemark(..) => unreachable!(),
                });
                continue;
            };
            let bucket = m
                .options
                .level_cuts
                .iter()
                .filter(|&&c| c <= self.level(x.kind))
                .count();
            if let Some(i) = self.targets.iter().position(|t| t.0 == g) {
                s.tgt[i] = if self.good_target(x.kind) { GOOD } else { BAD };
                s.tgt_lvl[i] = m.target_bucket(i, self.level(x.kind)).max(bucket) as u8;
                if x.crafted {
                    s.crafted = 1 + i as u8;
                }
                if x.fractured && several {
                    s.locked[i] = 1;
                } else if x.fractured {
                    s.frac = m.encode_fractured(Fractured::Target(i));
                }
                if x.desecrated {
                    s.abyss = m.encode_abyss(Abyss::Target(i));
                }
            } else {
                let c = m
                    .classes
                    .iter()
                    .position(|c| c.groups().any(|x| x == g))
                    .unwrap();
                s.junk[c] += 1;
                if x.crafted {
                    s.crafted = (1 + self.targets.len() + c) as u8;
                }
                if x.fractured && several {
                    s.locked[self.targets.len() + c] += 1;
                } else if x.fractured {
                    s.frac = m.encode_fractured(Fractured::Class(c));
                } else if x.desecrated {
                    s.abyss = m.encode_abyss(Abyss::Class(c));
                } else {
                    let off = if self.prefix(x.kind) {
                        0
                    } else {
                        m.options.level_cuts.len() + 1
                    };
                    s.hist[off + bucket] += 1;
                }
            }
        }
        if it.rune {
            s.crafted = TWO_CRAFTED;
        }
        s.runes = it.runes;
        s
    }

    /// Every item the rules allow: all mod sets, each with every possible fractured mod and
    /// desecrated mod or Mark, and with every mod that can come from an essence as the crafted one
    /// (with and without the rune).
    pub fn all_items(&self) -> Vec<Item> {
        let mut sets: Vec<Vec<Mod>> = vec![vec![]];
        for (g, group) in self.pool.groups.iter().enumerate() {
            let mut more = Vec::new();
            for s in &sets {
                let prefix = is(group.side, true);
                let used = s.iter().filter(|m| self.prefix(m.kind) == prefix);
                let full = used.count() >= self.cap(Rarity::Rare, prefix);
                for t in 0..group.tiers.len() {
                    if !full && group.tiers[t].level <= self.ilvl {
                        let mut n = s.clone();
                        n.push(plain(g, t));
                        more.push(n);
                    }
                }
            }
            sets.extend(more);
        }
        let mut out = vec![Item {
            rarity: Rarity::Normal,
            mods: vec![],
            rune: false,
            runes: 0,
        }];
        for s in sets {
            let base = Item {
                rarity: Rarity::Rare,
                mods: vec![],
                rune: false,
                runes: 0,
            };
            let base = s.iter().fold(base, |b, &m| b.with(m));
            let fits = |p| self.on_side(&base, p) <= self.cap(Rarity::Magic, p);
            if !s.is_empty() && fits(true) && fits(false) {
                out.push(Item {
                    rarity: Rarity::Magic,
                    mods: base.mods.clone(),
                    rune: false,
                    runes: 0,
                });
            }
            // Abyss slot: nothing, a desecrated good target, a desecration-only mod, the Mark.
            let mut v = vec![base.clone()];
            for i in 0..base.mods.len() {
                if self.good_target(base.mods[i].kind) {
                    v.push(base.without(i).with(Mod {
                        desecrated: true,
                        ..base.mods[i]
                    }));
                }
            }
            for p in [true, false] {
                if self.room(&base, p) {
                    let mut kinds = self.exclusives(&base, p, None);
                    kinds.sort();
                    kinds.dedup();
                    v.extend(kinds.into_iter().map(|g| {
                        base.with(Mod {
                            kind: Kind::Exclusive(p, g),
                            fractured: false,
                            desecrated: true,
                            crafted: false,
                        })
                    }));
                    v.push(base.with(Mod {
                        kind: Kind::Mark(p),
                        fractured: false,
                        desecrated: false,
                        crafted: true,
                    }));
                }
            }
            // Essences exist for targets and for junk with a class of its own (see `all_ops`).
            let from_essence = |k: Kind| match k {
                Kind::Regular(g, _) => {
                    self.targets.iter().any(|t| t.0 == g)
                        || self.classes.iter().any(|c| c[..] == [g])
                }
                _ => false,
            };
            let mut c = Vec::new();
            for x in &v {
                if x.mods.iter().any(|m| m.crafted) {
                    continue;
                }
                for i in (0..x.mods.len())
                    .filter(|&i| !x.mods[i].desecrated && from_essence(x.mods[i].kind))
                {
                    c.push(x.without(i).with(Mod {
                        crafted: true,
                        ..x.mods[i]
                    }));
                }
            }
            v.extend(c);
            let rune: Vec<Item> = v
                .iter()
                .filter(|x| x.mods.iter().any(|m| m.crafted))
                .map(|x| Item {
                    rune: true,
                    ..x.clone()
                })
                .collect();
            v.extend(rune);
            for x in v {
                for i in 0..x.mods.len() {
                    if !x.mods[i].desecrated && !matches!(x.mods[i].kind, Kind::Mark(_)) {
                        out.push(x.without(i).with(Mod {
                            fractured: true,
                            ..x.mods[i]
                        }));
                    }
                }
                out.push(x);
            }
        }
        out
    }
}
