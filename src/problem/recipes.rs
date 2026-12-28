//! The actions the solver may use, with their prices.

use super::{
    ALDUR_RUNES, Bloodvial, Detail, FLUXES, GameData, ItemClass, Problem, SUFFIX_RUNE_ITEM, Tuning,
    catalyst_count, group_label, sockets,
};
use crate::data::{Prices, Side, Source, Tier};
use crate::model::{Action, Catalyst, LevelFilter, MARK_GRADES, Markable, Marks, Op, Rarity};

/// No omen for a side, or one for prefixes or suffixes.
const SIDES: [Option<Side>; 3] = [None, Some(Side::Prefix), Some(Side::Suffix)];

/// The omen for a side, or nothing.
fn omen(side: Option<Side>, kind: &str) -> Vec<String> {
    let name = |s| match s {
        Side::Prefix => format!("Omen of Sinistral {kind}"),
        Side::Suffix => format!("Omen of Dextral {kind}"),
    };
    side.map(name).into_iter().collect()
}

/// A list of one item.
fn one(name: &str) -> Vec<String> {
    vec![name.to_string()]
}

impl Problem {
    /// All actions the solver may use.
    pub fn recipes(&self, data: &GameData) -> Result<Vec<Recipe>, String> {
        self.recipes_with(data, &self.tuning(data.class(&self.class)?))
    }

    pub fn recipes_with(&self, data: &GameData, tuning: &Tuning) -> Result<Vec<Recipe>, String> {
        let class = data.class(&self.class)?;
        let mut r = Recipes {
            prices: &data.prices,
            list: Vec::new(),
        };
        self.add_basics(&mut r, data, class)?;
        if self.methods.fracturing {
            r.add("Fracturing Orb".into(), Op::Fracture, one("Fracturing Orb"))?;
        }
        // Different crafted mods an item could get; the Abyssal Mark is one, too.
        let mut crafted = usize::from(self.methods.desecration);
        let two_needed =
            self.methods.essences && self.methods.rune && !self.can_exist(class, 1, 1, 1)?;
        if self.methods.essences {
            crafted += self.add_essence_recipes(&mut r, data, class, tuning)?;
        }
        self.add_fluxes(&mut r, data, class)?;
        let free = self.add_runes(&mut r, class)?;
        // The model of the rune is only exact for up to two different crafted mods. If the target
        // needs two, `essences` keeps only those, and there is no room for the Mark.
        if self.methods.rune && (crafted == 2 && free > 0 || two_needed) {
            r.add(
                "Astrid's Creativity".into(),
                Op::CraftedRune,
                one("Astrid's Creativity"),
            )?;
        }
        if self.methods.desecration {
            self.add_desecration(&mut r, data, class, !two_needed)?;
        }
        if self.methods.forgemarks {
            self.add_forgemarks(&mut r, class)?;
        }
        // Bloodmarks are offered whenever a bloodforged mod is wanted, alone or with Forgemarks.
        let vials = self.bloodvials(class).into_iter();
        let vials: Vec<_> = vials.filter(|v| data.prices.get(&v.name).is_ok()).collect();
        if self.methods.forgemarks || !vials.is_empty() {
            self.add_reforges(&mut r, class, vials)?;
        }
        if self.methods.lock {
            r.add(LOCK.into(), Op::Lock, one(LOCK))?;
            r.add(
                "Divine Orb to clear the foresight".into(),
                Op::ClearForesight,
                one(CLEAR_FORESIGHT),
            )?;
        }
        Ok(r.list)
    }

