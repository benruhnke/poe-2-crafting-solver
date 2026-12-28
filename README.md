# PoE 2 crafting solver

Finds the cheapest way to craft an item in Path of Exile 2, and helps to follow it step by step.

```
cargo run --release -p poe_gui
```

Everything the app needs is in this repository:

- `data/mods.sqlite`: the modifier database. Generated, never edit it by hand.
- `data/assets/`: pictures of the currencies, named after them. `data/load_assets.py` downloads them from poe.ninja. Without the folder, the app shows text only.
- `data/prices/`: fixed price lists. The tests and the samples (`--bin crossbow`, `--bin boots_str`) use them, and the app until its first download.
- `data/trade/stats.tsv`: which filter of the trade site belongs to which modifier. `data/load_trade_stats.py` makes it from the data of [Exiled Exchange 2](https://github.com/Kvan7/Exiled-Exchange-2) (MIT licence, included in the folder). Run it again after a patch with new modifiers.
- `i18n/en.toml`: the texts of the app. Edit it and restart the app to see the changes, without a new build. If something is wrong with the file, the app says so at the top.
- `cache/` (not in git): solutions, targets that aren't solved yet, craft progress, which solutions are collapsed in the list, the chosen league and the downloaded prices.

## Prices

The app gets the prices and the list of leagues from [poe.ninja](https://poe.ninja/docs/api). It uses the current challenge league until you choose another one next to the prices. Leagues with too little trade can't be chosen, because most prices are missing there. At the start it asks on its own if there was no download within the last day, and otherwise only with "Get new prices", at most once an hour. If that fails, it keeps the prices it has.

The price of a base is a fixed one, unless you turn on "The price rises" below it. Then the solver also needs the number of bases on the market and the price of the 50th cheapest. It assumes the same percentage more for each base up to the 50th and the same amount more after it, and it plans differently for every number of bases already used (`src/rising.rs`). Craft along counts the bases you use.

A solution keeps the prices it was solved with. After a price change it can still be opened and used to craft along; the list says that it was solved with other prices.

poe.ninja asks clients to name a contact. If you set the environment variable `POE_NINJA_CONTACT`, it is sent with each request. Otherwise none is.

## Trade site

The "Trade" buttons next to the items worth buying open a search on the [trade site](https://www.pathofexile.com/trade2/search/poe2) in the chosen league: the wanted modifiers at the lowest good values, the rarity, the item level, the base if one was chosen, and at most as many modifiers as the column says. Further fractured modifiers are only accepted if they are wanted ones. The "Trade" button next to the base searches for the base that a craft starts with, at the wanted item level; on the Overview, you can switch to any other base that has the same solution. The app only makes the link and never asks the site itself. The list of leagues of the official API can't be used, because it is only open to registered servers and not to desktop programs.

## Samples

`--bin crossbow`, `--bin boots_str` and `--bin amulet` solve the targets from the research notes. `--bin lock` shows up to which price Hinekora's Lock pays off, and solves with the prices given in Div: `cargo run --release --bin lock -- "six mods" 395 200`. `--bin scaling` shows how the model grows with "k of n" targets, and what it costs to only count similar mods: `cargo run --release --bin scaling -- ed 400,all 3/5 1/2`.

## Modifier database

```
cargo run --release --bin moddb -- build <folder>
cargo run --release --bin moddb -- families crossbow --ilvl 82 --min-level 50
cargo run --release --bin moddb -- --help
```

`build` replaces `data/mods.sqlite` (or the file given with `--db`). The source files are not in this repository; the folder can be anywhere. It needs:

- `item_classes.tsv`: all item classes, with their category, bones and Forgemarks, and whether the app offers them.
- `coe.json`: the data export of Craft of Exile. It has the base items, and the modifiers of every class without files of its own.
- `<class>_mods_poe2db.tsv` (normal pool) and `<class>_special_mods_poe2db.tsv` (desecrated, essence, perfect_essence and corrupted mods): optional, used instead of the export.
- `desecrated_lich.tsv` and `extra_mods.tsv`: optional, fill gaps in the export.
- `liquid_emotions.tsv`: optional, what liquid emotions add to jewels.
- `bloodforged_mods.tsv`: optional, the modifiers from Bloodmarks of all classes.
- `rune_mods.tsv`: optional, the modifiers that Thrud's Might and similar runes add.
- `mod_equivalents.tsv`: optional, what fluxes and the runes of Aldur turn a modifier into.
- `catalysts.tsv`: the modifier tag that each jewellery catalyst enhances.

`moddb bases <class>` lists the base items. A base that crafts differently from what the solver assumes has the reason in the column `unsupported`.

## Tests

```
cargo test --release
cargo test --release --test problem -- --ignored    # sample costs, some minutes
cargo test --release --lib -- --ignored             # asks poe.ninja
```

Raise `SOLVER_VERSION` in `src/problem/key.rs` when a change to the model or the solver can change a result.
