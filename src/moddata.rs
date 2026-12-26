//! Reads the modifier database `data/mods.sqlite`, which `moddb build` makes.

use crate::data::{ModRow, split_tags};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

/// The database in this repository.
pub fn repo_db() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mods.sqlite")
}

/// An item class the solver offers.
#[derive(Clone, Debug, PartialEq)]
pub struct ClassInfo {
    pub id: String,
    pub name: String,
    /// E.g. "Boots", to group the classes.
    pub category: String,
    /// Preserved and Ancient bone. Empty if there is none for the class.
    pub bones: Vec<String>,
    /// Forgemark material: basic, Greater, Perfect. Empty if there is none for the class.
    pub forgemarks: Vec<String>,
    /// Changes when the source data of the class changes.
    pub fingerprint: u64,
}

/// A base item of a class. The normal case is a quality of up to 20%, 3 prefixes and 3 suffixes.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseItem {
    /// Unique within the class.
    pub name: String,
    /// The lowest item level it drops with.
    pub level: u32,
    pub implicits: Vec<String>,
    pub max_quality: u32,
    pub max_prefixes: u32,
    pub max_suffixes: u32,
    /// Never found as a Normal or Magic item.
    pub rare_only: bool,
    /// Why the solver's result does not fit this base.
    pub unsupported: Option<String>,
}

impl BaseItem {
    pub fn max_affixes(&self) -> [usize; 2] {
        [self.max_prefixes, self.max_suffixes].map(|n| n as usize)
    }
}

/// A catalyst for rings and amulets.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalystInfo {
    pub name: String,
    /// Mods with this tag are enhanced.
    pub tag: String,
}

pub struct ModData {
    conn: Connection,
    path: PathBuf,
}

impl ModData {
    pub fn open(path: &Path) -> Result<ModData, String> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(ModData {
            conn,
            path: path.to_path_buf(),
        })
    }

    fn err(&self) -> impl Fn(rusqlite::Error) -> String {
        let path = self.path.display().to_string();
        move |e| format!("{path}: {e}")
    }

    /// The classes the solver offers, in display order.
    pub fn solver_classes(&self) -> Result<Vec<ClassInfo>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT name, label, category, fingerprint, bone, ancient_bone, forgemark,
                        greater_forgemark, perfect_forgemark
                 FROM item_class WHERE solver ORDER BY id",
            )
            .map_err(self.err())?;
        stmt.query_map([], |r| {
            let materials = |columns: std::ops::Range<usize>| -> rusqlite::Result<Vec<String>> {
                columns.filter_map(|i| r.get(i).transpose()).collect()
            };
            Ok(ClassInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                category: r.get(2)?,
                // SQLite only has signed integers.
                fingerprint: r.get::<_, i64>(3)? as u64,
                bones: materials(4..6)?,
                forgemarks: materials(6..9)?,
            })
        })
        .and_then(Iterator::collect)
        .map_err(self.err())
    }

    /// The base items of a class, in display order.
    pub fn bases(&self, class: &str) -> Result<Vec<BaseItem>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT b.name, b.level, b.implicits, b.max_quality, b.max_prefixes, b.max_suffixes,
                        b.rare_only, b.unsupported
                 FROM base_item b JOIN item_class c ON c.id = b.item_class_id
                 WHERE c.name = ?1 ORDER BY b.position",
            )
            .map_err(self.err())?;
        stmt.query_map([class], |r| {
            Ok(BaseItem {
                name: r.get(0)?,
                level: r.get(1)?,
                implicits: r.get::<_, String>(2)?.lines().map(String::from).collect(),
                max_quality: r.get(3)?,
                max_prefixes: r.get(4)?,
                max_suffixes: r.get(5)?,
                rare_only: r.get(6)?,
                unsupported: r.get(7)?,
            })
        })
        .and_then(Iterator::collect)
        .map_err(self.err())
    }

    pub fn catalysts(&self) -> Result<Vec<CatalystInfo>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT name, tag FROM catalyst ORDER BY name")
            .map_err(self.err())?;
        stmt.query_map([], |r| {
            Ok(CatalystInfo {
                name: r.get(0)?,
                tag: r.get(1)?,
            })
        })
        .and_then(Iterator::collect)
        .map_err(self.err())
    }

    /// Equivalent mods of fire, cold, lightning and chaos: what fluxes and the runes of Aldur turn
    /// into each other. Empty where there is none.
    pub fn equivalents(&self) -> Result<Vec<[String; 4]>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT fire, cold, lightning, chaos FROM equivalent ORDER BY id")
            .map_err(self.err())?;
        stmt.query_map([], |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]))
            .and_then(Iterator::collect)
            .map_err(self.err())
    }

    /// All modifiers of a class: the normal pool, then the other sections, each in source order.
    pub fn rows(&self, class: &str) -> Result<Vec<ModRow>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT section, side, family, level, weight, name, stat, tags FROM mods
                 WHERE class = ?1 ORDER BY section <> 'normal', position",
            )
            .map_err(self.err())?;
        let rows: Vec<ModRow> = stmt
            .query_map([class], |r| {
                Ok(ModRow {
                    section: r.get(0)?,
                    side: r.get(1)?,
                    family: r.get(2)?,
                    level: r.get(3)?,
                    weight: r.get(4)?,
                    name: r.get(5)?,
                    stat: r.get(6)?,
                    tags: split_tags(&r.get::<_, Option<String>>(7)?.unwrap_or_default()),
                })
            })
            .and_then(Iterator::collect)
            .map_err(self.err())?;
        if rows.is_empty() {
            return Err(format!("{}: no mods for '{class}'", self.path.display()));
        }
        Ok(rows)
    }
}
