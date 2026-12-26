//! Builds the SQLite database from a folder with source files.
//!
//! `item_classes.tsv` lists the item classes, with their crafting materials. The modifiers of a
//! class come from `<class>_mods_poe2db.tsv` (the normal pool) and `<class>_special_mods_poe2db.tsv`
//! (the other sections, in an extra `section` column) if there are such files, and otherwise from
//! `coe.json`, the export of Craft of Exile (`coe.rs`). All base items come from `coe.json`.
//! `desecrated_lich.tsv` and `extra_mods.tsv` fill gaps of that export. `bloodforged_mods.tsv` has the
//! modifiers from Bloodmarks of all classes, `rune_mods.tsv` those that runes like Thrud's Might add.
//! `liquid_emotions.tsv` has what those give on jewels, as rows of the section `perfect_essence`.
//! `mod_equivalents.tsv` says what fluxes and the runes of Aldur make of a modifier. `catalysts.tsv` has the
//! modifier tag that each jewellery catalyst enhances. Columns of modifiers are found by name.

use super::coe::Export;
use poe_calc::problem::fingerprint;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::Path;

const SUFFIX: &str = "_mods_poe2db.tsv";
const CLASSES: &str = "item_classes.tsv";
const CATALYSTS: &str = "catalysts.tsv";
const EXPORT: &str = "coe.json";
const LICHES: &str = "desecrated_lich.tsv";
const EXTRA: &str = "extra_mods.tsv";
const BLOODFORGED: &str = "bloodforged_mods.tsv";
const EMOTIONS: &str = "liquid_emotions.tsv";
const RUNES: &str = "rune_mods.tsv";
const EQUIVALENTS: &str = "mod_equivalents.tsv";
const SECTIONS: [&str; 7] = [
    "normal",
    "desecrated",
    "essence",
    "perfect_essence",
    "corrupted",
    "bloodforged",
    "rune",
];

pub struct Report {
    pub rows: usize,
    pub warnings: Vec<String>,
}

/// The lines of a table without comments, empty lines and the header.
pub fn table_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .skip(1)
}

/// Rebuild the database. The old file is only replaced if the whole import succeeds.
pub fn build(source: &Path, db: &Path) -> Result<Report, Box<dyn Error>> {
    let read = |file: &str| {
        std::fs::read_to_string(source.join(file))
            .map(|t| t.replace('\r', ""))
            .map_err(|e| format!("{}: {e}", source.join(file).display()))
    };
    // Only needed if a class refers to the export.
    let read_optional = |file: &str| {
        if source.join(file).exists() {
            read(file)
        } else {
            Ok(String::new())
        }
    };
    let class_list = read(CLASSES)?;
    let classes: Vec<ItemClass> = table_lines(&class_list)
        .map(ItemClass::parse)
        .collect::<Result<_, _>>()
        .map_err(|e| format!("{CLASSES}: {e}"))?;
    for entry in std::fs::read_dir(source)? {
        let file = entry?.file_name().to_string_lossy().into_owned();
        if let Some(stem) = file.strip_suffix(SUFFIX) {
            let class = stem.strip_suffix("_special").unwrap_or(stem);
            if !classes.iter().any(|c| c.name == class) {
                return Err(format!("{file}: no class '{class}' in {CLASSES}").into());
            }
        }
    }
    let export = if source.join(EXPORT).exists() {
        let export = Export::read(&source.join(EXPORT), &read_optional(LICHES)?);
        Some(export?)
    } else {
        None
    };
    let extra = read_optional(EXTRA)?;
    let emotions = read_optional(EMOTIONS)?;
    let later = [BLOODFORGED, RUNES].map(|file| Ok((file, read_optional(file)?)));
    let later: Vec<(&str, String)> = later.into_iter().collect::<Result<_, String>>()?;

    let tmp = db.with_extension("sqlite.tmp");
    if tmp.exists() {
        std::fs::remove_file(&tmp)?;
    }
    let mut report = Report {
        rows: 0,
        warnings: Vec::new(),
    };
    let mut conn = Connection::open(&tmp)?;
    create_schema(&conn)?;
    let tx = conn.transaction()?;
    for class in &classes {
        class.insert(&tx)?;
        let mut texts = Vec::new();
        for file in [
            format!("{}{SUFFIX}", class.name),
            format!("{}_special{SUFFIX}", class.name),
        ] {
            if source.join(&file).exists() {
                texts.push((read(&file)?, file));
            }
        }
        // The way the texts are joined must not change, or cached solutions become invalid.
        let mut hashed = match texts.as_slice() {
            [(normal, _), (special, _)] => format!("{normal}\n{special}"),
            [(only, _)] => format!("{only}\n"),
            _ => String::new(),
        };
        if texts.is_empty() {
            let (Some(export), Some(id)) = (&export, class.coe) else {
                return Err(format!(
                    "no modifiers for '{}': neither {}{SUFFIX} nor {EXPORT}",
                    class.name, class.name
                )
                .into());
            };
            let mut warnings = Vec::new();
            let text =
                all_mods(export, id, &mut warnings).map_err(|e| format!("{}: {e}", class.name))?;
            let more = extra_mods(&extra, class.name)?;
            let text = without_replaced(&text, &more);
            // A tier the export lacks may be among the extra rows.
            warnings.retain(|w| {
                let essence = w.split(':').next().unwrap_or(w);
                !more.lines().any(|l| l.split('\t').any(|c| c == essence))
            });
            let warnings = warnings.iter().map(|w| format!("{}: {w}", class.name));
            report.warnings.extend(warnings);
            hashed = format!("{text}{more}");
            texts.push((text, format!("{EXPORT} ({})", class.label)));
            if !more.is_empty() {
                texts.push((more, format!("{EXTRA} ({})", class.label)));
            }
        }
        let rows = extra_mods(&emotions, class.name)?;
        if !rows.is_empty() {
            hashed += &rows;
            texts.push((rows, format!("{EMOTIONS} ({})", class.label)));
        }
        // Not part of the fingerprint: only solutions with such a target depend on them, and
        // `Problem::key` lists them there.
        for (file, text) in &later {
            let rows = extra_mods(text, class.name)?;
            if !rows.is_empty() {
                texts.push((rows, format!("{file} ({})", class.label)));
            }
        }
        for (text, file) in &texts {
            import(&tx, class.name, file, text, &mut report).map_err(|e| format!("{file}: {e}"))?;
        }
        tx.execute(
            "UPDATE item_class SET fingerprint = ?1 WHERE name = ?2",
            params![fingerprint(&hashed) as i64, class.name],
        )?;
        if let (Some(export), Some(id)) = (&export, class.coe) {
            base_items(&tx, class, export, id)
                .map_err(|e| format!("base items of {}: {e}", class.name))?;
        }
    }
    catalysts(&tx, &read(CATALYSTS)?).map_err(|e| format!("{CATALYSTS}: {e}"))?;
    equivalents(&tx, &read_optional(EQUIVALENTS)?).map_err(|e| format!("{EQUIVALENTS}: {e}"))?;
    tx.commit()?;
    conn.close().map_err(|(_, e)| e)?;
    std::fs::rename(&tmp, db).map_err(|e| {
        format!(
            "cannot replace {} (open in another program?): {e}",
            db.display()
        )
    })?;
    Ok(report)
}

