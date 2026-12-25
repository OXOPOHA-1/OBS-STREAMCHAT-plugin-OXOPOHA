//! Every part of the plugin speaks every language, and says the same in each.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use streamchat_core::i18n::{Lang, parse_catalog};

const FORMS: [&str; 4] = ["one", "few", "many", "other"];

/// The catalogs of the workspace by their folder and prefix (`extras.` or nothing).
fn catalogs() -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut out = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let folder = entry.unwrap().path().join("locale");
        for file in std::fs::read_dir(&folder).into_iter().flatten() {
            let name = file.unwrap().file_name().into_string().unwrap();
            if let Some(prefix) = name.strip_suffix("en-US.ini") {
                out.push((folder.clone(), prefix.to_string()));
            }
        }
    }
    out
}

/// The names in braces.
fn holes(text: &str) -> BTreeSet<String> {
    text.split('{').skip(1).filter_map(|rest| Some(rest.split_once('}')?.0.to_string())).collect()
}

/// By key without the ending of a counted form: the forms, and what is filled in.
fn read(file: &Path) -> BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> {
    let text = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let mut out: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for (key, text) in parse_catalog(&text) {
        assert!(!text.trim().is_empty(), "{}: {key} is empty", file.display());
        let (base, form) = match key.rsplit_once('.') {
            Some((base, form)) if FORMS.contains(&form) => (base.to_string(), Some(form.to_string())),
            _ => (key, None),
        };
        let entry = out.entry(base).or_default();
        entry.0.extend(form);
        // A form for one may leave the number out.
        entry.1.extend(holes(&text).into_iter().filter(|h| h != "n"));
    }
    out
}

#[test]
fn every_text_exists_in_every_language() {
    let catalogs = catalogs();
    assert!(catalogs.len() >= 12, "{catalogs:?}");
    for (folder, prefix) in catalogs {
        let file = |lang: Lang| folder.join(format!("{prefix}{}.ini", lang.obs_locale()));
        let english = read(&file(Lang::En));
        for lang in Lang::ALL {
            let path = file(lang);
            let own = read(&path);
            let missing: Vec<_> = english.keys().filter(|k| !own.contains_key(*k)).collect();
            let unknown: Vec<_> = own.keys().filter(|k| !english.contains_key(*k)).collect();
            assert!(missing.is_empty() && unknown.is_empty(), "{}: {missing:?} {unknown:?}", path.display());
            for (key, (forms, holes)) in &own {
                assert_eq!(holes, &english[key].1, "{}: {key}", path.display());
                let needed: &[&str] = match lang {
                    Lang::En => &["one", "other"],
                    Lang::Ru | Lang::Uk => &["one", "few", "many"],
                };
                let complete = forms.is_empty() || needed.iter().all(|f| forms.contains(*f));
                assert!(complete, "{}: {key} has only {forms:?}", path.display());
            }
        }
    }
}
