//! Targets that can't be made.

use super::*;

#[test]
fn impossible_targets_are_refused() {
    let d = data("");
    let ok = boots(NONE);
    ok.check(&d).unwrap();
    let with = |lines| {
        Problem {
            lines,
            ..ok.clone()
        }
        .check(&d)
    };
    assert!(with(vec![]).is_err());
    assert!(with(vec![line(2, &[("IncreasedLife", 60)])]).is_err());
    assert!(
        with(vec![line(
            1,
            &[("IncreasedLife", 60), ("FireResistance", 60)]
        )])
        .is_err()
    );
    assert!(
        with(vec![
            line(1, &[("IncreasedLife", 60)]),
            line(1, &[("IncreasedLife", 1)])
        ])
        .is_err()
    );
    let resistances = [
        ("FireResistance", 1),
        ("ColdResistance", 1),
        ("LightningResistance", 1),
        ("ChaosResistance", 1),
    ];
    // A fourth suffix needs Serle's Triumph.
    assert!(with(vec![line(4, &resistances)]).is_ok());
    assert!(with(vec![line(4, &resistances), line(1, &[("Strength", 1)])]).is_err());
    assert!(
        Problem {
            ilvl: 81,
            ..ok.clone()
        }
        .check(&d)
        .is_err(),
        "T1 resistances need item level 82"
    );
}

#[test]
fn impossible_special_targets_are_explained() {
    let d = data("");
    let chain = "Desecrated: Attacks Chain 1 additional times";
    let reload = "Desecrated: (17—25)% increased Reload speed";
    let essence = |name: &str| {
        d.class("crossbow")
            .unwrap()
            .pool
            .groups
            .iter()
            .find(|g| g.name.starts_with(name))
            .unwrap()
            .name
            .clone()
    };
    let (flames, ice, haste) = (
        essence("Perfect Essence of Flames"),
        essence("Perfect Essence of Ice"),
        essence("Perfect Essence of Haste"),
    );
    let all = Methods {
        essences: true,
        desecration: true,
        forgemarks: true,
        fracturing: false,
        rune: false,
        catalysts: false,
        lock: false,
        fluxes: false,
        aldur: false,
        extra_suffix: false,
    };
    let error = |methods, lines| {
        Problem {
            class: "crossbow".into(),
            ilvl: 82,
            base: None,
            base_price: 1.0,
            rising: None,
            open: [0; 2],
            lines,
            methods,
            detail: Detail::Fast,
        }
        .check(&d)
        .err()
        .unwrap_or_default()
    };
    let one = |f: &str| line(1, &[(f, 1)]);
    assert_eq!(error(all, vec![one(chain), one(&flames)]), "");
    assert_eq!(
        error(all, vec![line(1, &[(chain, 1), (reload, 1)]), one(&flames)]),
        ""
    );
    assert!(error(all, vec![one(chain), one(reload)]).contains("one desecrated"));
    assert!(
        error(
            all,
            vec![line(
                2,
                &[(chain, 1), (reload, 1), ("IncreasedAttackSpeed", 1)]
            )]
        )
        .is_empty()
    );
    assert!(error(all, vec![one(&flames), one(&ice)]).contains("one family"));
    assert!(error(all, vec![one(&flames), one(&haste)]).contains("Astrid"));
    assert_eq!(
        error(
            Methods { rune: true, ..all },
            vec![one(&flames), one(&haste), one("IncreasedAttackSpeed")]
        ),
        ""
    );
    assert!(
        error(
            Methods {
                essences: false,
                ..all
            },
            vec![one(&flames)]
        )
        .contains("Allow Essences")
    );
    assert!(
        error(
            Methods {
                desecration: false,
                ..all
            },
            vec![one(chain)]
        )
        .contains("Allow Desecration")
    );
}
