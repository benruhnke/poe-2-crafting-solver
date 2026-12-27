//! The texts of the app, from `i18n/en.toml`. `tr!("target.solve")` gives the one named `solve` in
//! the section `target`; `tr!("target.use_level", min = 65)` also fills in `{min}`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

/// The file in the project folder.
pub const FILE: &str = "i18n/en.toml";
const BUILT_IN: &str = include_str!("../i18n/en.toml");

type Texts = HashMap<String, String>;

static TEXTS: OnceLock<Texts> = OnceLock::new();

/// A text by its name, optionally with values for the names in braces.
#[macro_export]
macro_rules! tr {
    ($key:literal) => {
        $crate::text::get($key)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::text::fill(
            $crate::text::get($key),
            &[$((stringify!($name), $value.to_string())),+],
        )
    };
}

/// Use the texts of this file instead of the built-in ones, so that changes don't need a new build.
/// To be called before any text is used. Returns what is wrong with the file; everything else in it
/// still counts.
pub fn load(path: &Path) -> Vec<String> {
    let mut texts = built_in();
    let mut problems = Vec::new();
    match std::fs::read_to_string(path) {
        Ok(text) => match parse(&text) {
            Ok(own) => problems = replace(&mut texts, own),
            Err(e) => problems.push(e),
        },
        // Then the program runs without the project folder.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => problems.push(e.to_string()),
    }
    let _ = TEXTS.set(texts);
    problems
}

/// The text named "section.name". Without such a text, its name.
pub fn get(key: &'static str) -> &'static str {
    TEXTS
        .get_or_init(built_in)
        .get(key)
        .map_or(key, String::as_str)
}

/// Put values in place of the names in braces. Unknown names stay as they are.
pub fn fill(text: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out += &rest[..at];
        rest = &rest[at..];
        let value = values.iter().find_map(|(name, value)| {
            let after = rest[1..].strip_prefix(name)?.strip_prefix('}')?;
            Some((value, after))
        });
        match value {
            Some((value, after)) => {
                out += value;
                rest = after;
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn built_in() -> Texts {
    parse(BUILT_IN).expect("the built-in texts are readable")
}

fn parse(text: &str) -> Result<Texts, String> {
    let sections: HashMap<String, Texts> = toml::from_str(text).map_err(|e| e.to_string())?;
    let texts = sections.into_iter().flat_map(|(section, texts)| {
        texts
            .into_iter()
            .map(move |(name, text)| (format!("{section}.{name}"), text))
    });
    Ok(texts.collect())
}

/// Texts that are missing in `own`, for example because it is from an older version, stay as they
/// are.
fn replace(texts: &mut Texts, own: Texts) -> Vec<String> {
    let mut problems = Vec::new();
    for (key, text) in own {
        let Some(old) = texts.get_mut(&key) else {
            problems.push(format!("There is no text {key}."));
            continue;
        };
        for name in names(&text) {
            if !names(old).contains(&name) {
                problems.push(format!("{key} has no value {{{name}}}."));
            }
        }
        *old = text;
    }
    problems.sort();
    problems
}

/// The names in braces.
fn names(text: &str) -> Vec<&str> {
    text.split('{')
        .skip(1)
        .filter_map(|x| Some(x.split_once('}')?.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn values() {
        let values = [("a", "{b}".to_string()), ("b", "2".to_string())];
        assert_eq!(fill("{a} and {b}, {c} {", &values), "{b} and 2, {c} {");
        assert_eq!(fill("nothing", &values), "nothing");
    }

    #[test]
    fn own_texts() {
        let mut texts = parse("[a]\nx = \"{n} orbs\"\ny = \"old\"").unwrap();
        let own = parse("[a]\nx = \"{m} of {n}\"\nz = \"?\"").unwrap();
        let problems = replace(&mut texts, own);
        assert_eq!(problems, ["There is no text a.z.", "a.x has no value {m}."]);
        assert_eq!((&*texts["a.x"], &*texts["a.y"]), ("{m} of {n}", "old"));
        assert!(parse("[a]\nx = old").unwrap_err().contains("line 2"));
    }

    /// Every text the sources ask for exists, gets its values, and no text is left over.
    #[test]
    fn used_texts() {
        let texts = built_in();
        let mut used = BTreeSet::new();
        for file in sources() {
            let source = std::fs::read_to_string(&file).unwrap();
            for call in source.replace("_str!(", "").split("tr!(").skip(1) {
                let Some((key, rest)) = call
                    .trim_start()
                    .strip_prefix('"')
                    .and_then(|c| c.split_once('"'))
                else {
                    continue;
                };
                let Some(text) = texts.get(key) else {
                    panic!("{}: no text {key}", file.display());
                };
                let values = rest.split(';').next().unwrap();
                for name in names(text) {
                    let given = values.contains(&format!("{name} = "));
                    assert!(given, "{}: {key} needs {name}", file.display());
                }
                used.insert(key.to_string());
            }
        }
        let all: BTreeSet<String> = texts.into_keys().collect();
        let left: Vec<_> = all.difference(&used).collect();
        assert!(left.is_empty(), "not used: {left:?}");
    }

    /// All source files except this one.
    fn sources() -> Vec<std::path::PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut folders = vec![root.join("src"), root.join("gui/src")];
        let mut out = Vec::new();
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else if !path.ends_with("src/text.rs") {
                    out.push(path);
                }
            }
        }
        out
    }
}
