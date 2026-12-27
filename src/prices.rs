//! Current prices from poe.ninja, with a local cache.
//!
//! API: <https://poe.ninja/docs/api>. Its prices change about once an hour, and it asks clients to
//! make few requests. So the program asks at most once per `MIN_AGE`, and on its own only once
//! per `MAX_AGE`.

use crate::data::Prices;
use crate::problem::is_alloy;
use crate::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const API: &str = "https://poe.ninja/poe2/api/economy";
/// The categories with everything the solver can use.
const TYPES: [&str; 10] = [
    "Currency",
    "Ritual",
    "Essences",
    "Verisium",
    "Abyss",
    "Forgemarks",
    "Runes",
    "Breach",
    "Expedition",
    // Liquid emotions.
    "Delirium",
];
/// Asking again earlier gives the same prices.
pub const MIN_AGE: Duration = Duration::from_secs(3600);
/// Older prices are replaced without asking.
pub const MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// Snapshot used until the first download, and in tests. It has every item the solver needs.
const BUILT_IN: &str = include_str!("../data/prices/prices_poe_ninja_2026-12-23.tsv");
const BUILT_IN_TIME: u64 = 1_797_984_900;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PriceSet {
    pub league: String,
    /// Seconds since 1970.
    pub fetched: u64,
    /// In Exalted Orbs.
    pub prices: Prices,
    /// Items without a current price; they keep their last known one.
    pub old: Vec<String>,
}

impl PriceSet {
    pub fn built_in() -> PriceSet {
        PriceSet {
            league: "Conquerors of Wraeclast".into(),
            fetched: BUILT_IN_TIME,
            prices: Prices::from_tsv(BUILT_IN).expect("the built-in prices are readable"),
            old: Vec::new(),
        }
    }

    pub fn load(path: &Path) -> Result<PriceSet, String> {
        let err = |e: String| format!("{}: {e}", path.display());
        let text = std::fs::read_to_string(path).map_err(|e| err(e.to_string()))?;
        let mut set: PriceSet = serde_json::from_str(&text).map_err(|e| err(e.to_string()))?;
        // A list saved by an earlier version may lack items that this version needs.
        set.fill_gaps(&PriceSet::built_in())?;
        Ok(set)
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(err)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Write next to it first: an interrupted save must not leave half a file.
        let part = path.with_extension("part");
        std::fs::write(&part, text).map_err(err)?;
        std::fs::rename(&part, path).map_err(err)
    }

    pub fn age(&self) -> Duration {
        now().saturating_sub(Duration::from_secs(self.fetched))
    }

    pub fn label(&self) -> String {
        format!("poe.ninja, {}, {}", self.league, date(self.fetched))
    }

    /// The league in a `label`.
    pub fn league_of(label: &str) -> Option<&str> {
        let (league, _date) = label.strip_prefix("poe.ninja, ")?.rsplit_once(", ")?;
        Some(league)
    }

    /// Download the prices of a league. `last` fills the gaps: an item the solver needs may have no
    /// trades right now.
    pub fn download(league: &str, last: &PriceSet) -> Result<PriceSet, String> {
        let agent = agent();
        let mut prices = Prices::default();
        for t in TYPES {
            let o: Overview = get(
                &agent,
                &format!("{API}/exchange/current/overview"),
                &[("league", league), ("type", t)],
            )?;
            o.add_to(&mut prices)
                .map_err(|e| format!("poe.ninja, {t}: {e}"))?;
        }
        let mut set = PriceSet {
            league: league.into(),
            fetched: now().as_secs(),
            prices,
            old: Vec::new(),
        };
        set.fill_gaps(last)?;
        Ok(set)
    }

    /// Essences and alloys without a price are only left out by the solver, but it can't do without the rest.
    fn fill_gaps(&mut self, last: &PriceSet) -> Result<(), String> {
        let built_in = PriceSet::built_in().prices;
        let needed = built_in.iter().filter(|(n, _)| {
            !n.starts_with("Base:")
                && !is_alloy(n)
                && (!n.contains("Essence of") || *n == "Essence of the Abyss")
        });
        let mut total = 0;
        for (name, price) in needed {
            total += 1;
            if self.prices.get(name).is_err() {
                self.prices
                    .set(name, last.prices.get(name).unwrap_or(price));
                self.old.push(name.to_string());
            }
        }
        // Then something is wrong with the data, for example because the names have changed.
        if 2 * self.old.len() > total {
            return Err(tr!(
                "prices.few_prices",
                missing = self.old.len(),
                total = total,
                league = self.league
            ));
        }
        Ok(())
    }
}

/// The leagues with prices. The first one is the current challenge league, says the documentation.
pub fn leagues() -> Result<Vec<String>, String> {
    let all: Vec<League> = get(&agent(), &format!("{API}/leagues"), &[])?;
    if all.is_empty() {
        return Err(tr!("prices.no_league").into());
    }
    Ok(all.into_iter().map(|l| l.id).collect())
}

fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// "2026-12-23 00:15 UTC"
fn date(seconds: u64) -> String {
    let (days, s) = (seconds / 86_400, seconds % 86_400);
    // Days to a date, with years that begin in March (Howard Hinnant's `civil_from_days`).
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02} UTC",
        s / 3600,
        s % 3600 / 60
    )
}

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    // poe.ninja asks for a way to reach whoever runs the program. That is up to them.
    let mut name = format!("crafting-price-client/{}", env!("CARGO_PKG_VERSION"));
    if let Ok(contact) = std::env::var("POE_NINJA_CONTACT") {
        name += &format!(" (contact: {contact})");
    }
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(name)
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn get<T: serde::de::DeserializeOwned>(
    agent: &ureq::Agent,
    url: &str,
    query: &[(&str, &str)],
) -> Result<T, String> {
    let err = |e: ureq::Error| format!("poe.ninja: {e}");
    agent
        .get(url)
        .query_pairs(query.iter().copied())
        .call()
        .map_err(err)?
        .body_mut()
        .read_json()
        .map_err(err)
}

