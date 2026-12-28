//! Command line tool for the modifier database (`data/mods.sqlite`).
//!
//! Run from the repository, e.g. `cargo run --release --bin moddb -- families crossbow`.

mod build;
mod coe;
mod table;

use clap::{Args, Parser, Subcommand, ValueEnum};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::BTreeMap;
use std::error::Error;
use std::io::Write;
use std::path::PathBuf;
use table::Table;

type Res<T> = Result<T, Box<dyn Error>>;

#[derive(Parser)]
#[command(name = "moddb", about = "Inspect the PoE 2 modifier database")]
struct Cli {
    /// Database file [default: data/mods.sqlite in the repository]
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    /// Print tab-separated values instead of an aligned table
    #[arg(long, global = true)]
    tsv: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Rebuild the database from its source files (see README.md)
    Build {
        /// Folder with the source files. It can be anywhere
        source: PathBuf,
    },
    /// List item classes with modifier counts per section
    Classes,
    /// List the base items of an item class
    Bases { class: String },
    /// List the modifiers of an item class, with roll chances
    Mods {
        class: String,
        #[command(flatten)]
        pool: PoolArgs,
        #[command(flatten)]
        filter: Filter,
    },
    /// Summarise an item class per modifier family, with roll chances
    Families {
        class: String,
        #[command(flatten)]
        pool: PoolArgs,
        #[command(flatten)]
        filter: Filter,
    },
    /// Search all item classes by stat text, modifier name or family
    Search { text: String },
    /// Show every tier of a family, side by side for all item classes
    Compare { family: String },
    /// List tags, with modifier counts
    Tags { class: Option<String> },
    /// List the source files and their notes
    Sources,
    /// Report suspicious data, such as placeholder weights
    Check,
    /// Run a read-only SQL query (the view `mods` has everything joined)
    Sql { query: String },
}

/// Which modifiers can roll. These options change the chances.
#[derive(Args)]
struct PoolArgs {
    /// Item level: modifiers above it cannot roll
    #[arg(long, default_value_t = 82)]
    ilvl: u32,
    /// Minimum modifier level, e.g. 50 for a Perfect Exalted Orb
    #[arg(long, default_value_t = 0)]
    min_level: u32,
    /// Weight for normal modifiers whose PoE2DB weight is only a placeholder
    #[arg(long, default_value_t = 1000.0)]
    unknown_weight: f64,
}

