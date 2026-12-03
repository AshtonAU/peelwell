//! The catalogues stay complete and consistent: every language has every English message, the
//! same placeholders, and a plural form for each CLDR category it uses.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rune_i18n::{I18n, PluralCategory};

use super::*;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n")
}

/// Each language's messages as written, by id, English first.
fn catalogues() -> Vec<(String, BTreeMap<String, String>)> {
    languages()
        .iter()
        .map(|language| {
            let path = folder().join(format!("{}.json", language.id()));
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let messages: BTreeMap<String, String> =
                serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (language.id().to_string(), messages)
        })
        .collect()
}

/// The plural bases English defines: keys with both a `.one` and an `.other` form.
fn plural_bases(english: &BTreeMap<String, String>) -> BTreeSet<String> {
    english
        .keys()
        .filter_map(|key| key.strip_suffix(".other"))
        .filter(|base| english.contains_key(&format!("{base}.one")))
        .map(str::to_string)
        .collect()
}

/// A plural form's base and category, for a key such as `count.labels.few`.
fn plural_form<'a>(key: &'a str, bases: &BTreeSet<String>) -> Option<(&'a str, PluralCategory)> {
    let (base, suffix) = key.rsplit_once('.')?;
    let category = PluralCategory::ALL
        .into_iter()
        .find(|c| c.suffix() == suffix)?;
    bases.contains(base).then_some((base, category))
}

fn placeholders(message: &str) -> BTreeSet<&str> {
    rune_i18n::parts(message)
        .filter_map(|part| match part {
            rune_i18n::Part::Arg(name) => Some(name),
            rune_i18n::Part::Text(_) => None,
        })
        .collect()
}

/// The CLDR categories `locale` gives whole numbers, found by asking its plural rules about
/// enough of them to meet every category the rules of these languages use (French's `many` is
/// for millions).
fn categories(locale: usize) -> BTreeSet<&'static str> {
    let i18n = I18n::new(&catalog::CATALOG);
    i18n.set_locale(locale);
    (0..=1_000)
        .chain([10_000, 100_000, 1_000_000, 2_000_000, 1_000_001])
        .map(|n| i18n.plural_category(n).suffix())
        .collect()
}

#[test]
fn every_language_has_every_message_and_no_others() {
    let all = catalogues();
    let english = &all[0].1;
    let bases = plural_bases(english);
    for (id, messages) in &all[1..] {
        let missing: Vec<&String> = english
            .keys()
            .filter(|key| plural_form(key, &bases).is_none() && !messages.contains_key(*key))
            .collect();
        assert!(missing.is_empty(), "{id} lacks {missing:?}");
        let extra: Vec<&String> = messages
            .keys()
            .filter(|key| plural_form(key, &bases).is_none() && !english.contains_key(*key))
            .collect();
        assert!(
            extra.is_empty(),
            "{id} has messages English doesn't: {extra:?}"
        );
    }
}

#[test]
fn every_message_keeps_the_english_placeholders() {
    let all = catalogues();
    let english = &all[0].1;
    let bases = plural_bases(english);
    for (id, messages) in &all {
        for (key, message) in messages {
            assert!(!message.trim().is_empty(), "{id} {key} is empty");
            // A plural form is checked against English's `other`, which names every value.
            let source = match plural_form(key, &bases) {
                Some((base, _)) => &english[&format!("{base}.other")],
                None => &english[key],
            };
            assert_eq!(
                placeholders(message),
                placeholders(source),
                "{id} {key}: {message:?} against {source:?}"
            );
            // ` · ` separates facts, and a field title's name from its unit ("X · mm"), which
            // the layer inspector splits on.
            assert_eq!(
                message.matches(" · ").count(),
                source.matches(" · ").count(),
                "{id} {key} keeps the ` · ` separators: {message:?} against {source:?}"
            );
            assert!(
                !message.contains("{}")
                    && message.matches("{{").count() == message.matches("}}").count(),
                "{id} {key} has a broken placeholder: {message:?}"
            );
        }
    }
}

