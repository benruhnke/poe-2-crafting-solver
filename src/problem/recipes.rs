//! The actions the solver may use, with their prices.

use super::{
    ALDUR_RUNES, Bloodvial, Detail, EssenceMod, FLUXES, GameData, ItemClass, Problem,
    SUFFIX_RUNE_ITEM, Tuning, Wanted, group_label, sockets,
};
use crate::data::{Group, Prices, Side, Source, Tier};
use crate::moddata::{BaseItem, CatalystInfo};
use crate::model::{
    Action, Catalyst, LevelFilter, MARK_GRADES, Markable, Marks, Op, QUALITY_CAP, Rarity,
};
use crate::tr;

/// Highest item level on which the normal Forgemark material (Crimson Iron, Scarlet Hide, Vermilion
/// Gold) can be used. The Greater and Perfect ones have no limit.
pub const FORGEMARK_MAX_ILVL: u32 = 64;

/// Maximum quality of ordinary base items, in percent.
pub const NORMAL_QUALITY: u32 = 20;

/// Catalysts needed for this much quality on a Rare item. Each adds a random 1 to 5%, depending on the
/// item level: about 16 for 20% at high item levels (Ben).
pub fn catalyst_count(quality: u32) -> usize {
    (quality * 4).div_ceil(5) as usize
}

/// Factor on the weights of the enhanced mods when an Omen of Catalysing Exaltation uses up this
/// much quality (20% or more). 5 at 20% and 7.5 at 40% are confirmed; the line through them for
/// other values is a guess.
pub fn catalyst_factor(quality: u32) -> f64 {
    5.0 + 0.125 * (f64::from(quality) - 20.0)
}

