//! Items worth buying instead of a new base.

use super::{Bench, Item, ItemMod, ItemRarity, Kind};
use crate::data::{Side, Source};
use crate::model::State;
use crate::problem::Line;
use crate::tr;

/// A Magic item to buy instead of starting from a Normal base. See `Bench::magic_starts`.
#[derive(Clone, Debug)]
pub struct MagicStart {
    /// The wanted mods it has. "or" joins equally good ones.
    pub mods: Vec<String>,
    /// Highest price at which it is worth buying, without any other mod.
    pub price: f64,
    /// The same with one unwanted mod, for items with one wanted mod.
    pub price_with_unwanted: Option<f64>,
    /// The item without any other mod, at the lowest good tiers.
    pub item: Item,
    /// For each of its mods, the equally good ones.
    pub alternatives: Vec<Vec<Kind>>,
}

/// What a Rare item with one fractured, wanted mod is worth. See `Bench::fractured_starts`.
#[derive(Clone, Debug)]
pub struct FracturedStart {
    /// The fractured mod. "or" joins equally good ones.
    pub fractured: String,
    /// Without other mods, then with 3 unwanted ones, then with all affix slots taken.
    pub offers: Vec<Offer>,
    /// The item without other mods, at the lowest good tier.
    pub item: Item,
    /// The equally good mods.
    pub alternatives: Vec<Kind>,
}

#[derive(Clone, Debug)]
pub struct Offer {
    /// Number of unwanted mods.
    pub unwanted: usize,
    /// Highest price at which it is worth buying. For unwanted mods, with the worst split into
    /// prefixes and suffixes.
    pub price: f64,
    /// What the best plan does first with that item: index into the recipes.
    pub action: usize,
}

/// A wanted mod of an item to buy: names, target, the lowest good tier, its line, and the kinds of
/// mod that belong to the names.
type Startable<'a> = (Vec<String>, usize, ItemMod, &'a Line, Vec<Kind>);

impl Bench {
    /// Every Magic item with only wanted mods, as many as it has room for, and the price below which buying it
    /// beats starting from the usual base. Most valuable first.
    ///
    /// That price is the cost of starting over minus the cost to finish the Magic item. It is
    /// exact: at this price both starts cost the same, so having the offer changes no other choice.
    pub fn magic_starts(&self) -> Vec<MagicStart> {
        if self.start_rarity() == ItemRarity::Rare {
            return Vec::new();
        }
        let m = &self.model;
        let fresh = self.solution.from_new_base();
        let wanted = self.startable(|s| s == Source::Normal);
        // Every combination that fits on a Magic item, built up one mod at a time.
        let mut combinations: Vec<Vec<usize>> = vec![vec![]];
        for (i, new) in wanted.iter().enumerate() {
            let mut more = Vec::new();
            for c in &combinations {
                let clash = c.iter().any(|&k| {
                    let groups = self.group_data(wanted[k].2.kind);
                    let group = groups.zip(self.group_data(new.2.kind));
                    group.is_some_and(|(x, y)| x.shares_family(&y.families))
                });
                // Of alternatives for the same place only `count` are of use.
                let same_line = c.iter().filter(|&&k| std::ptr::eq(wanted[k].3, new.3));
                let side = self.side(new.2.kind);
                let same_side = c.iter().filter(|&&k| self.side(wanted[k].2.kind) == side);
                if !clash
                    && same_line.count() < new.3.count
                    && same_side.count() < self.capacity(ItemRarity::Magic, side, 0, &[])
                {
                    more.push([&c[..], &[i]].concat());
                }
            }
            combinations.extend(more);
        }
        let mut out = Vec::new();
        for c in combinations.iter().filter(|c| !c.is_empty()) {
            let item = Item {
                rarity: ItemRarity::Magic,
                mods: c.iter().map(|&k| wanted[k].2).collect(),
                ..Item::base()
            };
            let Some(cost) = self.known_cost(&self.state(&item)) else {
                continue;
            };
            let spoiled = match c[..] {
                [k] => m.magic_with_unwanted(wanted[k].1),
                _ => None,
            };
            let spoiled = spoiled.and_then(|dist| {
                let costs = dist.iter().map(|(s, p)| Some(p * self.known_cost(s)?));
                costs.sum::<Option<f64>>()
            });
            out.push(MagicStart {
                mods: c
                    .iter()
                    .map(|&k| wanted[k].0.join(tr!("common.or")))
                    .collect(),
                price: fresh - cost,
                price_with_unwanted: spoiled.map(|cost| fresh - cost),
                item,
                alternatives: c.iter().map(|&k| wanted[k].4.clone()).collect(),
            });
        }
        out.sort_by(|a, b| b.price.total_cmp(&a.price));
        out
    }