/// Which modifiers to print. These options do not change the chances.
#[derive(Args)]
struct Filter {
    #[arg(long, value_enum, default_value_t = Section::Normal)]
    section: Section,
    #[arg(long, value_enum)]
    side: Option<Side>,
    /// Part of the family name
    #[arg(long)]
    family: Option<String>,
    /// Exact tag, e.g. physical
    #[arg(long)]
    tag: Option<String>,
    /// Part of the stat text or modifier name
    #[arg(long)]
    text: Option<String>,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Section {
    Normal,
    Desecrated,
    Essence,
    #[value(name = "perfect_essence")]
    PerfectEssence,
    Corrupted,
    /// From Bloodmarks
    Bloodforged,
    All,
}

#[derive(Clone, Copy, ValueEnum)]
enum Side {
    Prefix,
    Suffix,
    Implicit,
}

fn value_name<T: ValueEnum>(v: T) -> String {
    v.to_possible_value().unwrap().get_name().to_string()
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(&cli) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: &Cli) -> Res<()> {
    let db = cli.db.clone().unwrap_or_else(poe_calc::moddata::repo_db);
    if let Command::Build { source } = &cli.command {
        let report = build::build(source, &db)?;
        for w in &report.warnings {
            eprintln!("note: {w}");
        }
        eprintln!("built {} with {} rows", db.display(), report.rows);
        return Ok(());
    }
    if !db.exists() {
        return Err(format!(
            "{} not found, run `moddb build <folder>` first",
            db.display()
        )
        .into());
    }
    let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let (table, footer) = match &cli.command {
        Command::Build { .. } => unreachable!(),
        Command::Classes => (
            query(
                &conn,
                "SELECT class, c.category, count(*) FILTER (WHERE section='normal' AND side='prefix') AS prefixes,
                        count(*) FILTER (WHERE section='normal' AND side='suffix') AS suffixes,
                        count(*) FILTER (WHERE section='desecrated') AS desecrated,
                        count(*) FILTER (WHERE section='essence') AS essence,
                        count(*) FILTER (WHERE section='perfect_essence') AS perfect_essence,
                        count(*) FILTER (WHERE section='corrupted') AS corrupted,
                        count(*) FILTER (WHERE section='bloodforged') AS bloodforged,
                        (SELECT count(*) FROM base_item b WHERE b.item_class_id = c.id) AS bases,
                        CASE c.solver WHEN 1 THEN 'yes' ELSE 'no' END AS solver
                 FROM mods JOIN item_class c ON c.name = class GROUP BY c.id ORDER BY c.id",
                &[],
            )?,
            String::new(),
        ),
        Command::Bases { class } => (
            query(
                &conn,
                "SELECT b.name, b.level, b.max_quality AS quality, b.max_prefixes AS prefixes,
                        b.max_suffixes AS suffixes, replace(b.implicits, char(10), ', ') AS implicits,
                        CASE b.rare_only WHEN 1 THEN 'yes' ELSE 'no' END AS rare_only, b.unsupported
                 FROM base_item b JOIN item_class c ON c.id = b.item_class_id WHERE c.name = ?1
                 ORDER BY b.position",
                &[&find_class(&conn, class)?],
            )?,
            String::new(),
        ),
        Command::Mods { class, pool, filter } => mods(&conn, class, pool, filter)?,
        Command::Families { class, pool, filter } => families(&conn, class, pool, filter)?,
        Command::Search { text } => (
            query(
                &conn,
                "SELECT class, section, side, family, level, weight, name, stat FROM mods
                 WHERE instr(lower(stat), lower(?1)) OR instr(lower(name), lower(?1)) OR instr(lower(family), lower(?1))
                 ORDER BY class, section, side, family, level",
                &[text],
            )?,
            String::new(),
        ),
        Command::Compare { family } => (compare(&conn, family)?, String::new()),
        Command::Tags { class } => {
            let class = class.as_deref().map(|c| find_class(&conn, c)).transpose()?.unwrap_or_default();
            (
                query(
                    &conn,
                    "SELECT t.tag, count(DISTINCT m.modifier_id) AS modifiers FROM mods m
                     JOIN modifier_tag t ON t.modifier_id = m.modifier_id
                     WHERE ?1 = '' OR m.class = ?1 GROUP BY t.tag ORDER BY modifiers DESC, t.tag",
                    &[&class],
                )?,
                String::new(),
            )
        }
        Command::Sources => (query(&conn, "SELECT file, replace(notes, char(10), ' ') AS notes FROM source ORDER BY file", &[])?, String::new()),
        Command::Check => (check(&conn)?, String::new()),
        Command::Sql { query: q } => (query(&conn, q, &[])?, String::new()),
    };
    let mut out = if cli.tsv {
        table.to_tsv()
    } else {
        table.to_text()
    };
    if !cli.tsv {
        out += &format!("\n{} rows. {footer}\n", table.rows.len());
    }
    match std::io::stdout().write_all(out.as_bytes()) {
        // The reader stopped early, e.g. `moddb ... | head`.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        r => Ok(r?),
    }
}

/// Run a query and turn the result into a table.
fn query(conn: &Connection, sql: &str, params: &[&String]) -> Res<Table> {
    let mut stmt = conn.prepare(sql)?;
    let mut table = Table::new(&stmt.column_names().collect::<Vec<_>>());
    let n = stmt.column_count();
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    while let Some(r) = rows.next()? {
        let cells = (0..n)
            .map(|i| {
                Ok(match r.get_ref(i)? {
                    ValueRef::Null => String::new(),
                    ValueRef::Integer(v) => v.to_string(),
                    ValueRef::Real(v) => v.to_string(),
                    ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                    ValueRef::Blob(b) => format!("<{} bytes>", b.len()),
                })
            })
            .collect::<rusqlite::Result<Vec<_>>>()?;
        table.rows.push(cells);
    }
    Ok(table)
}

/// Accepts any case, and the plural used on PoE2DB ("Crossbows").
fn find_class(conn: &Connection, name: &str) -> Res<String> {
    let found = conn
        .query_row(
            "SELECT name FROM item_class WHERE lower(name) = lower(?1) OR lower(name) || 's' = lower(?1)",
            [name],
            |r| r.get(0),
        )
        .optional()?;
    match found {
        Some(c) => Ok(c),
        None => {
            let known = query(conn, "SELECT name FROM item_class ORDER BY id", &[])?;
            let known: Vec<_> = known.rows.iter().map(|r| r[0].as_str()).collect();
            Err(format!("unknown item class '{name}' (known: {})", known.join(", ")).into())
        }
    }
}

struct Mod {
    section: String,
    side: String,
    family: String,
    level: u32,
    weight: f64,
    known: bool,
    name: String,
    stat: String,
    tags: Vec<String>,
}

/// Modifiers of a class that can roll at the given levels, with weights after `--unknown-weight`.
fn load_pool(conn: &Connection, class: &str, pool: &PoolArgs) -> Res<Vec<Mod>> {
    let mut stmt = conn.prepare(
        "SELECT section, side, family, level, weight, weight_known, name, stat, coalesce(tags, '') FROM mods
         WHERE class = ?1 AND level BETWEEN ?2 AND ?3 ORDER BY section, side, family, level, name",
    )?;
    let rows = stmt.query_map((class, pool.min_level, pool.ilvl), |r| {
        Ok(Mod {
            section: r.get(0)?,
            side: r.get(1)?,
            family: r.get(2)?,
            level: r.get(3)?,
            weight: r.get(4)?,
            known: r.get(5)?,
            name: r.get(6)?,
            stat: r.get(7)?,
            tags: r
                .get::<_, String>(8)?
                .split('|')
                .map(str::to_string)
                .collect(),
        })
    })?;
    let mut mods = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    for m in mods
        .iter_mut()
        .filter(|m| m.section == "normal" && !m.known)
    {
        m.weight = pool.unknown_weight;
    }
    Ok(mods)
}

impl Filter {
    fn matches(&self, m: &Mod) -> bool {
        let has = |hay: &str, needle: &str| hay.to_lowercase().contains(&needle.to_lowercase());
        (self.section == Section::All || value_name(self.section) == m.section)
            && self.side.is_none_or(|s| value_name(s) == m.side)
            && self.family.as_ref().is_none_or(|f| has(&m.family, f))
            && self.tag.as_ref().is_none_or(|t| m.tags.contains(t))
            && self
                .text
                .as_ref()
                .is_none_or(|t| has(&m.stat, t) || has(&m.name, t))
    }
}

/// Total normal weight per side: the denominators of the roll chances on an empty item.
struct Totals {
    prefix: f64,
    suffix: f64,
}

impl Totals {
    fn new(mods: &[Mod]) -> Self {
        let sum = |side: &str| {
            mods.iter()
                .filter(|m| m.section == "normal" && m.side == side)
                .map(|m| m.weight)
                .sum()
        };
        Totals {
            prefix: sum("prefix"),
            suffix: sum("suffix"),
        }
    }