/// The export's rows without those that the extra rows replace: all rows of the same essence, and
/// other modifiers with the same section, side, family and level that share the name or the stat.
fn without_replaced(text: &str, extra: &str) -> String {
    let extra: Vec<Vec<&str>> = table_lines(extra)
        .map(|l| l.split('\t').collect())
        .collect();
    let replaced = |line: &str| {
        let row: Vec<&str> = line.split('\t').collect();
        extra.iter().any(|e| match (row.as_slice(), e.as_slice()) {
            ([section, side, family, level, _, name, stat, ..], e) if e.len() > 6 => {
                if section.ends_with("essence") {
                    (*section, *name) == (e[0], e[5])
                } else {
                    [*section, *side, *family, *level] == e[..4] && (*name == e[5] || *stat == e[6])
                }
            }
            _ => false,
        })
    };
    text.lines()
        .filter(|l| l.starts_with('#') || !replaced(l))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The rows of one class in a table of all classes like `extra_mods.tsv`, without the class column and with a header. Empty if
/// there are none.
fn extra_mods(text: &str, class: &str) -> Result<String, String> {
    let lines = text.lines().filter(|l| !l.starts_with('#'));
    let mut lines = lines.filter_map(|l| l.split_once('\t'));
    let Some((_, header)) = lines.next() else {
        return Ok(String::new());
    };
    let rows: Vec<&str> = lines.filter(|(c, _)| *c == class).map(|x| x.1).collect();
    if rows.is_empty() {
        return Ok(String::new());
    }
    let notes: Vec<&str> = text.lines().filter(|l| l.starts_with('#')).collect();
    Ok(format!(
        "{}\n{header}\n{}\n",
        notes.join("\n"),
        rows.join("\n")
    ))
}

pub fn create_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    conn.execute_batch(include_str!("schema.sql"))
}

/// A line of `item_classes.tsv`.
struct ItemClass<'a> {
    name: &'a str,
    /// `id_base` in the export of Craft of Exile. Several with a `+` in between if the export doesn't
    /// have the class, but it has the modifiers of all of these: a Diamond.
    coe: Option<&'a str>,
    label: &'a str,
    category: &'a str,
    solver: bool,
    /// Preserved and Ancient bone, then the three Forgemark materials.
    materials: [Option<&'a str>; 5],
}

