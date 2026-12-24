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
    /// Preserved and Ancient bone.
    pub bones: [String; 2],
    /// Forgemark material: basic, Greater, Perfect.
    pub forgemarks: [String; 3],
    /// Changes when the source data of the class changes.
    pub fingerprint: u64,
}

/// A catalyst for rings and amulets.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalystInfo {
    pub name: String,
    /// Mods with this tag are enhanced.
    pub tag: String,
}

/// A base item of a class.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseItem {
    pub name: String,
    /// Lowest item level it drops at.
    pub level: u32,
    pub implicits: Vec<String>,
    /// In percent.
    pub max_quality: u32,
    /// Affix slots of a Rare.
    pub max_prefixes: u32,
    pub max_suffixes: u32,
    /// Behaviour that the solver doesn't support.
    pub unsupported: Option<String>,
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

    /// The classes with crafting materials, in display order.
    pub fn solver_classes(&self) -> Result<Vec<ClassInfo>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT c.name, s.label, s.bone, s.ancient_bone, s.forgemark, s.greater_forgemark,
                        s.perfect_forgemark, c.fingerprint
                 FROM solver_class s JOIN item_class c ON c.id = s.item_class_id ORDER BY s.position",
            )
            .map_err(self.err())?;
        stmt.query_map([], |r| {
            Ok(ClassInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                bones: [r.get(2)?, r.get(3)?],
                forgemarks: [r.get(4)?, r.get(5)?, r.get(6)?],
                // SQLite only has signed integers.
                fingerprint: r.get::<_, i64>(7)? as u64,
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
