//! Can this item exist, and can it be made?

use super::transform::TRANSFORMED;
use super::{
    ALDUR_RUNES, EssenceMod, GameData, ItemClass, Line, Problem, Wanted, group_label, sockets,
};
use crate::data::{Group, Source};
use crate::tr;

impl Problem {
    /// Problems that make the target impossible or that the solver can't handle.
    pub fn check(&self, data: &GameData) -> Result<(), String> {
        let class = data.class(&self.class)?;
        if self.lines.is_empty() {
            return Err(tr!("error.no_lines").into());
        }
        self.max_quality(class)?;
        if !(self.base_price >= 0.0 && self.base_price.is_finite()) {
            return Err(tr!("error.base_price").into());
        }
        if let Some(r) = &self.rising {
            r.check(self.base_price)?;
        }
        let mut seen = Vec::new();
        for (l, most) in self.lines.iter().zip(self.most_per_line(class)) {
            if l.mods.is_empty() {
                return Err(tr!("error.empty_line").into());
            }
            if l.count == 0 || l.count > most.max(1) {
                return Err(tr!(
                    "error.line_count",
                    count = l.count,
                    mods = l.mods.len()
                ));
            }
            let first = class.pool.group_index(&l.mods[0].group)?;
            for w in &l.mods {
                let g = &class.pool.groups[class.pool.group_index(&w.group)?];
                if g.side != class.pool.groups[first].side {
                    return Err(tr!("error.mixed_sides").into());
                }
                if seen.contains(&&w.group) {
                    return Err(tr!("error.used_twice", mod = group_label(g)));
                }
                self.check_source(data, class, w, g)?;
                seen.push(&w.group);
            }
        }
        let needed = self.needed(class)?;
        let max = self.max_affixes(class)?;
        let contempt = self.contempt(class)?;
        for (i, side) in ["prefixes", "suffixes"].into_iter().enumerate() {
            let more = i == 1 && sockets(&class.category, &class.id) > 0;
            let mut room = max[i] + usize::from(more);
            if needed[i] > room
                && let Some(e) = contempt
            {
                self.check_contempt(data, class, e, needed, i)?;
                room += 1;
            }
            if needed[i] > room {
                if self.open[i] > 0 {
                    return Err(tr!(
                        "error.no_room_open",
                        needed = needed[i] - self.open[i],
                        side = side,
                        open = self.open[i],
                        room = room
                    ));
                }
                return Err(tr!(
                    "error.no_room",
                    needed = needed[i],
                    side = side,
                    room = room
                ));
            }
        }
        let sockets = sockets(&class.category, &class.id);
        if self.needed_runes(class)? > sockets {
            return Err(tr!(
                "error.runes",
                needed = self.needed_runes(class)?,
                sockets = sockets
            ));
        }
        self.check_combinations(data, class)
    }

    /// Can the mod be made with the allowed methods, at known prices?
    fn check_source(
        &self,
        data: &GameData,
        class: &ItemClass,
        w: &Wanted,
        g: &Group,
    ) -> Result<(), String> {
        let priced = |e: &EssenceMod| data.prices.get(&e.currency).is_ok();
        let from_essence = g.source == Source::Essence || self.gives(class, w).any(priced);
        if self.needs_essence(class, w) && !from_essence {
            return Err(tr!("error.needs_level", mod = group_label(g)));
        }
        match g.source {
            Source::Desecration(_) if !self.methods.desecration => {
                return Err(tr!("error.needs_desecration", mod = group_label(g)));
            }
            Source::Essence => {
                let e = &class
                    .only_essence(class.pool.group_index(&w.group)?)
                    .ok_or("unknown essence")?
                    .currency;
                if !self.methods.essences {
                    return Err(tr!("error.needs_essences", item = e, mod = group_label(g)));
                }
                data.prices
                    .get(e)
                    .map_err(|_| tr!("error.no_price", item = e, mod = group_label(g)))?;
            }
            Source::Bloodforged => {
                let group = class.pool.group_index(&w.group)?;
                let mut vials = class.bloodvials_for(group);
                if !vials.any(|v| data.prices.get(&v.name).is_ok()) {
                    return Err(tr!("error.no_price_bloodvial", mod = group_label(g)));
                }
            }
            Source::Rune(r) => {
                let rune = &class.pool_runes[r];
                data.prices
                    .get(rune)
                    .map_err(|_| tr!("error.no_price_rune", rune = rune, mod = group_label(g)))?;
            }
            Source::Transformed if self.aldur(class)? != Some(3) => {
                return Err(tr!("error.needs_aldur", rune = ALDUR_RUNES[3], mod = group_label(g)));
            }
            _ => {}
        }
        Ok(())
    }

