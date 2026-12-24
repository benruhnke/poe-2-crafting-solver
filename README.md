# PoE 2 crafting solver

Finds the cheapest way to craft an item in Path of Exile 2, and helps to follow it step by step.

```
cargo run --release -p poe_gui
```

Everything the app needs is in this repository:

- `data/mods.sqlite`: the modifier database. Generated, never edit it by hand.
- `data/prices/`: fixed price lists. The tests and the samples (`--bin crossbow`, `--bin boots_str`) use them, and the app until its first download.
- `cache/` (not in git): solutions, craft progress and the downloaded prices (`prices.json`).

## Prices

The app gets the prices of the current league from [poe.ninja](https://poe.ninja/docs/api). At the start it asks on its own if there was no download within the last day, and otherwise only with "Get new prices", at most once an hour. If that fails, it keeps the prices it has.

A solution keeps the prices it was solved with. After a price change it can still be opened and used to craft along; the list says that it was solved with other prices.

poe.ninja asks clients to name a contact. If you set the environment variable `POE_NINJA_CONTACT`, it is sent with each request. Otherwise none is.

## Modifier database

```
cargo run --release --bin moddb -- build <folder>
cargo run --release --bin moddb -- families crossbow --ilvl 82 --min-level 50
cargo run --release --bin moddb -- --help
```

`build` replaces `data/mods.sqlite` (or the file given with `--db`). The source files are not in this repository; the folder can be anywhere. It needs:

- `<class>_mods_poe2db.tsv`: the normal pool.
- `<class>_special_mods_poe2db.tsv`: optional, with desecrated, essence, perfect_essence and corrupted mods.
- `item_classes.tsv`: the classes the app offers, with their bones and Forgemarks.
- `catalysts.tsv`: the modifier tag that each jewellery catalyst enhances.

## Tests

```
cargo test --release
cargo test --release --test problem -- --ignored    # sample costs, some minutes
cargo test --release --lib -- --ignored             # asks poe.ninja
```

Raise `SOLVER_VERSION` in `src/problem.rs` when a change to the model or the solver can change a result.