    /// The orbs that are always there, and the base.
    fn add_basics(
        &self,
        r: &mut Recipes,
        data: &GameData,
        class: &ItemClass,
    ) -> Result<(), String> {
        let start = self.start_rarity(class)?;
        let catalysts = self.catalyst_uses(data, class)?;
        for (pre, t_lvl, r_lvl) in [("", 0, 0), ("Greater ", 44, 35), ("Perfect ", 70, 50)] {
            if class.is_jewel() && r_lvl > 0 {
                continue; // usable, but no better: all of its mods have level 1
            }
            if start == Rarity::Normal {
                r.add(
                    format!("{pre}Transmute"),
                    Op::Transmute(LevelFilter::min(t_lvl, false)),
                    one(&format!("{pre}Orb of Transmutation")),
                )?;
            }
            if start != Rarity::Rare {
                r.add(
                    format!("{pre}Augment"),
                    Op::Augment(LevelFilter::min(t_lvl, false)),
                    one(&format!("{pre}Orb of Augmentation")),
                )?;
                r.add(
                    format!("{pre}Regal"),
                    Op::Regal(LevelFilter::min(r_lvl, false)),
                    one(&format!("{pre}Regal Orb")),
                )?;
            }
            self.add_exalts(r, pre, r_lvl, &catalysts)?;
        }
        // Without a Normal base, the Normal state stands for the next item, which a Restart has
        // already paid for.
        if start == Rarity::Magic {
            r.add(BUY_MAGIC.into(), Op::Transmute(LevelFilter::NONE), vec![])?;
        }
        if start == Rarity::Rare {
            r.add(BUY_RARE.into(), Op::Alchemy, vec![])?;
        } else {
            r.add("Alchemy".into(), Op::Alchemy, one("Orb of Alchemy"))?;
        }
        r.list.push(Recipe {
            action: Action {
                name: "Restart".into(),
                op: Op::Restart,
                cost: self.base_price,
            },
            items: vec![Consumed {
                item: base_item(start).into(),
                count: 1,
                price: self.base_price,
            }],
        });
        for side in SIDES {
            r.add_omens(
                "Annul",
                Op::Annul {
                    side,
                    desecrated_only: false,
                },
                one("Orb of Annulment"),
                omen(side, "Annulment"),
            )?;
        }
        Ok(())
    }

    /// Exalted and Chaos Orbs of one grade, with all omens and catalysts.
    fn add_exalts(
        &self,
        r: &mut Recipes,
        pre: &str,
        r_lvl: u32,
        catalysts: &[(String, Catalyst)],
    ) -> Result<(), String> {
        for side in SIDES {
            let ex = format!("{pre}Exalted Orb");
            let o = omen(side, "Exaltation");
            for catalyst in std::iter::once(None).chain((0..catalysts.len()).map(Some)) {
                // The omen uses up all quality, so each time costs a full set of catalysts.
                let name = catalyst.map_or("Exalt".into(), |c| {
                    format!("Exalt + {}% {}", catalysts[c].1.quality, catalysts[c].0)
                });
                let quality = catalyst.map_or(vec![], |c| {
                    // 1% each.
                    vec![catalysts[c].0.clone(); catalyst_count(catalysts[c].1.quality)]
                });
                let o = [
                    catalyst.map_or(vec![], |_| one("Omen of Catalysing Exaltation")),
                    o.clone(),
                ]
                .concat();
                for count in [1, 2] {
                    let greater = if count == 2 {
                        one("Omen of Greater Exaltation")
                    } else {
                        vec![]
                    };
                    r.add_omens(
                        &format!("{pre}{name}"),
                        Op::Exalt {
                            filter: LevelFilter::min(r_lvl, false).with_catalyst(catalyst),
                            side,
                            count: count as u8,
                        },
                        [vec![ex.clone()], quality.clone()].concat(),
                        [greater, o.clone()].concat(),
                    )?;
                }
            }
            r.add_omens(
                &format!("{pre}Chaos"),
                Op::Chaos {
                    filter: LevelFilter::min(r_lvl, false),
                    side,
                    whittle: false,
                },
                one(&format!("{pre}Chaos Orb")),
                omen(side, "Erasure"),
            )?;
        }
        Ok(())
    }