impl<'a> ItemClass<'a> {
    /// `class  coe  name  category  solver  bone  ancient_bone  forgemark  greater_forgemark  perfect_forgemark`
    fn parse(line: &'a str) -> Result<Self, String> {
        let cells: Vec<&str> = line.split('\t').collect();
        let [name, coe, label, category, solver, b0, b1, f0, f1, f2] =
            <[&str; 10]>::try_from(cells)
                .map_err(|_| format!("expected 10 columns in '{line}'"))?;
        let optional = |s: &'a str| (!s.is_empty()).then_some(s);
        Ok(ItemClass {
            name,
            coe: optional(coe),
            label,
            category,
            solver: match solver {
                "yes" => true,
                "no" => false,
                _ => return Err(format!("solver must be yes or no in '{line}'")),
            },
            materials: [b0, b1, f0, f1, f2].map(optional),
        })
    }

    fn insert(&self, tx: &Transaction) -> rusqlite::Result<()> {
        let [b0, b1, f0, f1, f2] = self.materials;
        tx.execute(
            "INSERT INTO item_class (name, label, category, solver, bone, ancient_bone, forgemark,
                                     greater_forgemark, perfect_forgemark)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                self.name,
                self.label,
                self.category,
                self.solver,
                b0,
                b1,
                f0,
                f1,
                f2
            ],
        )?;
        Ok(())
    }
}

/// The modifiers of a class in the export. Those that several of its `ids` have count once.
fn all_mods(
    export: &Export,
    ids: &str,
    warnings: &mut Vec<String>,
) -> Result<String, Box<dyn Error>> {
    let mut seen = HashSet::new();
    let mut out = String::new();
    for id in ids.split('+') {
        for line in export.mods_tsv(id, warnings)?.lines() {
            if !ids.contains('+') || seen.insert(line.to_string()) {
                out += line;
                out.push('\n');
            }
        }
    }
    Ok(out)
}

fn base_items(
    tx: &Transaction,
    item_class: &ItemClass,
    export: &Export,
    id: &str,
) -> Result<(), Box<dyn Error>> {
    let class = item_class.name;
    let known_weights: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM mods WHERE class = ?1 AND section = 'normal' AND weight_known)",
        [class],
        |r| r.get(0),
    )?;
    let jewel: bool = tx.query_row(
        "SELECT category = 'Jewels' FROM item_class WHERE name = ?1",
        [class],
        |r| r.get(0),
    )?;
    // Jewels have room for one prefix and one suffix less. The export has this elsewhere.
    let less = u32::from(jewel);
    // A class that is not in the export has one base with its name, otherwise like the others.
    let bases = match id.split_once('+') {
        Some((first, _)) => {
            let mut bases = export.bases(first, known_weights)?;
            bases.truncate(1);
            bases
                .iter_mut()
                .for_each(|b| b.name = item_class.label.into());
            bases
        }
        None => export.bases(id, known_weights)?,
    };
    for (i, b) in bases.iter().enumerate() {
        tx.execute(
            "INSERT INTO base_item SELECT id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10 FROM item_class WHERE name = ?1",
            params![
                class,
                i as i64,
                b.name,
                b.level,
                b.implicits.join("\n"),
                b.max_quality,
                b.max_prefixes - less,
                b.max_suffixes - less,
                b.rare_only,
                b.unsupported
            ],
        )?;
    }
    Ok(())
}

/// `catalyst  tag`. A tag that no modifier has is a typo, and would make the catalyst useless.
pub fn catalysts(tx: &Transaction, text: &str) -> Result<(), Box<dyn Error>> {
    for line in table_lines(text) {
        let (name, tag) = line
            .split_once('\t')
            .ok_or_else(|| format!("expected 2 columns in '{line}'"))?;
        let added = tx.execute(
            "INSERT INTO catalyst SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM modifier_tag WHERE tag = ?2)",
            [name, tag],
        )?;
        if added == 0 {
            return Err(format!("no modifier has the tag '{tag}' of {name}").into());
        }
    }
    Ok(())
}

/// `fire  cold  lightning  chaos`
pub fn equivalents(tx: &Transaction, text: &str) -> Result<(), Box<dyn Error>> {
    for line in table_lines(text) {
        let cells: Vec<&str> = line.split('\t').collect();
        let cells =
            <[&str; 4]>::try_from(cells).map_err(|_| format!("expected 4 columns in '{line}'"))?;
        tx.execute(
            "INSERT INTO equivalent (fire, cold, lightning, chaos) VALUES (?1, ?2, ?3, ?4)",
            cells,
        )?;
    }
    Ok(())
}

