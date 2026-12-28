//! What a solution depends on.

use super::*;

#[test]
fn the_key_depends_on_what_matters() {
    let d = data("");
    let p = boots(NONE);
    let key = p.key(&d).unwrap();
    // The order of lines and mods does not matter.
    let mut q = p.clone();
    q.lines.reverse();
    q.lines[0].mods.reverse();
    assert_eq!(q.key(&d).unwrap(), key);
    // Prices of things the solver can't use don't matter, others do.
    let mut d2 = data("");
    d2.prices.set("Ancient Jawbone", 5.0);
    assert_eq!(p.key(&d2).unwrap(), key);
    d2.prices.set("Chaos Orb", 5.0);
    assert_ne!(p.key(&d2).unwrap(), key);
    for change in [
        Problem {
            base: None,
            base_price: 2.0,
            rising: None,
            ..p.clone()
        },
        Problem {
            ilvl: 83,
            ..p.clone()
        },
        Problem {
            detail: Detail::Fine,
            ..p.clone()
        },
        Problem {
            methods: Methods {
                desecration: true,
                ..NONE
            },
            ..p.clone()
        },
    ] {
        assert_ne!(change.key(&d).unwrap(), key);
    }
}

/// The bases that a player can choose from without solving again.
#[test]
fn equal_bases_share_the_solution() {
    let d = data("");
    let boots = boots(Methods::default());
    let all = boots.equal_bases(&d).unwrap();
    let class = d.class("boots_str").unwrap();
    println!("{} of {} boots", all.len(), class.bases.len());
    assert!(all.contains(&None) && all.len() > 2);
    let key = boots.key(&d).unwrap();
    for base in all {
        assert_eq!(
            Problem {
                base,
                ..boots.clone()
            }
            .key(&d)
            .unwrap(),
            key
        );
    }
    // Other limits for its mods.
    let ring = |base: &str| Problem {
        class: "ring".into(),
        base: Some(base.into()),
        lines: vec![line(1, &[("IncreasedLife", 1)])],
        ..quiver(Methods::default())
    };
    let ordinary = ring("Sapphire Ring").equal_bases(&d).unwrap();
    assert!(ordinary.contains(&None) && ordinary.contains(&Some("Ruby Ring".into())));
    assert!(!ordinary.contains(&Some("Penumbra Ring".into())));
    let special = ring("Penumbra Ring").equal_bases(&d).unwrap();
    assert!(special.contains(&Some("Penumbra Ring".into())) && !special.contains(&None));
}