#[derive(Deserialize)]
struct League {
    id: String,
}

#[derive(Deserialize)]
struct Overview {
    core: Core,
    lines: Vec<Line>,
    #[serde(default)]
    items: Vec<Named>,
}

#[derive(Deserialize)]
struct Core {
    primary: String,
    /// Currency id to its amount per primary currency.
    rates: HashMap<String, f64>,
    #[serde(default)]
    items: Vec<Named>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    id: String,
    primary_value: Option<f64>,
}

#[derive(Deserialize)]
struct Named {
    id: String,
    name: String,
}

impl Overview {
    fn add_to(&self, prices: &mut Prices) -> Result<(), String> {
        let exalted = if self.core.primary == "exalted" {
            1.0
        } else {
            *self
                .core
                .rates
                .get("exalted")
                .ok_or("no Exalted Orb rate")?
        };
        let names: HashMap<&str, &str> = self
            .core
            .items
            .iter()
            .chain(&self.items)
            .map(|i| (i.id.as_str(), i.name.as_str()))
            .collect();
        for l in &self.lines {
            let price = l.primary_value.unwrap_or(0.0) * exalted;
            if let Some(name) = names.get(l.id.as_str())
                && price > 0.0
                && price.is_finite()
            {
                // Six digits, as poe.ninja has.
                let rounded = format!("{price:.5e}").parse().unwrap_or(price);
                prices.set(name, rounded);
            }
        }
        // The unit of all prices.
        prices.set("Exalted Orb", 1.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPLY: &str = r#"{
        "core": {"primary": "divine", "secondary": "chaos", "rates": {"exalted": 300.0, "chaos": 27.0},
                 "items": [{"id": "divine", "name": "Divine Orb"}, {"id": "exalted", "name": "Exalted Orb"}]},
        "lines": [{"id": "divine", "primaryValue": 1.0}, {"id": "exalted", "primaryValue": 0.003333},
                  {"id": "vaal", "primaryValue": 0.0123456789}, {"id": "none", "primaryValue": null},
                  {"id": "unnamed", "primaryValue": 1.0}],
        "items": [{"id": "vaal", "name": "Vaal Orb"}, {"id": "none", "name": "Not traded"}]}"#;

    #[test]
    fn replies_become_prices_in_exalted() {
        let mut p = Prices::default();
        let o: Overview = serde_json::from_str(REPLY).unwrap();
        o.add_to(&mut p).unwrap();
        let list: Vec<_> = p.iter().collect();
        assert_eq!(
            list,
            [
                ("Divine Orb", 300.0),
                ("Exalted Orb", 1.0),
                ("Vaal Orb", 3.7037)
            ]
        );
    }

    #[test]
    fn gaps_keep_the_last_price() {
        let mut last = PriceSet::built_in();
        last.prices.set("Omen of Light", 7.0);
        let mut new = PriceSet::built_in();
        new.prices = Prices::default();
        for (n, p) in last.prices.iter() {
            if !["Omen of Light", "Essence of Flames"].contains(&n) {
                new.prices.set(n, p + 1.0);
            }
        }
        new.fill_gaps(&last).unwrap();
        assert_eq!(new.old, ["Omen of Light"]);
        assert_eq!(new.prices.get("Omen of Light"), Ok(7.0));
        assert!(new.prices.get("Essence of Flames").is_err());
        // Nearly everything missing is an error, not a price list.
        new.prices = Prices::default();
        new.old.clear();
        assert!(new.fill_gaps(&last).is_err());
    }

    #[test]
    fn saved_prices_are_exactly_the_same() {
        let path = std::env::temp_dir().join(format!("prices_{}.json", std::process::id()));
        let mut set = PriceSet::built_in();
        set.prices.set("x", 0.1 + 0.2);
        set.prices.set("y", 1.0 / 3.0 * 306.4);
        set.save(&path).unwrap();
        assert_eq!(PriceSet::load(&path).unwrap(), set);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_label_names_the_league() {
        let set = PriceSet {
            league: "A, B".into(),
            ..PriceSet::built_in()
        };
        assert_eq!(PriceSet::league_of(&set.label()), Some("A, B"));
        assert_eq!(PriceSet::league_of("a file"), None);
    }

    #[test]
    fn dates() {
        assert_eq!(date(BUILT_IN_TIME), "2026-12-23 00:15 UTC");
        assert_eq!(date(951_827_640), "2000-02-29 12:34 UTC");
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
    }

    /// Asks poe.ninja: `cargo test --lib -- --ignored`.
    #[test]
    #[ignore = "needs the internet"]
    fn download() {
        let leagues = leagues().unwrap();
        println!("{leagues:?}");
        let set = PriceSet::download(&leagues[0], &PriceSet::built_in()).unwrap();
        println!("{}: {} prices", set.label(), set.prices.iter().count());
        println!("without a current price: {:?}", set.old);
        assert!(set.old.len() < 5);
        assert!(set.prices.get("Divine Orb").unwrap() > 1.0);
    }
}