#[test]
fn every_plural_has_the_forms_each_language_uses() {
    let all = catalogues();
    let bases = plural_bases(&all[0].1);
    assert!(!bases.is_empty());
    for (locale, (id, messages)) in all.iter().enumerate() {
        let used = categories(locale);
        for base in &bases {
            for category in &used {
                assert!(
                    messages.contains_key(&format!("{base}.{category}")),
                    "{id} lacks {base}.{category}"
                );
            }
        }
        for key in messages.keys() {
            if let Some((_, category)) = plural_form(key, &bases) {
                assert!(
                    used.contains(category.suffix()),
                    "{id} has {key}, a form its plural rules never pick"
                );
            }
        }
    }
}

#[test]
fn the_languages_are_the_ones_shipped_each_with_a_glossary() {
    let ids: Vec<&str> = languages().iter().map(|l| l.id()).collect();
    assert_eq!(ids, ["en", "de", "es", "fr", "pt-BR", "ja", "zh-Hans"]);
    for language in &languages()[1..] {
        let glossary = folder()
            .join("glossary")
            .join(format!("{}.md", language.id()));
        assert!(glossary.is_file(), "{} has no glossary", language.id());
    }
}

#[test]
fn a_saved_choice_picks_its_language_and_anything_else_follows_the_system() {
    assert_eq!(chosen(Some("de")).id(), "de");
    assert_eq!(chosen(Some("pt-BR")).label(), "Português (Brasil)");
    assert_eq!(chosen(Some("tlh")).id(), system_language().id());
    assert_eq!(chosen(None).id(), system_language().id());
}

#[test]
fn system_languages_match_by_language_and_script() {
    let negotiate = |tags: &[&str]| languages()[I18N.negotiate(tags.iter().copied())].id();
    assert_eq!(negotiate(&["de-AT", "en"]), "de");
    assert_eq!(negotiate(&["pt-PT"]), "pt-BR");
    assert_eq!(negotiate(&["zh-CN"]), "zh-Hans");
    assert_eq!(
        negotiate(&["zh-TW", "ja"]),
        "ja",
        "Traditional Chinese isn't offered"
    );
    assert_eq!(negotiate(&["ko"]), "en", "English when nothing matches");
}

#[test]
fn plurals_and_counts_follow_the_language() {
    let i18n = I18n::new(&catalog::CATALOG);
    let form = |locale: &str, n: u64| {
        i18n.set_locale(i18n.find_locale(locale).unwrap());
        rune_i18n::render(
            i18n.plural(plural_key("count.labels"), n),
            &[("count", &i18n.integer(n as i64))],
        )
    };
    assert_eq!(form("en", 1), "1 label");
    assert_eq!(form("en", 1_234), "1,234 labels");
    assert!(
        form("de", 1_234).starts_with("1.234 "),
        "{}",
        form("de", 1_234)
    );
}

#[test]
fn the_interface_starts_in_english() {
    assert_eq!(I18N.locale(), 0, "tests read the source messages");
    assert_eq!(tn!("count.labels", 1), "1 label");
    assert_eq!(tn!("count.labels", 2), "2 labels");
    assert_eq!(t!("system.quit", app = "Peelwell"), "Quit Peelwell");
}

/// Every source file of the window, for finding the keys it names.
fn sources(dir: &Path, out: &mut String) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push_str(&std::fs::read_to_string(&path).unwrap());
        }
    }
}

#[test]
fn every_english_message_is_still_used() {
    let mut code = String::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut code,
    );
    let all = catalogues();
    let english = &all[0].1;
    let bases = plural_bases(english);
    let unused: Vec<&String> = english
        .keys()
        .filter(|key| {
            let named = plural_form(key, &bases).map_or(key.as_str(), |(base, _)| base);
            !code.contains(&format!("\"{named}\""))
        })
        .collect();
    assert!(unused.is_empty(), "no code names {unused:?}");
}

#[test]
fn step_label_case_is_defined_in_every_locale() {
    for (locale, words) in catalogues() {
        assert!(
            matches!(
                words
                    .get("widgets.step.lowercase_label")
                    .map(String::as_str),
                Some("yes" | "no")
            ),
            "{locale}"
        );
    }
}
