//! Saved targets and solutions.

use super::*;

#[test]
fn a_target_is_kept_until_it_is_solved() {
    let dir = std::env::temp_dir().join(format!("poe_calc_target_test_{}", std::process::id()));
    let cache = Cache { dir: dir.clone() };
    assert!(cache.targets().is_empty());
    let (a, b) = (&problems()[0], &problems()[1]);
    let path = cache.save_target(a).unwrap();
    // The same target again is no second one.
    assert_eq!(cache.save_target(a).unwrap(), path);
    cache.save_target(b).unwrap();
    assert_eq!(cache.targets().len(), 2);
    // A target is no solution.
    assert!(cache.find(a, data()).is_none());
    cache.remove_target(b);
    let left = cache.targets();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].0, path);
    assert_eq!(left[0].1.normalized(), a.normalized());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_solution_survives_the_cache() {
    let p = &problems()[0];
    let dir = std::env::temp_dir().join(format!("poe_calc_cache_test_{}", std::process::id()));
    let cache = Cache { dir: dir.clone() };
    assert!(cache.find(p, data()).is_none());
    let b = bench(p);
    let path = cache.store(&b.solution, data()).unwrap();
    assert_eq!(cache.find(p, data()).as_ref(), Some(&path));
    let loaded = Solution::load(&path).unwrap();
    // Same advice after a round trip, for items on and off the plan.
    let mut rng = Rng(5);
    let mut it = Item::base();
    for _ in 0..300 {
        let s = b.state(&it);
        assert_eq!(loaded.lookup(&b.model, &s), b.solution.lookup(&b.model, &s));
        let usable: Vec<usize> = (0..b.recipes.len()).filter(|&a| b.usable(&it, a)).collect();
        it = if usable.is_empty() {
            Item::base()
        } else {
            random_result(&b, &it, usable[rng.below(usable.len())], &mut rng)
        };
    }
    let list = cache.list(data());
    assert!(list.len() == 1 && list[0].status == Status::Current);
    // A damaged file is an error, not a crash.
    let bytes = std::fs::read(&path).unwrap();
    for n in [0, 10, 100, bytes.len() / 2, bytes.len() - 1] {
        std::fs::write(&path, &bytes[..n]).unwrap();
        assert!(Solution::load(&path).is_err(), "{n} bytes");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A solution from before similar mods were only counted still belongs to a model that tells them
/// apart, and stays valid.
#[test]
fn older_solutions_tell_similar_mods_apart() {
    let mut p = many_alternatives();
    p.methods = Methods::default();
    p.lines[0].count = 2;
    p.lines[1].count = 1;
    let class = data().class(&p.class).unwrap();
    let key = p.key(data()).unwrap();
    assert!(key.contains(SIMILAR_RULE));
    let tuning = Tuning {
        max_kinds: None,
        ..p.tuning(class)
    };
    let s = solve_with(data(), &p, &tuning, Arc::new(Control::default())).unwrap();
    let mut old = Solution::new(&s, data(), 0.0).unwrap();
    Arc::get_mut(&mut old.header).unwrap().key = key.replace(SIMILAR_RULE, "");
    let old = Arc::new(old);
    let m = old.model(data()).unwrap();
    for (state, cost) in s.mdp.states.iter().zip(&s.values) {
        assert_eq!(m.project(state.clone()), *state);
        let found = old.lookup(&m, state).unwrap().0;
        assert!((found - cost).abs() <= 1e-6 * cost);
    }
    let dir = std::env::temp_dir().join(format!("poe_calc_similar_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    old.save(&dir.join("old.solution")).unwrap();
    let list = Cache { dir: dir.clone() }.list(data());
    std::fs::remove_dir_all(dir).unwrap();
    assert!(list.len() == 1 && list[0].status == Status::Current);
}

/// New prices may make the solver offer other essences and omens. The old plan must stay usable.
#[test]
fn a_solution_outlives_its_prices() {
    let p = &problems()[0];
    let b = bench(p);
    let dir = std::env::temp_dir().join(format!("poe_calc_price_test_{}", std::process::id()));
    let cache = Cache { dir: dir.clone() };
    cache.store(&b.solution, data()).unwrap();
    let mut prices = data().prices.clone();
    let all: Vec<(String, f64)> = prices.iter().map(|(n, x)| (n.to_string(), x)).collect();
    // Turn the order of all prices around.
    all.iter().for_each(|(n, x)| prices.set(n, 1000.0 / x));
    let new = data().with_prices(prices, "new".into());
    assert!(cache.find(p, &new).is_none());
    let list = cache.list(&new);
    assert!(list.len() == 1 && list[0].status == Status::OtherPrices);
    let header = &list[0].header;
    let names = |d: &GameData| -> Vec<String> {
        let list = header.problem.recipes(d).unwrap();
        list.into_iter().map(|r| r.action.name).collect()
    };
    assert_eq!(names(&header.data(&new)), header.actions);
    std::fs::remove_dir_all(&dir).unwrap();
}