    /// Can one item have enough of the wanted mods, by family and by what makes them?
    fn check_combinations(&self, data: &GameData, class: &ItemClass) -> Result<(), String> {
        if !self.can_exist(class, 6, 6, 6)? {
            return Err(tr!("error.family").into());
        }
        if !self.can_exist(class, 1, 6, 6)? {
            return Err(tr!("error.two_desecrated").into());
        }
        if !self.can_exist(class, 1, 6, 1)? {
            return Err(tr!("error.two_bloodforged").into());
        }
        if class.is_jewel() && !self.can_exist(class, 1, 1, 1)? {
            return Err(tr!("error.two_emotions").into());
        }
        if !self.can_exist(class, 1, 1, 1)? {
            if !self.can_exist(class, 1, 2, 1)? {
                return Err(tr!("error.three_essences").into());
            }
            if !self.methods.rune {
                return Err(tr!("error.two_essences").into());
            }
            if self.methods.essences
                && self.crafted_sources(class, &self.essences(data, &self.tuning(class))?)? != 2
            {
                return Err(tr!("error.too_many_essences").into());
            }
        }
        Ok(())
    }

    /// Slots that the wanted prefixes and suffixes take, and those that must stay open.
    pub(super) fn needed(&self, class: &ItemClass) -> Result<[usize; 2], String> {
        let mut needed = self.open;
        for l in self.lines.iter().filter(|l| !l.mods.is_empty()) {
            let group = class.pool.group_index(&l.mods[0].group)?;
            needed[class.pool.groups[group].side as usize] += l.count;
        }
        Ok(needed)
    }

