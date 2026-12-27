//! The league, its prices, and the download of newer ones.

use eframe::egui;
use poe_calc::prices::{MAX_AGE, PriceSet, leagues};
use poe_calc::tr;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc;

/// Saved in the cache, next to the prices.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// `None` for the current challenge league, also when a new one starts.
    chosen: Option<String>,
    leagues: Vec<String>,
}

struct Reply {
    /// Empty if poe.ninja did not answer.
    leagues: Vec<String>,
    prices: Result<PriceSet, String>,
}

struct Download {
    chosen: Option<String>,
    reply: mpsc::Receiver<Reply>,
}

pub struct Market {
    dir: PathBuf,
    pub set: PriceSet,
    /// All that poe.ninja has; the first one is the current challenge league.
    pub leagues: Vec<String>,
    chosen: Option<String>,
    /// Nothing was downloaded within `MAX_AGE` before the start.
    pub stale: bool,
    download: Option<Download>,
    /// Why the last download or its saving failed.
    pub error: Option<String>,
}

impl Market {
    pub fn new(dir: PathBuf) -> Market {
        let text = std::fs::read_to_string(dir.join("league.json")).ok();
        let saved: Option<Saved> = text.and_then(|t| serde_json::from_str(&t).ok());
        let saved = saved.unwrap_or_default();
        let mut market = Market {
            dir,
            set: PriceSet::built_in(),
            leagues: saved.leagues,
            chosen: saved.chosen,
            stale: true,
            download: None,
            error: None,
        };
        if let Some(set) = market.saved(&market.chosen) {
            market.stale = set.age() > MAX_AGE || market.leagues.is_empty();
            market.set = set;
        }
        market
    }

    /// Every league keeps its own prices.
    fn file(&self, chosen: &Option<String>) -> PathBuf {
        let name = chosen.as_ref().map_or("prices.json".into(), |league| {
            let safe = |c: char| if c.is_alphanumeric() { c } else { '_' };
            format!(
                "prices_{}.json",
                league.chars().map(safe).collect::<String>()
            )
        });
        self.dir.join(name)
    }

    fn saved(&self, chosen: &Option<String>) -> Option<PriceSet> {
        PriceSet::load(&self.file(chosen)).ok()
    }

    /// The league whose prices are on their way.
    pub fn downloading(&self) -> Option<&str> {
        let d = self.download.as_ref()?;
        let current = || {
            self.leagues
                .first()
                .map_or(tr!("prices.the_current_league"), |l| l)
        };
        Some(d.chosen.as_deref().unwrap_or_else(current))
    }

    /// Get new prices for the same league.
    pub fn refresh(&mut self, ctx: &egui::Context) {
        self.start(self.chosen.clone(), ctx);
    }

    /// Go to another league. True if its prices are there already; otherwise the league changes
    /// once they are.
    pub fn choose(&mut self, league: String, ctx: &egui::Context) -> bool {
        let chosen = (self.leagues.first() != Some(&league)).then(|| league.clone());
        match self.saved(&chosen) {
            Some(set) if set.league == league && set.age() <= MAX_AGE => {
                self.error = None;
                self.switch(set, chosen);
                true
            }
            _ => {
                self.start(chosen, ctx);
                false
            }
        }
    }

    fn switch(&mut self, set: PriceSet, chosen: Option<String>) {
        self.set = set;
        self.chosen = chosen;
        self.save();
    }

    fn save(&mut self) {
        let saved = Saved {
            chosen: self.chosen.clone(),
            leagues: self.leagues.clone(),
        };
        let text = serde_json::to_string_pretty(&saved).expect("plain text");
        if let Err(e) = std::fs::write(self.dir.join("league.json"), text) {
            self.error = Some(format!("{}: {e}", self.dir.display()));
        }
    }

    fn start(&mut self, chosen: Option<String>, ctx: &egui::Context) {
        if self.download.is_some() {
            return;
        }
        let (send, reply) = mpsc::channel();
        let last = self.saved(&chosen).unwrap_or_else(|| self.set.clone());
        let (league, ctx) = (chosen.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(match leagues() {
                Ok(leagues) => Reply {
                    prices: PriceSet::download(league.as_ref().unwrap_or(&leagues[0]), &last),
                    leagues,
                },
                Err(e) => Reply {
                    leagues: Vec::new(),
                    prices: Err(e),
                },
            });
            ctx.request_repaint();
        });
        self.download = Some(Download { chosen, reply });
        self.error = None;
    }

    /// True if other prices are in use now.
    pub fn poll(&mut self) -> bool {
        let Some(d) = &self.download else {
            return false;
        };
        let reply = match d.reply.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Reply {
                leagues: Vec::new(),
                prices: Err(tr!("prices.download_stopped").into()),
            },
        };
        let chosen = self.download.take().and_then(|d| d.chosen);
        if !reply.leagues.is_empty() {
            self.leagues = reply.leagues;
        }
        match reply.prices {
            Ok(set) => {
                self.error = set.save(&self.file(&chosen)).err();
                self.switch(set, chosen);
                true
            }
            Err(e) => {
                self.error = Some(e);
                // Older prices of a league are better than staying in another one.
                let older = self.saved(&chosen).filter(|_| chosen != self.chosen);
                let changed = older.is_some();
                match older {
                    Some(set) => self.switch(set, chosen),
                    None => self.save(),
                }
                changed
            }
        }
    }
}