    /// The wanted mods from these sources, prefixes first. Interchangeable ones share a row.
    fn startable(&self, sources: impl Fn(Source) -> bool) -> Vec<Startable<'_>> {
        let m = &self.model;
        let mut wanted: Vec<Startable> = Vec::new();
        let lines = self.solution.header.problem.lines.iter();
        for (line, w) in lines.flat_map(|l| l.mods.iter().map(move |w| (l, w))) {
            let Ok(group) = self.class.pool.group_index(&w.group) else {
                continue;
            };
            let g = &self.class.pool.groups[group];
            let tier = g.tiers.iter().position(|t| t.level >= w.min_level);
            let (true, Some(tier), Some(target)) =
                (sources(g.source), tier, m.target_of_group(group))
            else {
                continue;
            };
            let n = g.tiers.len() - tier;
            let mut name = m.targets[target].label.clone();
            if !self.class.is_jewel() {
                name += &format!(" T{n}{}", if n > 1 { "+" } else { "" });
            }
            let twins = m.twins(target).unwrap_or_default();
            let kind = Kind::Regular { group, tier };
            match wanted.iter_mut().find(|x| twins.contains(&x.1)) {
                Some(x) => {
                    x.0.push(name);
                    x.4.push(kind);
                }
                None => {
                    let names = vec![name];
                    wanted.push((names, target, ItemMod::new(kind), line, vec![kind]));
                }
            }
        }
        wanted.sort_by_key(|x| self.side(x.2.kind) == Side::Suffix);
        wanted
    }

    /// For every wanted mod, what a Rare item is worth on which it is fractured: the price below
    /// which buying it beats starting from a base of your own. Most valuable first.
    ///
    /// The price is computed as in `magic_starts`. The cost to finish the item contains whatever the
    /// best plan does about its unwanted mods, so nothing has to be assumed about cleaning it.
    pub fn fractured_starts(&self) -> Vec<FracturedStart> {
        let m = &self.model;
        let fresh = self.solution.from_new_base();
        let room: usize = m.options.max_affixes.iter().sum();
        // A Fracturing Orb needs 4 mods, so an item has 3 others unless somebody removed them.
        let mut unwanted = vec![0, 3, room - 1];
        unwanted.dedup();
        let mut out = Vec::new();
        for x in self.startable(|s| matches!(s, Source::Normal | Source::Bloodforged)) {
            let offer = |&n: &usize| {
                // Whatever sides the unwanted mods are on, the item is worth at least this.
                let mut worst: Option<(f64, State)> = None;
                for prefixes in 0..=n {
                    let Some(d) = m.fractured_start(x.1, [prefixes, n - prefixes]) else {
                        continue;
                    };
                    let mut cost = 0.0;
                    for (s, p) in &d {
                        cost += p * self.known_cost(s)?;
                    }
                    if worst.as_ref().is_none_or(|w| cost > w.0) {
                        let likely = d.into_iter().max_by(|a, b| a.1.total_cmp(&b.1))?;
                        worst = Some((cost, likely.0));
                    }
                }
                let (cost, state) = worst?;
                let action = self.find(&state)?.1?; // none if it is already finished
                let action = self.rename(action, |g| {
                    m.target_of_group(g).is_some_and(|i| state.tgt[i] == 0)
                });
                Some(Offer {
                    unwanted: n,
                    price: fresh - cost,
                    action,
                })
            };
            let offers: Option<Vec<Offer>> = unwanted.iter().map(offer).collect();
            if let Some(offers) = offers {
                out.push(FracturedStart {
                    fractured: x.0.join(tr!("common.or")),
                    offers,
                    item: Item {
                        rarity: ItemRarity::Rare,
                        mods: vec![ItemMod {
                            fractured: true,
                            ..x.2
                        }],
                        ..Item::base()
                    },
                    alternatives: x.4,
                });
            }
        }
        out.sort_by(|a, b| b.offers[0].price.total_cmp(&a.offers[0].price));
        out
    }
}