    /// Essences and alloys. Returns the number of different crafted mods an item could get from them.
    fn add_essence_recipes(
        &self,
        r: &mut Recipes,
        data: &GameData,
        class: &ItemClass,
        tuning: &Tuning,
    ) -> Result<usize, String> {
        let chosen = self.essences(data, tuning)?;
        let mut crafted = self.crafted_sources(class, &chosen)?;
        let breach = self.breach(data, class)?.cloned();
        crafted += usize::from(breach.is_some());
        let contempt = self.contempt(class)?.cloned();
        let mut done: Vec<String> = Vec::new();
        for e in chosen.into_iter().chain(breach).chain(contempt) {
            let level = class.pool.groups[e.group].tiers[e.tier].level;
            let or = class.other_mod(&e).map(|x| x.group);
            if done.contains(&e.currency) {
                continue; // both of its mods are wanted
            }
            if or.is_some() {
                done.push(e.currency.clone());
            }
            if e.perfect {
                // The omens only name alloys and essences.
                for &side in &SIDES[..if class.is_jewel() { 1 } else { 3 }] {
                    r.add_omens(
                        &e.currency,
                        Op::PerfectEssence {
                            group: e.group,
                            or,
                            level,
                            side,
                        },
                        one(&e.currency),
                        omen(side, "Crystallisation"),
                    )?;
                }
            } else {
                r.add(
                    e.currency.clone(),
                    Op::Essence {
                        group: e.group,
                        level,
                    },
                    one(&e.currency),
                )?;
            }
        }
        Ok(crafted)
    }

    fn add_fluxes(
        &self,
        r: &mut Recipes,
        data: &GameData,
        class: &ItemClass,
    ) -> Result<(), String> {
        let fluxes = self.fluxes(data, class)?;
        let helpers = self.flux_helpers(class, &fluxes);
        for (flux, conversions) in fluxes {
            // It could transform one of these instead.
            let e = FLUXES.iter().position(|f| f.0 == flux).unwrap_or_default();
            let mut not_with = Vec::new();
            for w in self.lines.iter().flat_map(|l| &l.mods).chain(&helpers) {
                let g = class.pool.group_index(&w.group)?;
                if class.changed_by[g][e] && !conversions.iter().any(|c| c.from == g) {
                    not_with.push(g);
                }
            }
            let op = Op::Flux {
                conversions,
                not_with,
            };
            r.add(flux.into(), op, one(flux))?;
        }
        Ok(())
    }

    /// Runes that add mods or room for them. Returns the number of sockets that stay free.
    fn add_runes(&self, r: &mut Recipes, class: &ItemClass) -> Result<usize, String> {
        let mut free = sockets(&class.category, &class.id);
        for i in self.pool_runes(class) {
            let rune = &class.pool_runes[i];
            r.add(rune.clone(), Op::PoolRune, one(rune))?;
            free = free.saturating_sub(1);
        }
        if self.suffix_rune(class)? {
            r.add(
                SUFFIX_RUNE_ITEM.into(),
                Op::SuffixRune,
                one(SUFFIX_RUNE_ITEM),
            )?;
            free = free.saturating_sub(1);
        }
        if let Some(e) = self.aldur(class)? {
            r.add(ALDUR_RUNES[e].into(), Op::AldurRune, one(ALDUR_RUNES[e]))?;
            free = free.saturating_sub(1);
        }
        Ok(free)
    }