/// Import one TSV file for one item class.
pub fn import(
    tx: &Transaction,
    class: &str,
    file: &str,
    text: &str,
    report: &mut Report,
) -> Result<(), Box<dyn Error>> {
    let notes: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix('#'))
        .map(str::trim)
        .collect();
    tx.execute(
        "INSERT INTO source (file, notes) VALUES (?1, ?2)",
        params![file, notes.join("\n")],
    )?;
    let source_id = tx.last_insert_rowid();
    tx.execute(
        "INSERT OR IGNORE INTO item_class (name) VALUES (?1)",
        [class],
    )?;
    let class_id: i64 =
        tx.query_row("SELECT id FROM item_class WHERE name = ?1", [class], |r| {
            r.get(0)
        })?;

    let mut lines = text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#'));
    let (_, header) = lines.next().ok_or("no header line")?;
    let columns: HashMap<&str, usize> = header
        .split('\t')
        .enumerate()
        .map(|(i, c)| (c, i))
        .collect();
    let col = |name: &str| {
        columns
            .get(name)
            .copied()
            .ok_or_else(|| format!("missing column '{name}'"))
    };
    let (side_c, family_c, level_c, weight_c, name_c, stat_c) = (
        col("side")?,
        col("family")?,
        col("level")?,
        col("weight")?,
        col("name")?,
        col("stat")?,
    );
    let (section_c, tags_c) = (
        columns.get("section").copied(),
        columns.get("tags").copied(),
    );

    for (n, line) in lines {
        let n = n + 1;
        let cells: Vec<&str> = line.split('\t').collect();
        let cell = |i: usize| {
            cells
                .get(i)
                .copied()
                .ok_or_else(|| format!("line {n}: too few columns"))
        };
        let section = section_c.map_or(Ok("normal"), cell)?;
        if !SECTIONS.contains(&section) {
            return Err(format!("line {n}: unknown section '{section}'").into());
        }
        let (side, family, name, stat) =
            (cell(side_c)?, cell(family_c)?, cell(name_c)?, cell(stat_c)?);
        if !["prefix", "suffix", "implicit"].contains(&side) {
            return Err(format!("line {n}: unknown side '{side}'").into());
        }
        let level: u32 = cell(level_c)?
            .parse()
            .map_err(|e| format!("line {n}: level: {e}"))?;
        let weight: f64 = cell(weight_c)?
            .parse()
            .map_err(|e| format!("line {n}: weight: {e}"))?;
        let tags: Vec<&str> = tags_c
            .and_then(|i| cells.get(i))
            .map_or(vec![], |t| t.split('|').filter(|t| !t.is_empty()).collect());
        let lich = [
            ("amanamu_mod", "Amanamu"),
            ("kurgal_mod", "Kurgal"),
            ("ulaman_mod", "Ulaman"),
        ]
        .iter()
        .find(|(t, _)| tags.contains(t))
        .map(|(_, l)| *l);

        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM modifier WHERE section=?1 AND side=?2 AND family=?3 AND level=?4 AND name=?5 AND stat=?6",
                params![section, side, family, level, name, stat],
                |r| r.get(0),
            )
            .optional()?;
        let id = match existing {
            Some(id) => id,
            None => {
                tx.execute(
                    "INSERT INTO modifier (section, side, family, level, name, stat, lich) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![section, side, family, level, name, stat, lich],
                )?;
                let id = tx.last_insert_rowid();
                for f in family.split('+') {
                    tx.execute(
                        "INSERT OR IGNORE INTO modifier_family VALUES (?1, ?2)",
                        params![id, f],
                    )?;
                }
                id
            }
        };
        for t in &tags {
            tx.execute(
                "INSERT OR IGNORE INTO modifier_tag VALUES (?1, ?2)",
                params![id, t],
            )?;
        }
        let added = tx.execute(
            "INSERT OR IGNORE INTO class_modifier VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![class_id, id, weight, weight > 1.0, source_id, n as i64],
        )?;
        if added == 0 {
            // Summing or picking a weight silently would corrupt a pool, so only true repeats may pass.
            let old: f64 = tx.query_row(
                "SELECT weight FROM class_modifier WHERE item_class_id=?1 AND modifier_id=?2",
                params![class_id, id],
                |r| r.get(0),
            )?;
            if old != weight {
                return Err(format!(
                    "line {n}: '{name}' repeated with weight {weight} instead of {old}"
                )
                .into());
            }
            report.warnings.push(format!(
                "{file} line {n}: skipped repeated row '{name}' ({stat})"
            ));
        } else {
            report.rows += 1;
        }
    }
    Ok(())
}