impl Problem {
    /// Bloodvials that can give a wanted mod.
    pub(super) fn bloodvials<'a>(&self, class: &'a ItemClass) -> Vec<&'a Bloodvial> {
        let wanted = |g: &usize| {
            let name = &class.pool.groups[*g].name;
            let mut mods = self.lines.iter().flat_map(|l| &l.mods);
            mods.any(|w| w.group == *name)
        };
        let vials = class.bloodvials.iter();
        vials.filter(|v| v.groups.iter().any(wanted)).collect()
    }

    /// The Forgemark material that works on this item level, with its minimum modifier level. The one
    /// for jewels has no known limit.
    pub fn forgemarks<'a>(&self, class: &'a ItemClass) -> Vec<(&'a str, u32)> {
        let all = class.forgemarks.iter().map(String::as_str).zip([0, 35, 50]);
        all.filter(|x| x.1 > 0 || class.is_jewel() || self.takes_normal_forgemarks())
            .collect()
    }

    /// Is the item level low enough for the normal Forgemark material?
    pub fn takes_normal_forgemarks(&self) -> bool {
        self.ilvl <= FORGEMARK_MAX_ILVL
    }

    /// Different crafted mods one item could get from these essences: at most one from those for
    /// Magic items, and one per family from the others.
    pub(super) fn crafted_sources(
        &self,
        class: &ItemClass,
        essences: &[EssenceMod],
    ) -> Result<usize, String> {
        let mut families: Vec<&Group> = Vec::new();
        for g in essences
            .iter()
            .filter(|e| e.perfect)
            .map(|e| &class.pool.groups[e.group])
        {
            if !families.iter().any(|f| f.shares_family(&g.families)) {
                families.push(g);
            }
        }
        Ok(usize::from(essences.iter().any(|e| !e.perfect)) + families.len())
    }

    /// The allowed essences that give a wanted mod at a good tier.
    pub(super) fn gives<'a>(
        &'a self,
        class: &'a ItemClass,
        w: &'a Wanted,
    ) -> impl Iterator<Item = &'a EssenceMod> {
        // Normal essences are only for Magic items.
        let magic = self.start_rarity(class).is_ok_and(|r| r != Rarity::Rare);
        class.essences.iter().filter(move |e| {
            let g = &class.pool.groups[e.group];
            self.methods.essences
                && g.name == w.group
                && g.tiers[e.tier].level >= w.min_level
                && (e.perfect || magic)
        })
    }

    /// The base item; `None` for any ordinary one.
    pub(super) fn base_item<'a>(
        &self,
        class: &'a ItemClass,
    ) -> Result<Option<&'a BaseItem>, String> {
        let Some(name) = &self.base else {
            return Ok(None);
        };
        let base = class.bases.iter().find(|b| b.name == *name);
        base.map(Some)
            .ok_or_else(|| tr!("error.unknown_base", class = class.name, name = name))
    }

    /// The Essence of the Breach, if it can help: it raises the maximum quality for the Omen of
    /// Catalysing Exaltation, but takes a prefix and the place of the crafted mod.
    pub(super) fn breach<'a>(
        &self,
        data: &GameData,
        class: &'a ItemClass,
    ) -> Result<Option<&'a EssenceMod>, String> {
        let raises = |e: &&EssenceMod| class.pool.groups[e.group].max_quality > 0;
        let Some(e) = class.essences.iter().find(raises) else {
            return Ok(None);
        };
        let g = &class.pool.groups[e.group];
        let mut needed = 0;
        for l in &self.lines {
            needed += match l.mods.first() {
                Some(w) if class.pool.groups[class.pool.group_index(&w.group)?].side == g.side => {
                    l.count
                }
                _ => 0,
            };
        }
        let wanted = self
            .lines
            .iter()
            .flat_map(|l| &l.mods)
            .any(|w| w.group == g.name);
        let useful = self.methods.essences
            && !self.catalysts(data, class).is_empty()
            && self.max_quality(class)? < QUALITY_CAP
            && !wanted
            && needed < self.max_affixes(class)?[g.side as usize]
            && self.can_exist(class, 1, 0, 1)?
            && data.prices.get(&e.currency).is_ok();
        Ok(useful.then_some(e))
    }

    /// Catalysts worth offering, each with the qualities worth reaching.
    pub(super) fn catalyst_uses(
        &self,
        data: &GameData,
        class: &ItemClass,
    ) -> Result<Vec<(String, Catalyst)>, String> {
        let base = self.max_quality(class)?;
        // Less than the maximum is cheaper. 40% has a known factor, too.
        let mut qualities = vec![NORMAL_QUALITY, 40, base];
        let target_raises = self.lines.iter().flat_map(|l| &l.mods).any(|w| {
            let mut groups = class.pool.groups.iter();
            groups.any(|g| g.name == w.group && g.max_quality > 0)
        });
        if target_raises || self.breach(data, class)?.is_some() {
            qualities.push((base + 20).min(QUALITY_CAP));
        }
        let top = qualities[3..].first().copied().unwrap_or(base);
        qualities.retain(|&q| q <= top);
        qualities.sort_unstable();
        qualities.dedup();
        let catalysts = self.catalysts(data, class);
        let all = catalysts.iter().flat_map(|c| {
            qualities.iter().map(|&quality| {
                let use_of = Catalyst {
                    tag: c.tag.clone(),
                    quality,
                    factor: catalyst_factor(quality),
                };
                (c.name.clone(), use_of)
            })
        });
        Ok(all.collect())
    }

    /// Catalysts worth offering: those that enhance a wanted mod. If several enhance the same ones,
    /// only the cheapest. The unwanted mods that they enhance differ, but that matters little, and
    /// each catalyst splits the unwanted mods further.
    pub fn catalysts<'a>(&self, data: &GameData, class: &'a ItemClass) -> Vec<&'a CatalystInfo> {
        if !self.methods.catalysts {
            return Vec::new();
        }
        let wanted = |g: &&Group| {
            let mut mods = self.lines.iter().flat_map(|l| &l.mods);
            g.source == Source::Normal && mods.any(|w| w.group == g.name)
        };
        let groups = class.pool.groups.iter().filter(wanted);
        let tiers: Vec<&Tier> = groups.flat_map(|g| &g.tiers).collect();
        let price = |c: &CatalystInfo| data.prices.get(&c.name).unwrap_or(f64::INFINITY);
        let mut out: Vec<(Vec<bool>, &CatalystInfo)> = Vec::new();
        for c in &class.catalysts {
            let enhanced: Vec<bool> = tiers.iter().map(|t| t.tags.contains(&c.tag)).collect();
            match out.iter_mut().find(|x| x.0 == enhanced) {
                _ if !enhanced.contains(&true) => {}
                Some(same) if price(c) < price(same.1) => same.1 = c,
                Some(_) => {}
                None => out.push((enhanced, c)),
            }
        }
        out.into_iter().map(|x| x.1).collect()
    }

    /// All actions the solver may use.
    pub fn recipes(&self, data: &GameData) -> Result<Vec<Recipe>, String> {
        self.recipes_with(data, &self.tuning(data.class(&self.class)?))
    }

    pub fn recipes_with(&self, data: &GameData, tuning: &Tuning) -> Result<Vec<Recipe>, String> {
        let class = data.class(&self.class)?;
        let start = self.start_rarity(class)?;
        let mut r = Recipes {
            prices: &data.prices,
            list: Vec::new(),
        };
        let f = |lvl| LevelFilter::min(lvl, false);
        let sides = [None, Some(Side::Prefix), Some(Side::Suffix)];
        let catalysts = self.catalyst_uses(data, class)?;
        // The omen for a side, or nothing.
        let omen = |side: Option<Side>, kind: &str| -> Vec<String> {
            side.iter()
                .map(|&s| {
                    format!(
                        "Omen of {} {kind}",
                        if s == Side::Prefix {
                            "Sinistral"
                        } else {
                            "Dextral"
                        }
                    )
                })
                .collect()
        };
        let s = |x: &str| vec![x.to_string()];
        for (pre, t_lvl, r_lvl) in [("", 0, 0), ("Greater ", 44, 35), ("Perfect ", 70, 50)] {
            if class.is_jewel() && r_lvl > 0 {
                continue; // usable, but no better: all of its mods have level 1
            }
            if start == Rarity::Normal {
                r.add(
                    format!("{pre}Transmute"),
                    Op::Transmute(f(t_lvl)),
                    s(&format!("{pre}Orb of Transmutation")),
                )?;
            }
            if start != Rarity::Rare {
                r.add(
                    format!("{pre}Augment"),
                    Op::Augment(f(t_lvl)),
                    s(&format!("{pre}Orb of Augmentation")),
                )?;
                r.add(
                    format!("{pre}Regal"),
                    Op::Regal(f(r_lvl)),
                    s(&format!("{pre}Regal Orb")),
                )?;
            }
            for side in sides {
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
                        catalyst.map_or(vec![], |_| s("Omen of Catalysing Exaltation")),
                        o.clone(),
                    ]
                    .concat();
                    for count in [1, 2] {
                        let greater = if count == 2 {
                            s("Omen of Greater Exaltation")
                        } else {
                            vec![]
                        };
                        r.add_omens(
                            &format!("{pre}{name}"),
                            Op::Exalt {
                                filter: f(r_lvl).with_catalyst(catalyst),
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
                        filter: f(r_lvl),
                        side,
                        whittle: false,
                    },
                    s(&format!("{pre}Chaos Orb")),
                    omen(side, "Erasure"),
                )?;
            }
        }
        // Without a Normal base, the Normal state stands for the next item, which a Restart has
        // already paid for.
        if start == Rarity::Magic {
            r.add(BUY_MAGIC.into(), Op::Transmute(LevelFilter::NONE), vec![])?;
        }
        if start == Rarity::Rare {
            r.add(BUY_RARE.into(), Op::Alchemy, vec![])?;
        } else {
            r.add("Alchemy".into(), Op::Alchemy, s("Orb of Alchemy"))?;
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
        for side in sides {
            r.add_omens(
                "Annul",
                Op::Annul {
                    side,
                    desecrated_only: false,
                },
                s("Orb of Annulment"),
                omen(side, "Annulment"),
            )?;
        }
        if self.methods.fracturing {
            r.add("Fracturing Orb".into(), Op::Fracture, s("Fracturing Orb"))?;
        }
        // Different crafted mods an item could get; the Abyssal Mark is one, too.
        let mut crafted = usize::from(self.methods.desecration);
        let two_needed =
            self.methods.essences && self.methods.rune && !self.can_exist(class, 1, 1, 1)?;
        if self.methods.essences {
            let chosen = self.essences(data, tuning)?;
            crafted += self.crafted_sources(class, &chosen)?;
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
                    for &side in &sides[..if class.is_jewel() { 1 } else { 3 }] {
                        r.add_omens(
                            &e.currency,
                            Op::PerfectEssence {
                                group: e.group,
                                or,
                                level,
                                side,
                            },
                            s(&e.currency),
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
                        s(&e.currency),
                    )?;
                }
            }
        }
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
            r.add(flux.into(), op, s(flux))?;
        }
        let mut free = sockets(&class.category, &class.id);
        for i in self.pool_runes(class) {
            let rune = &class.pool_runes[i];
            r.add(rune.clone(), Op::PoolRune, s(rune))?;
            free = free.saturating_sub(1);
        }
        if self.suffix_rune(class)? {
            r.add(SUFFIX_RUNE_ITEM.into(), Op::SuffixRune, s(SUFFIX_RUNE_ITEM))?;
            free = free.saturating_sub(1);
        }
        if let Some(e) = self.aldur(class)? {
            r.add(ALDUR_RUNES[e].into(), Op::AldurRune, s(ALDUR_RUNES[e]))?;
            free = free.saturating_sub(1);
        }
        // The model of the rune is only exact for up to two different crafted mods. If the target
        // needs two, `essences` keeps only those, and there is no room for the Mark.
        if self.methods.rune && (crafted == 2 && free > 0 || two_needed) {
            r.add(
                "Astrid's Creativity".into(),
                Op::CraftedRune,
                s("Astrid's Creativity"),
            )?;
        }
        if self.methods.desecration {
            r.add_omens(
                "Annul",
                Op::Annul {
                    side: None,
                    desecrated_only: true,
                },
                s("Orb of Annulment"),
                s("Omen of Light"),
            )?;
            let liches = self.lich_omens(class, &data.prices)?;
            for side in sides {
                if !two_needed && !class.is_jewel() {
                    r.add_omens(
                        "Essence of the Abyss",
                        Op::EssenceOfAbyss { side },
                        s("Essence of the Abyss"),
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
                                s(bone),
                                omens,
                            )?;
                        }
                    }
                }
            }
        }
        if self.methods.forgemarks {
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
                    r.add(name, Op::Forgemark { on, min_level }, s(item))?;
                }
            }
            let op = Op::Reforge {
                prefix: Marks::NONE,
                suffix: Marks::NONE,
                bloodmark: vec![],
            };
            r.add("Reforge (what is marked)".into(), op, vec![])?;
        }
        // Bloodmarks are offered whenever a bloodforged mod is wanted, alone or with Forgemarks.
        let vials = self.bloodvials(class).into_iter();
        let vials: Vec<_> = vials.filter(|v| data.prices.get(&v.name).is_ok()).collect();
        if self.methods.forgemarks || !vials.is_empty() {
            // One grade per side. A new mod is fractured, so it has to hit the target once the side
            // has no slot to spare; more than 3 such hits at once are hopeless.
            let mut needed = [0usize; 2];
            for l in &self.lines {
                needed
                    [class.pool.groups[class.pool.group_index(&l.mods[0].group)?].side as usize] +=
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
        }
        if self.methods.lock {
            r.add(LOCK.into(), Op::Lock, s(LOCK))?;
            r.add(
                "Divine Orb to clear the foresight".into(),
                Op::ClearForesight,
                s(CLEAR_FORESIGHT),
            )?;
        }
        Ok(r.list)
    }

    /// Per target, the cheapest normal and the cheapest perfect essence that gives a good tier.
    /// Essences without a price are left out. If the target needs two essence mods, only essences
    /// for mods that nothing else gives are used, so that the rune can be modelled.
    pub(super) fn essences(
        &self,
        data: &GameData,
        tuning: &Tuning,
    ) -> Result<Vec<EssenceMod>, String> {
        let class = data.class(&self.class)?;
        let mut out = Vec::new();
        let two_needed = self.methods.rune && !self.can_exist(class, 1, 1, 1)?;
        let rare_only = self.start_rarity(class)? == Rarity::Rare;
        let lines = self.with_equivalents(class)?;
        for w in lines.iter().flat_map(|l| &l.mods) {
            let group = class.pool.group_index(&w.group)?;
            if two_needed && !self.needs_essence(class, w) {
                continue;
            }
            for perfect in [false, true] {
                if rare_only && !perfect {
                    continue; // only for Magic items
                }
                let price = |e: &EssenceMod| data.prices.get(&e.currency).ok();
                out.extend(
                    class
                        .essences
                        .iter()
                        .filter(|e| {
                            e.group == group
                                && e.perfect == perfect
                                && class.pool.groups[group].tiers[e.tier].level >= w.min_level
                        })
                        .filter(|e| {
                            price(e).is_some()
                                && tuning
                                    .only_essences
                                    .as_ref()
                                    .is_none_or(|o| o.contains(&e.currency.as_str()))
                        })
                        .min_by(|a, b| price(a).partial_cmp(&price(b)).unwrap())
                        .cloned(),
                );
            }
        }
        Ok(out)
    }

    /// Lich omens worth offering: of Liches with equally many mods, only the one with the cheapest omen.
    fn lich_omens(&self, class: &ItemClass, prices: &Prices) -> Result<Vec<usize>, String> {
        let count = |l: usize, side| {
            class
                .exclusives
                .iter()
                .filter(|e| e.lich == Some(l) && e.side == side)
                .count()
        };
        // Mods that are wanted or share a family with a wanted one make a Lich different from the others.
        let wanted: Vec<&Group> = class
            .pool
            .groups
            .iter()
            .filter(|g| {
                self.lines
                    .iter()
                    .any(|l| l.mods.iter().any(|w| w.group == g.name))
            })
            .collect();
        let shares = |l: usize| {
            class
                .exclusives
                .iter()
                .any(|e| e.lich == Some(l) && wanted.iter().any(|g| g.shares_family(&e.families)))
        };
        let mut out: Vec<usize> = Vec::new();
        let mut order = [0, 1, 2].map(|l| prices.get(LICH_OMENS[l]).map(|p| (p, l)));
        for o in &order {
            o.as_ref().map_err(String::clone)?;
        }
        order.sort_by(|a, b| a.as_ref().unwrap().0.total_cmp(&b.as_ref().unwrap().0));
        for (_, l) in order.into_iter().flatten() {
            let twin = |&o: &usize| {
                !shares(o)
                    && !shares(l)
                    && [Side::Prefix, Side::Suffix]
                        .iter()
                        .all(|&s| count(o, s) == count(l, s))
            };
            if !out.iter().any(twin) && count(l, Side::Prefix) + count(l, Side::Suffix) > 0 {
                out.push(l);
            }
        }
        out.sort_unstable();
        Ok(out)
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