    /// Bones, and the Essence of the Abyss unless there is no room for its Mark.
    fn add_desecration(
        &self,
        r: &mut Recipes,
        data: &GameData,
        class: &ItemClass,
        mark: bool,
    ) -> Result<(), String> {
        r.add_omens(
            "Annul",
            Op::Annul {
                side: None,
                desecrated_only: true,
            },
            one("Orb of Annulment"),
            one("Omen of Light"),
        )?;
        let liches = self.lich_omens(class, &data.prices)?;
        for side in SIDES {
            if mark && !class.is_jewel() {
                r.add_omens(
                    "Essence of the Abyss",
                    Op::EssenceOfAbyss { side },
                    one("Essence of the Abyss"),
                    omen(side, "Crystallisation"),
                )?;
            }
            for (bone, min_level) in class.bones.iter().zip([0, 40]) {
                for echoes in [false, true] {
                    for lich in std::iter::once(None).chain(liches.iter().copied().map(Some)) {
                        let mut omens = omen(side, "Necromancy");
                        omens.extend(echoes.then(|| "Omen of Abyssal Echoes".to_string()));
                        omens.extend(lich.map(|l| LICH_OMENS[l].to_string()));
                        r.add_omens(
                            bone,
                            Op::Desecrate {
                                min_level,
                                side,
                                echoes,
                                lich,
                            },
                            one(bone),
                            omens,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Forgemarks that are put on the item and wait there.
    fn add_forgemarks(&self, r: &mut Recipes, class: &ItemClass) -> Result<(), String> {
        // Forgemarks that wait for the reforge only help if the mod that gets one is in the way.
        let mut marked: Vec<(String, Markable)> = Vec::new();
        for w in self.lines.iter().flat_map(|l| &l.mods) {
            let group = class.pool.group_index(&w.group)?;
            let g = &class.pool.groups[group];
            let too_low = |t: &Tier| t.level < w.min_level && t.weight > 0.0;
            let on = Markable::LowTier(group);
            if g.source == Source::Normal
                && g.tiers.iter().any(too_low)
                && !marked.iter().any(|x| x.1 == on)
            {
                marked.push((format!("low tier {}", group_label(g)), on));
            }
        }
        if self.methods.desecration {
            marked.push(("the desecrated mod".into(), Markable::Desecrated));
        }
        if self.methods.essences {
            marked.push(("the crafted mod".into(), Markable::Crafted));
        }
        // The lowest grade is cheap enough to use often. The others never made a difference of more
        // than 0.1%, but up to twice as many states.
        let grades = match self.detail {
            Detail::Fast => 1,
            Detail::Fine => MARK_GRADES.len(),
        };
        for (item, min_level) in self.forgemarks(class).into_iter().take(grades) {
            for (what, on) in &marked {
                let (on, name) = (*on, format!("{item} on {what}"));
                r.add(name, Op::Forgemark { on, min_level }, one(item))?;
            }
        }
        let op = Op::Reforge {
            prefix: Marks::NONE,
            suffix: Marks::NONE,
            bloodmark: vec![],
        };
        r.add("Reforge (what is marked)".into(), op, vec![])?;
        Ok(())
    }

    /// The reforge with all useful numbers of Forgemarks, and with each Bloodvial or without.
    fn add_reforges(
        &self,
        r: &mut Recipes,
        class: &ItemClass,
        vials: Vec<&Bloodvial>,
    ) -> Result<(), String> {
        // One grade per side. A new mod is fractured, so it has to hit the target once the side
        // has no slot to spare; more than 3 such hits at once are hopeless.
        let mut needed = [0usize; 2];
        for l in &self.lines {
            needed[class.pool.groups[class.pool.group_index(&l.mods[0].group)?].side as usize] +=
                l.count;
        }
        let mut max = self.max_affixes(class)?;
        max[1] += usize::from(self.suffix_rune(class)?);
        let contempt = self.contempt(class)?.is_some();
        let mut marks = vec![(Marks::NONE, String::new())];
        for (item, min_level) in self.forgemarks(class) {
            if !self.methods.forgemarks {
                continue;
            }
            marks.extend(
                (1..=max[0].max(max[1]) as u8)
                    .map(|count| (Marks { count, min_level }, item.to_string())),
            );
        }
        // Slots that Potent Liquid Contempt can still add afterwards.
        let later = [0, 1].map(|i| usize::from(contempt && needed[i] > max[i]));
        for vial in std::iter::once(None).chain(vials.into_iter().map(Some)) {
            let blood = usize::from(vial.is_some());
            for (prefix, pi) in &marks {
                for (suffix, si) in &marks {
                    let (np, ns) = (prefix.count as usize, suffix.count as usize);
                    let hits = (np + needed[0]).saturating_sub(max[0] + later[0])
                        + (ns + blood + needed[1]).saturating_sub(max[1] + later[1]);
                    if np + ns + blood == 0 || np > max[0] || ns + blood > max[1] || hits > 3 {
                        continue;
                    }
                    let mut parts: Vec<String> = [(np, pi, "prefix"), (ns, si, "suffix")]
                        .iter()
                        .filter(|x| x.0 > 0)
                        .map(|x| format!("{} {} on {}", x.0, x.1, x.2))
                        .collect();
                    let mut items = [vec![pi.clone(); np], vec![si.clone(); ns]].concat();
                    if let Some(v) = vial {
                        parts.push(format!("{} on suffix", v.name));
                        items.push(v.name.clone());
                    }
                    r.add(
                        format!("Reforge ({})", parts.join(", ")),
                        Op::Reforge {
                            prefix: *prefix,
                            suffix: *suffix,
                            bloodmark: vial.map_or(vec![], |v| v.groups.clone()),
                        },
                        items,
                    )?;
                }
            }
        }
        Ok(())
    }
}

/// Name of the base in `Consumed::item`.
pub const BASE_ITEM: &str = "Normal base";

/// The same for a base that is only found as a Rare item.
pub const RARE_BASE_ITEM: &str = "Rare base";

/// The same for jewels, which are never Normal.
pub const MAGIC_BASE_ITEM: &str = "Magic base";

/// The first action with such a base: see which mods it has.
pub const BUY_RARE: &str = "Buy a Rare base";

pub const BUY_MAGIC: &str = "Buy a Magic base";

pub const LOCK: &str = "Hinekora's Lock";

/// Changes only the values of the mods, so it takes the foresight away at no other loss.
pub const CLEAR_FORESIGHT: &str = "Divine Orb";

/// Amanamu, Ulaman, Kurgal.
pub const LICH_OMENS: [&str; 3] = [
    "Omen of the Liege",
    "Omen of the Sovereign",
    "Omen of the Blackblooded",
];

/// An action with everything it consumes.
#[derive(Clone, Debug)]
pub struct Recipe {
    pub action: Action,
    pub items: Vec<Consumed>,
}

/// Name of a base that is found with this rarity in `Consumed::item`.
pub fn base_item(start: Rarity) -> &'static str {
    match start {
        Rarity::Normal => BASE_ITEM,
        Rarity::Magic => MAGIC_BASE_ITEM,
        Rarity::Rare => RARE_BASE_ITEM,
    }
}

impl Recipe {
    /// What the player pays now.
    pub fn price(&self) -> f64 {
        self.items
            .iter()
            .map(|i| i.price * f64::from(i.count))
            .sum()
    }
}

#[derive(Clone, Debug)]
pub struct Consumed {
    pub item: String,
    pub count: u32,
    /// Price of one, in Exalted Orbs.
    pub price: f64,
}

struct Recipes<'a> {
    prices: &'a Prices,
    list: Vec<Recipe>,
}

impl Recipes<'_> {
    fn add(&mut self, name: String, op: Op, consumed: Vec<String>) -> Result<(), String> {
        let mut items: Vec<Consumed> = Vec::new();
        for c in consumed {
            match items.iter_mut().find(|i| i.item == c) {
                Some(i) => i.count += 1,
                None => items.push(Consumed {
                    price: self.prices.get(&c)?,
                    item: c,
                    count: 1,
                }),
            }
        }
        let cost = items.iter().map(|i| i.price * f64::from(i.count)).sum();
        self.list.push(Recipe {
            action: Action { name, op, cost },
            items,
        });
        Ok(())
    }

    /// Name = currency + the omens without "Omen of (the)".
    fn add_omens(
        &mut self,
        name: &str,
        op: Op,
        currency: Vec<String>,
        omens: Vec<String>,
    ) -> Result<(), String> {
        let mut full = name.to_string();
        for o in &omens {
            let short = o.trim_start_matches("Omen of ").trim_start_matches("the ");
            full += if short == "Light" {
                " + Omen of Light".into()
            } else {
                format!(" + {short}")
            }
            .as_str();
        }
        self.add(full, op, [currency, omens].concat())
    }
}
