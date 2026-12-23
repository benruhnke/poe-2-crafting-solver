//! Builds the SQLite database from the TSV files in `resources/`.
//!
//! `<class>_mods_poe2db.tsv` holds the normal pool, `<class>_special_mods_poe2db.tsv` the other
//! sections (it has an extra `section` column). Columns are found by header name.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

const SUFFIX: &str = "_mods_poe2db.tsv";
const SECTIONS: [&str; 5] = [
    "normal",
    "desecrated",
    "essence",
    "perfect_essence",
    "corrupted",
];

pub struct Report {
    pub rows: usize,
    pub warnings: Vec<String>,
}

/// Rebuild the database. The old file is only replaced if the whole import succeeds.
pub fn build(resources: &Path, db: &Path) -> Result<Report, Box<dyn Error>> {
    let mut files: Vec<String> = std::fs::read_dir(resources)
        .map_err(|e| format!("{}: {e}", resources.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|f| f.ends_with(SUFFIX))
        .collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no *{SUFFIX} files in {}", resources.display()).into());
    }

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
    for file in &files {
        let stem = file.strip_suffix(SUFFIX).unwrap();
        let class = stem.strip_suffix("_special").unwrap_or(stem);
        let text = std::fs::read_to_string(resources.join(file))?;
        import(&tx, class, file, &text, &mut report).map_err(|e| format!("{file}: {e}"))?;
    }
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

pub fn create_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    conn.execute_batch(include_str!("schema.sql"))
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
            "INSERT OR IGNORE INTO class_modifier VALUES (?1, ?2, ?3, ?4, ?5)",
            params![class_id, id, weight, weight > 1.0, source_id],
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
