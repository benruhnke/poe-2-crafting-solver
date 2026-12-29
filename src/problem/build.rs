//! From the problem to the model.

use super::targets::TargetSetup;
use super::{Detail, GameData, ItemClass, Problem};
use crate::data::{Exclusive, Group, Side, Source};
use crate::moddata::BaseItem;
use crate::model::{Conversion, Model, ModelOptions};
use crate::tr;

/// More sets change the cost by about 0.02%, and need many times the states.
const PREFIX_SETS: usize = 4;

/// With more combinations of mods than this (`Model::mod_kinds`), there are fewer sets.
const MAX_KINDS: usize = 3000;

/// Modelling choices that follow from the problem. Tests change them to repeat older results.
#[derive(Clone, Debug)]
pub struct Tuning {
    pub lump_prefix: bool,
    pub lump_suffix: bool,
    /// Every desecration-only mod blocks its family. Otherwise only those that block a target do.
    pub all_families: bool,
    /// Pick reveal options by expected cost instead of the fixed rule.
    pub refine_picks: bool,
    /// Only count similar mods of a line, although their weights differ, until there are at most this
    /// many combinations of wanted mods.
    pub max_kinds: Option<usize>,
    /// See `ModelOptions::split_by_side`.
    pub split_by_side: bool,
    /// See `ModelOptions::prefix_sets`.
    pub prefix_sets: Option<usize>,
    /// Leave out actions that cost more than giving up the item. The result is the same.
    pub skip_expensive: bool,
    /// Use only these essences.
    pub only_essences: Option<Vec<&'static str>>,
}

impl Problem {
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

    pub fn tuning(&self, class: &ItemClass) -> Tuning {
        // With one or two unwanted families on a side, counting them together saves nothing.
        let lines = self.with_equivalents(class).unwrap_or_default();
        let unwanted = |side: Side| {
            let wanted = |g: &Group| {
                lines
                    .iter()
                    .any(|l| l.mods.iter().any(|w| w.group == g.name))
            };
            class
                .pool
                .groups
                .iter()
                .filter(|g| g.side == side && g.source == Source::Normal && !wanted(g))
                .count()
        };
        Tuning {
            lump_prefix: self.detail == Detail::Fast && unwanted(Side::Prefix) > 2,
            lump_suffix: unwanted(Side::Suffix) > 2,
            // It changes the cost by about 0.001%.
            all_families: false,
            max_kinds: Some(match self.detail {
                Detail::Fast => 400,
                Detail::Fine => 3000,
            }),
            split_by_side: true,
            prefix_sets: Some(PREFIX_SETS),
            skip_expensive: true,
            refine_picks: true,
            only_essences: None,
        }
    }

    pub fn build_model(&self, data: &GameData, tuning: &Tuning) -> Result<Model, String> {
        let mut tuning = tuning.clone();
        loop {
            let model = self.build_exactly(data, &tuning)?;
            // Tell fewer unwanted prefixes apart if there would be too many states.
            match tuning.prefix_sets {
                Some(n) if n > 1 && !tuning.lump_prefix && model.mod_kinds() > MAX_KINDS => {
                    tuning.prefix_sets = Some(n - 1);
                }
                _ => return Ok(model),
            }
        }
    }

    /// `build_model`, however many states it leads to.
    fn build_exactly(&self, data: &GameData, tuning: &Tuning) -> Result<Model, String> {
        let class = data.class(&self.class)?;
        let TargetSetup {
            pool,
            targets,
            requirements,
            twins,
            similar,
            before_aldur,
            essences,
            fluxes,
        } = self.target_setup(data, tuning)?;
        // Desecration-only mods that share a family with a target always count as blocking it.
        // For targets that are only counted, this is left out.
        // Those that are targets themselves are not among the unwanted ones.
        let unwanted = class
            .exclusives
            .iter()
            .zip(&class.exclusive_groups)
            .filter(|(_, g)| !targets.iter().any(|t| t.group == **g));
        let mut exclusives: Vec<Exclusive> = unwanted.map(|(e, _)| e.clone()).collect();
        if !tuning.all_families {
            for e in &mut exclusives {
                e.families.retain(|f| {
                    let mut named =
                        (0..targets.len()).filter(|i| !similar.iter().any(|x| x.contains(i)));
                    named.any(|i| pool.groups[targets[i].group].families.contains(f))
                });
            }
        }
        let count = |side| {
            [0, 1, 2].map(|l| {
                exclusives
                    .iter()
                    .filter(|e| e.side == side && e.lich_slot() == l)
                    .count()
            })
        };
        let options = ModelOptions {
            lump_suffix_junk: tuning.lump_suffix,
            lump_prefix_junk: tuning.lump_prefix,
            exclusive_prefix: count(Side::Prefix),
            exclusive_suffix: count(Side::Suffix),
            // As likely as the mods of a jewel, which all have the same weight.
            exclusive_weight: match class.pool.groups.first() {
                Some(g) if class.is_jewel() => g.tiers[0].weight,
                _ => 1000.0,
            },
            level_cuts: vec![],
            catalysts: (self.catalyst_uses(data, class)?.into_iter())
                .map(|c| c.1)
                .collect(),
            split_by_side: tuning.split_by_side,
            prefix_sets: tuning.prefix_sets,
            max_quality: self.max_quality(class)?,
            max_affixes: self.max_affixes(class)?,
            jewel: class.is_jewel(),
        };
        // Mods that nobody wants, but that are useful, or that an emotion can give instead.
        let mut unwanted: Vec<usize> = self.breach(data, class)?.iter().map(|e| e.group).collect();
        if self.methods.essences {
            for e in essences.iter().chain(self.contempt(class)?) {
                let other = class.other_mod(e).map(|x| x.group);
                unwanted.extend(
                    [Some(e.group).filter(|_| other.is_some()), other]
                        .into_iter()
                        .flatten(),
                );
            }
        }
        let lost = self.aldur(class)?.map_or(vec![], |e| {
            let lost =
                |i: &usize| !before_aldur.contains(i) && class.changed_by[targets[*i].group][e];
            (0..targets.len()).filter(lost).collect()
        });
        let mut model = Model::with_essences(pool, self.ilvl, targets, options, &unwanted);
        if self.methods.desecration {
            model = model.with_exclusive_families(&exclusives)?;
        }
        let conversions: Vec<Conversion> = fluxes.into_iter().flat_map(|f| f.1).collect();
        if !conversions.is_empty() {
            model = model.with_fluxes(&conversions)?;
        }
        if self.suffix_rune(class)? {
            model = model.with_suffix_rune();
        }
        model = model.with_requirements(requirements)?.with_open(self.open);
        model = model.with_aldur_rune(before_aldur, lost);
        for set in twins {
            model = model.with_interchangeable(set)?;
        }
        for set in similar {
            model = model.with_similar(set)?;
        }
        let reforges = self.methods.forgemarks || !self.bloodvials(class).is_empty();
        if reforges && model.junk_can_be_fatal() {
            model = model.with_merged_dead_states()?;
        }
        if self.methods.desecration && tuning.refine_picks {
            model = model.with_explored_picks();
        }
        Ok(model)
    }
}
