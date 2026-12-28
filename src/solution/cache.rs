//! The folder with solutions and unsolved targets.

use super::file::load_header;
use super::{Header, Solution};
use crate::problem::{BEST_TIER_RULE, GameData, Problem, SETS_RULE, SIDE_RULE, SIMILAR_RULE};
use std::path::PathBuf;

const EXTENSION: &str = "solution";

/// A problem without a solution yet.
const TARGET: &str = "target";

pub struct Cache {
    pub dir: PathBuf,
}

pub struct Entry {
    pub path: PathBuf,
    pub header: Header,
    pub status: Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Current,
    /// Only the prices have changed since: still a good plan, but the costs differ.
    OtherPrices,
    /// The mod data or the solver have changed since.
    Outdated,
}

impl Cache {
    pub fn path(&self, problem: &Problem, data: &GameData) -> Result<PathBuf, String> {
        Ok(self.dir.join(format!(
            "{}.{EXTENSION}",
            problem.file_stem(&problem.key(data)?)
        )))
    }

    /// The solution of exactly this problem, if it was solved with the same data and prices and
    /// isn't an old one with less in it. Solving again replaces that, and keeps the craft progress.
    pub fn find(&self, problem: &Problem, data: &GameData) -> Option<PathBuf> {
        let path = self.path(problem, data).ok()?;
        let header = load_header(&path)?;
        (header.finish && header.key == problem.key(data).ok()?).then_some(path)
    }

    pub fn store(&self, s: &Solution, data: &GameData) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        let path = self.path(&s.header.problem, data)?;
        s.save(&path)?;
        Ok(path)
    }

    fn target_path(&self, problem: &Problem) -> Result<PathBuf, String> {
        let text = serde_json::to_string(&problem.normalized()).map_err(|e| e.to_string())?;
        let name = format!("{}.{TARGET}", problem.file_stem(&text));
        Ok(self.dir.join(name))
    }

    /// Keep a problem before it is solved, so that it isn't lost if that doesn't work out.
    pub fn save_target(&self, problem: &Problem) -> Result<PathBuf, String> {
        let path = self.target_path(problem)?;
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        std::fs::create_dir_all(&self.dir).map_err(err)?;
        let text = serde_json::to_string_pretty(problem).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(err)?;
        Ok(path)
    }

    /// After it was solved.
    pub fn remove_target(&self, problem: &Problem) {
        if let Ok(path) = self.target_path(problem) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The problems saved by `save_target`, newest first.
    pub fn targets(&self) -> Vec<(PathBuf, Problem)> {
        let files = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut out: Vec<_> = files
            .filter_map(|f| {
                let path = f.path();
                if path.extension()? != TARGET {
                    return None;
                }
                let problem = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
                Some((f.metadata().ok()?.modified().ok()?, (path, problem)))
            })
            .collect();
        out.sort_by_key(|x| std::cmp::Reverse(x.0));
        out.into_iter().map(|x| x.1).collect()
    }

    /// All solutions, newest first.
    pub fn list(&self, data: &GameData) -> Vec<Entry> {
        let Ok(files) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<(std::time::SystemTime, Entry)> = files
            .filter_map(|f| {
                let f = f.ok()?;
                let path = f.path();
                if path.extension()? != EXTENSION {
                    return None;
                }
                let header = load_header(&path)?;
                // An older solution that tells more mods apart is as good.
                let same = |d: &GameData| {
                    let plain = |k: &str| {
                        let mut rules = vec![SIMILAR_RULE, SIDE_RULE, SETS_RULE];
                        // These orbs are slightly worse than was known, which doesn't matter
                        // to a plan without them.
                        let perfect = ["Transmutation", "Augmentation"];
                        let mut bought = header.overview.shopping.iter().map(|x| &x.item);
                        if !bought
                            .any(|i| perfect.iter().any(|p| *i == format!("Perfect Orb of {p}")))
                        {
                            rules.push(BEST_TIER_RULE);
                        }
                        rules.iter().fold(k.to_string(), |k, r| k.replace(r, ""))
                    };
                    let key = header.problem.key(d);
                    key.is_ok_and(|k| k == header.key || plain(&k) == plain(&header.key))
                };
                let status = if same(data) {
                    Status::Current
                } else if same(&header.data(data)) {
                    Status::OtherPrices
                } else {
                    Status::Outdated
                };
                Some((
                    f.metadata().ok()?.modified().ok()?,
                    Entry {
                        path,
                        header,
                        status,
                    },
                ))
            })
            .collect();
        out.sort_by_key(|x| std::cmp::Reverse(x.0));
        out.into_iter().map(|x| x.1).collect()
    }
}