    /// Potent Liquid Contempt, if the target needs more mods on a side than normally fit, or asks
    /// for one of its mods. Otherwise it is not offered, because it takes a slot itself.
    pub(super) fn contempt<'a>(
        &self,
        class: &'a ItemClass,
    ) -> Result<Option<&'a EssenceMod>, String> {
        let group = |e: &EssenceMod| &class.pool.groups[e.group];
        let gives_room = |e: &&EssenceMod| group(e).more_affixes != [0, 0];
        let all: Vec<&EssenceMod> = class.essences.iter().filter(gives_room).collect();
        let (needed, max) = (self.needed(class)?, self.max_affixes(class)?);
        let offered = needed[0] > max[0]
            || needed[1] > max[1]
            || all.iter().any(|e| self.wanted(&group(e).name));
        Ok(all.first().copied().filter(|_| offered))
    }

    /// A line that makes a mod impossible: no item has the mod and what this line asks for. `own`: the
    /// line for which the mod is meant.
    pub fn clash(&self, class: &ItemClass, own: Option<usize>, w: &Wanted) -> Option<&Line> {
        let g = class.pool.groups.iter().find(|g| g.name == w.group)?;
        let crafted = if class.is_jewel() { 1 } else { 6 };
        let mut others = self.lines.iter().enumerate();
        let found = others.find(|&(i, other)| {
            let related = |w: &Wanted| {
                let o = class.pool.groups.iter().find(|g| g.name == w.group);
                o.is_some_and(|o| o.source != Source::Normal || o.shares_family(&g.families))
            };
            if Some(i) == own || !(class.is_jewel() || other.mods.iter().any(related)) {
                return false;
            }
            let both = Problem {
                lines: vec![
                    other.clone(),
                    Line {
                        count: 1,
                        mods: vec![w.clone()],
                    },
                ],
                ..self.clone()
            };
            both.can_exist(class, 1, crafted, 1) == Ok(false)
        });
        found.map(|(_, l)| l)
    }

    /// Can Potent Liquid Contempt make room for one more mod on the side `full`?
    fn check_contempt(
        &self,
        data: &GameData,
        class: &ItemClass,
        contempt: &EssenceMod,
        needed: [usize; 2],
        full: usize,
    ) -> Result<(), String> {
        let name = &contempt.currency;
        let sides = ["prefix", "suffix"];
        if !self.methods.essences || data.prices.get(name).is_err() {
            return Err(tr!(
                "error.contempt_missing",
                side = sides[full],
                name = name
            ));
        }
        let mods = std::iter::once(contempt).chain(class.other_mod(contempt));
        let mut groups = mods.map(|e| &class.pool.groups[e.group]);
        let g = groups
            .find(|g| g.more_affixes[full] > 0)
            .ok_or("no mod makes room on this side")?;
        let own = g.side as usize;
        let more = usize::from(!self.wanted(&g.name));
        if needed[own] + more > self.max_affixes(class)?[own] {
            return Err(tr!(
                "error.contempt_no_room",
                side = sides[full],
                name = name,
                own = sides[own]
            ));
        }
        if more > 0 && !self.can_exist(class, 1, 0, 1)? {
            return Err(tr!(
                "error.contempt_emotion",
                side = sides[full],
                name = name
            ));
        }
        Ok(())
    }

    /// Is there an item that meets all lines, with at most this many mods that only desecration
    /// and only essences and only Bloodmarks give, and no two of one family?
    pub(super) fn can_exist(
        &self,
        class: &ItemClass,
        desecrated: usize,
        crafted: usize,
        bloodforged: usize,
    ) -> Result<bool, String> {
        // All mods in a row, each taken or not.
        fn go(
            lines: &[(usize, Vec<(&Group, bool)>)],
            taken: &mut Vec<Group>,
            left: [usize; 3],
        ) -> bool {
            let Some((&(count, ref mods), rest)) = lines.split_first() else {
                return true;
            };
            if count == 0 {
                return go(rest, taken, left);
            }
            if mods.len() < count {
                return false;
            }
            let ((g, from_essence), others) = (mods[0], mods[1..].to_vec());
            let uses = match g.source {
                Source::Normal if from_essence => [0, 1, 0],
                Source::Desecration(_) => [1, 0, 0],
                Source::Essence => [0, 1, 0],
                Source::Bloodforged => [0, 0, 1],
                Source::Normal | Source::Rune(_) => [0, 0, 0],
                Source::Transformed => [usize::MAX; 3],
            };
            let mut next = vec![(count, others.clone())];
            next.extend_from_slice(rest);
            if (0..3).all(|k| uses[k] <= left[k])
                && !taken.iter().any(|t| t.shares_family(&g.families))
            {
                next[0].0 = count - 1;
                taken.push(g.clone());
                let ok = go(&next, taken, [0, 1, 2].map(|k| left[k] - uses[k]));
                taken.pop();
                if ok {
                    return true;
                }
                next[0].0 = count;
            }
            go(&next, taken, left)
        }
        let group = |w: &Wanted| {
            let g = &class.pool.groups[class.pool.group_index(&w.group)?];
            Ok((g, self.needs_essence(class, w)))
        };
        let lines = self
            .with_equivalents(class)?
            .iter()
            .map(|l| {
                Ok((
                    l.count,
                    l.mods
                        .iter()
                        .map(group)
                        .collect::<Result<Vec<_>, String>>()?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(go(
            &lines,
            &mut Vec::new(),
            [desecrated, crafted, bloodforged],
        ))
    }

    /// Per line, how many of its mods one item can have at most. A rune of Aldur can make several of
    /// the same kind.
    pub fn most_per_line(&self, class: &ItemClass) -> Vec<usize> {
        let lines = self.with_equivalents(class);
        let real = |w: &&Wanted| !w.group.starts_with(TRANSFORMED);
        let count = |l: &Line| l.mods.iter().filter(real).count();
        lines.unwrap_or_default().iter().map(count).collect()
    }

    /// Is the mod too good to roll at this item level, or can it never roll? An essence gives its mod
    /// at any item level.
    pub(super) fn needs_essence(&self, class: &ItemClass, w: &Wanted) -> bool {
        class.pool.groups.iter().any(|g| {
            g.name == w.group
                && (g.source == Source::Essence || !g.has_tier(w.min_level, self.ilvl))
        })
    }

    /// Lowest item level on which every wanted mod can have its lowest accepted tier.
    pub fn min_ilvl(&self, class: &ItemClass) -> u32 {
        let lowest = |w: &Wanted| {
            if self.gives(class, w).next().is_some() {
                return None;
            }
            let g = class.pool.groups.iter().find(|g| g.name == w.group)?;
            g.tiers.iter().map(|t| t.level).find(|&l| l >= w.min_level)
        };
        self.lines
            .iter()
            .flat_map(|l| &l.mods)
            .filter_map(lowest)
            .max()
            .unwrap_or(1)
    }
}