    /// (% of the side, % of the whole pool), for normal modifiers only.
    fn chances(&self, section: &str, side: &str, weight: f64) -> [String; 2] {
        if section != "normal" {
            return [String::new(), String::new()];
        }
        let side_total = if side == "prefix" {
            self.prefix
        } else {
            self.suffix
        };
        [side_total, self.prefix + self.suffix].map(|t| {
            if t > 0.0 {
                format!("{:.2}", 100.0 * weight / t)
            } else {
                String::new()
            }
        })
    }

    fn footer(&self, class: &str, pool: &PoolArgs) -> String {
        format!(
            "{class}, ilvl {}, min modifier level {}. Total weight: prefix {}, suffix {}.\n\
             % side and % pool are the chances for the next normal modifier on an empty item. ? = weight unknown on PoE2DB.",
            pool.ilvl, pool.min_level, self.prefix, self.suffix
        )
    }
}

fn mods(conn: &Connection, class: &str, pool: &PoolArgs, filter: &Filter) -> Res<(Table, String)> {
    let class = find_class(conn, class)?;
    let mods = load_pool(conn, &class, pool)?;
    let totals = Totals::new(&mods);
    let mut t = Table::new(&[
        "section", "side", "family", "level", "weight", "% side", "% pool", "name", "stat",
    ]);
    for m in mods.iter().filter(|m| filter.matches(m)) {
        let [side, all] = totals.chances(&m.section, &m.side, m.weight);
        let weight = format!("{}{}", m.weight, if m.known { "" } else { "?" });
        t.rows.push(vec![
            m.section.clone(),
            m.side.clone(),
            m.family.clone(),
            m.level.to_string(),
            weight,
            side,
            all,
            m.name.clone(),
            m.stat.clone(),
        ]);
    }
    Ok((t, totals.footer(&class, pool)))
}

fn families(
    conn: &Connection,
    class: &str,
    pool: &PoolArgs,
    filter: &Filter,
) -> Res<(Table, String)> {
    let class = find_class(conn, class)?;
    let mods = load_pool(conn, &class, pool)?;
    let totals = Totals::new(&mods);
    let mut groups: BTreeMap<(&str, &str, &str), Vec<&Mod>> = BTreeMap::new();
    for m in mods.iter().filter(|m| filter.matches(m)) {
        groups
            .entry((&m.section, &m.side, &m.family))
            .or_default()
            .push(m);
    }
    let mut groups: Vec<_> = groups
        .into_iter()
        .map(|(k, v)| (k, v.iter().map(|m| m.weight).sum::<f64>(), v))
        .collect();
    groups.sort_by(|a, b| {
        (a.0.0, a.0.1)
            .cmp(&(b.0.0, b.0.1))
            .then(b.1.total_cmp(&a.1))
    });
    let mut t = Table::new(&[
        "section",
        "side",
        "family",
        "tiers",
        "levels",
        "weight",
        "% side",
        "% pool",
        "best tier",
    ]);
    for ((section, side, family), weight, v) in groups {
        let [s, all] = totals.chances(section, side, weight);
        let (lo, hi) = (v.first().unwrap(), v.last().unwrap());
        let mark = if v.iter().all(|m| m.known) { "" } else { "?" };
        let levels = if lo.level == hi.level {
            lo.level.to_string()
        } else {
            format!("{}-{}", lo.level, hi.level)
        };
        t.rows.push(vec![
            section.into(),
            side.into(),
            family.into(),
            v.len().to_string(),
            levels,
            format!("{weight}{mark}"),
            s,
            all,
            hi.stat.clone(),
        ]);
    }
    Ok((t, totals.footer(&class, pool)))
}

/// One row per tier, one weight column per item class.
fn compare(conn: &Connection, family: &str) -> Res<Table> {
    let data = query(
        conn,
        "SELECT DISTINCT m.modifier_id, m.class, m.side, m.level, m.weight, m.name, m.stat, m.section FROM mods m
         JOIN modifier_family f ON f.modifier_id = m.modifier_id
         WHERE lower(f.family) = lower(?1) ORDER BY m.section, m.side, m.level, m.name, m.stat",
        &[&family.to_string()],
    )?;
    if data.rows.is_empty() {
        return Err(format!("unknown family '{family}' (find names with `moddb search`)").into());
    }
    let mut classes: Vec<&String> = data.rows.iter().map(|r| &r[1]).collect();
    classes.sort();
    classes.dedup();
    let mut header = vec!["section", "side", "level", "name", "stat"];
    header.extend(classes.iter().map(|c| c.as_str()));
    let mut t = Table::new(&header);
    let mut last_id = None;
    for r in &data.rows {
        if last_id != Some(&r[0]) {
            last_id = Some(&r[0]);
            let mut row = vec![
                r[7].clone(),
                r[2].clone(),
                r[3].clone(),
                r[5].clone(),
                r[6].clone(),
            ];
            row.resize(header.len(), "-".into());
            t.rows.push(row);
        }
        let col = 5 + classes.iter().position(|c| *c == &r[1]).unwrap();
        t.rows.last_mut().unwrap()[col] = r[4].clone();
    }
    Ok(t)
}

fn check(conn: &Connection) -> Res<Table> {
    query(
        conn,
        "SELECT class, family, 'placeholder weight on ' || count(*) || ' normal tier(s)' AS issue
           FROM mods WHERE section = 'normal' AND NOT weight_known GROUP BY class, family
         UNION ALL
         SELECT class, family, 'normal family on both sides'
           FROM mods WHERE section = 'normal' GROUP BY class, family HAVING count(DISTINCT side) > 1
         UNION ALL
         SELECT class, family, 'two normal tiers with modifier level ' || level
           FROM mods WHERE section = 'normal' GROUP BY class, family, level HAVING count(*) > 1
         UNION ALL
         SELECT class, family, 'desecrated modifier without a Lich: ' || name
           FROM mods WHERE section = 'desecrated' AND lich IS NULL
         ORDER BY 1, 3, 2",
        &[],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use poe_calc::data::ModPool;
    use poe_calc::moddata::{ModData, repo_db};
    use poe_calc::problem::ItemClass;

    fn import_text(class: &str, text: &str) -> Res<(Connection, build::Report)> {
        let mut conn = Connection::open_in_memory()?;
        build::create_schema(&conn)?;
        let mut report = build::Report {
            rows: 0,
            warnings: vec![],
        };
        let tx = conn.transaction()?;
        build::import(&tx, class, "test.tsv", text, &mut report)?;
        tx.commit()?;
        Ok((conn, report))
    }

    const HEAD: &str = "# note\nside\tfamily\tlevel\tweight\tname\tstat\ttags\n";
    const POOL: PoolArgs = PoolArgs {
        ilvl: 82,
        min_level: 0,
        unknown_weight: 1000.0,
    };

    /// The chances shown here must be those of the pool that the solver uses, unknown weights
    /// included.
    #[test]
    fn matches_solver_pool() {
        let path = repo_db();
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let db = ModData::open(&path).unwrap();
        for class in ["crossbow", "quiver", "boots_str", "amulet"] {
            let solver = ModPool::from_rows(&db.rows(class).unwrap()).unwrap();
            let mods = load_pool(&conn, class, &PoolArgs { ilvl: 100, ..POOL }).unwrap();
            let mods: Vec<_> = mods.iter().filter(|m| m.section == "normal").collect();
            assert_eq!(
                mods.len(),
                solver.groups.iter().map(|g| g.tiers.len()).sum::<usize>()
            );
            for g in &solver.groups {
                for t in &g.tiers {
                    let same = |m: &&&Mod| {
                        (&m.family, m.level, m.weight, &m.name, &m.stat)
                            == (&g.families[0], t.level, t.weight, &t.name, &t.stat)
                    };
                    assert_eq!(
                        mods.iter().filter(same).count(),
                        1,
                        "{} {}",
                        g.name,
                        t.level
                    );
                }
            }
        }
    }

    /// Every class in the database can be loaded, and its names are unambiguous.
    #[test]
    fn all_classes_load() {
        let path = repo_db();
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let db = ModData::open(&path).unwrap();
        let classes = db.solver_classes().unwrap();
        assert_eq!(classes.len(), 65);
        let mut categories: Vec<&str> = classes.iter().map(|c| c.category.as_str()).collect();
        categories.dedup();
        let count = categories.len();
        categories.sort_unstable();
        categories.dedup();
        assert_eq!(categories.len(), count, "a category is split up");
        let equivalents = db.equivalents().unwrap();
        for info in classes {
            let id = info.id.clone();
            let materials = if info.category == "Jewels" {
                (1, 1)
            } else {
                (2, 3)
            };
            assert_eq!((info.bones.len(), info.forgemarks.len()), materials, "{id}");
            assert!(!db.bases(&id).unwrap().is_empty(), "{id}");
            let class = ItemClass::from_rows(info, &db.rows(&id).unwrap(), &equivalents).unwrap();
            let mut names: Vec<&str> = class.pool.groups.iter().map(|g| g.name.as_str()).collect();
            names.sort_unstable();
            assert!(names.windows(2).all(|w| w[0] != w[1]), "{id}");
        }
        let all = query(&conn, "SELECT name FROM item_class", &[]).unwrap();
        assert_eq!(all.rows.len(), 81);
        for class in all.rows.iter().flatten() {
            assert!(!db.rows(class).unwrap().is_empty());
            assert!(!db.bases(class).unwrap().is_empty());
        }
    }

    #[test]
    fn ring_bases() {
        let bases = ModData::open(&repo_db()).unwrap().bases("ring").unwrap();
        let limits = |name: &str| {
            let b = bases.iter().find(|b| b.name == name).unwrap();
            let slots = (b.max_prefixes, b.max_suffixes);
            (b.max_quality, slots, b.rare_only)
        };
        assert_eq!(limits("Iron Ring"), (20, (3, 3), false));
        assert_eq!(limits("Breach Ring"), (40, (3, 3), false));
        assert_eq!(limits("Refined Breach Ring"), (45, (3, 3), false));
        assert_eq!(limits("Penumbra Ring"), (20, (5, 1), true));
        assert_eq!(limits("Tenebrous Ring"), (20, (1, 5), true));
        let amulets = ModData::open(&repo_db()).unwrap().bases("amulet").unwrap();
        assert_eq!(amulets.iter().filter(|b| b.rare_only).count(), 7);
        let limits = |name: &str| {
            let b = amulets.iter().find(|b| b.name == name).unwrap();
            (b.max_prefixes, b.max_suffixes, b.rare_only)
        };
        assert_eq!(limits("Twisted Amulet"), (2, 3, false));
        assert_eq!(limits("Absent Amulet"), (2, 2, true));
        // Not as in the export, see NEW_LIMITS.
        assert_eq!(limits("Distorted Amulet"), (3, 2, false));
    }

    /// Flesh Catalysts enhance both life prefixes of amulets. Spirit has no tag, so no catalyst does.
    #[test]
    fn catalysts_on_amulets() {
        let conn =
            Connection::open_with_flags(repo_db(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let catalysts = |family: &str| -> Vec<String> {
            let sql = "SELECT DISTINCT c.name FROM mods m
                 JOIN modifier_tag t ON t.modifier_id = m.modifier_id JOIN catalyst c ON c.tag = t.tag
                 WHERE m.class = 'amulet' AND m.section = 'normal' AND m.family = ?1";
            let table = query(&conn, sql, &[&family.to_string()]).unwrap();
            table.rows.into_iter().flatten().collect()
        };
        assert_eq!(catalysts("IncreasedLife"), ["Flesh Catalyst"]);
        assert_eq!(catalysts("MaximumLifeIncreasePercent"), ["Flesh Catalyst"]);
        assert!(catalysts("BaseSpirit").is_empty());
    }

    /// From a folder outside the repository to what the solver reads.
    #[test]
    fn build_keeps_order_and_materials() {
        let dir = std::env::temp_dir().join(format!("moddb_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |f: &str, t: &str| std::fs::write(dir.join(f), t).unwrap();
        // Both classes share A, but in another order.
        let a = "prefix\tA\t1\t100\ta\ts\tlife\n";
        let b = "prefix\tB\t1\t1\tb\ts\t\n";
        write("x_mods_poe2db.tsv", &format!("{HEAD}{a}{b}"));
        write("y_mods_poe2db.tsv", &format!("{HEAD}{b}{a}"));
        write(
            "y_special_mods_poe2db.tsv",
            "section\tside\tfamily\tlevel\tweight\tname\tstat\ttags\nessence\tprefix\tA\t1\t0\tE\ts\t\n",
        );
        let classes =
            "# c\nclass\t...\ny\t\tY\tC\tyes\tb0\tb1\tf0\tf1\tf2\nx\t\tX\tC\tyes\tb0\t\t\t\t\n";
        write("item_classes.tsv", classes);
        let path = dir.join("out.sqlite");
        write("catalysts.tsv", "catalyst\ttag\nCat\tlfe\n");
        assert!(build::build(&dir, &path).is_err(), "no mod has this tag");
        write("catalysts.tsv", "catalyst\ttag\nCat\tlife\n");
        build::build(&dir, &path).unwrap();
        {
            let db = ModData::open(&path).unwrap();
            let info = db.solver_classes().unwrap();
            assert_eq!([&info[0].id, &info[1].id], ["y", "x"]);
            assert_eq!(info[0].forgemarks, ["f0", "f1", "f2"]);
            assert_eq!(info[1].bones, ["b0"]);
            assert!(info[1].forgemarks.is_empty());
            assert!(db.bases("x").unwrap().is_empty());
            assert_ne!(info[0].fingerprint, info[1].fingerprint);
            let families =
                |c| -> Vec<String> { db.rows(c).unwrap().into_iter().map(|r| r.family).collect() };
            assert_eq!(families("x"), ["A", "B"]);
            assert_eq!(families("y"), ["B", "A", "A"]);
        }
        // A class without mods is a mistake in the folder; the old database stays.
        write("item_classes.tsv", &classes.replace("x\t\tX", "z\t\tZ"));
        assert!(build::build(&dir, &path).is_err());
        assert_eq!(
            ModData::open(&path)
                .unwrap()
                .solver_classes()
                .unwrap()
                .len(),
            2
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// From `extra_mods.tsv`: outdated values and essences are replaced, the rest stays.
    #[test]
    fn extra_rows_replace_the_exports() {
        let db = ModData::open(&repo_db()).unwrap();
        let stats = |class: &str, name: &str, family: &str| -> Vec<(String, u32, String)> {
            let rows = db.rows(class).unwrap().into_iter();
            rows.filter(|r| r.name == name && r.family == family)
                .map(|r| (r.side, r.level, r.stat))
                .collect()
        };
        let sorcery = stats(
            "staff_fire",
            "Perfect Essence of Sorcery",
            "IncreaseSocketedGemLevel",
        );
        let expected = "+3 to Level of all Spell Skills".to_string();
        assert_eq!(sorcery, [("prefix".to_string(), 72, expected)]);
        assert_eq!(stats("ring", "", "FireDamagePercentage").len(), 6);
        assert_eq!(stats("belt", "Kurgal's", "FlaskChargesUsed").len(), 1);
        assert_eq!(stats("belt", "Ulaman's", "FlaskChargesUsed").len(), 1);
        let breach = stats("ring", "Essence of the Breach", "LocalMaximumQuality");
        assert_eq!(breach[0].1, 72);
    }

    #[test]
    fn repeated_rows() {
        let row = "prefix\tA\t1\t100\tn\ts\t\n";
        let (_, report) = import_text("x", &format!("{HEAD}{row}{row}")).unwrap();
        assert_eq!((report.rows, report.warnings.len()), (1, 1));
        assert!(import_text("x", &format!("{HEAD}{row}prefix\tA\t1\t200\tn\ts\t\n")).is_err());
    }

    #[test]
    fn chances_follow_levels_and_unknown_weight() {
        let rows = "prefix\tA\t1\t100\ta1\ts\tt\nprefix\tA\t60\t100\ta2\ts\tt\nprefix\tB\t50\t1\tb\ts\t\nsuffix\tC\t83\t500\tc\ts\t\n";
        let (conn, _) = import_text("x", &format!("{HEAD}{rows}")).unwrap();
        let total = |p: PoolArgs| Totals::new(&load_pool(&conn, "x", &p).unwrap());
        let t = total(POOL);
        assert_eq!((t.prefix, t.suffix), (1200.0, 0.0));
        assert_eq!(
            total(PoolArgs {
                min_level: 50,
                unknown_weight: 300.0,
                ..POOL
            })
            .prefix,
            400.0
        );
        assert_eq!(t.chances("normal", "prefix", 100.0)[0], "8.33");
        assert_eq!(t.chances("essence", "prefix", 0.0)[0], "");
    }

    #[test]
    fn shared_modifier_stored_once_with_class_weights() {
        let mut conn = Connection::open_in_memory().unwrap();
        build::create_schema(&conn).unwrap();
        let mut report = build::Report {
            rows: 0,
            warnings: vec![],
        };
        let tx = conn.transaction().unwrap();
        for (class, w) in [("x", 100), ("y", 200)] {
            build::import(
                &tx,
                class,
                class,
                &format!("{HEAD}prefix\tA+B\t1\t{w}\tn\ts\t\n"),
                &mut report,
            )
            .unwrap();
        }
        tx.commit().unwrap();
        let t = compare(&conn, "b").unwrap();
        assert_eq!(
            t.rows,
            vec![vec!["normal", "prefix", "1", "n", "s", "100", "200"]]
        );
    }
}
