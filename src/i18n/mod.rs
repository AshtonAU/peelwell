//! The interface's languages. Messages live in `i18n/<locale>.json`, English first, and
//! `build.rs` compiles them with Rune's catalogue generator, so every key the code names is
//! checked when the program builds. `docs/translating.md` explains how to add a language.
//!
//! - `t!("key")` is the current language's message, a `&'static str`.
//! - `t!("key", name = value, …)` is the message with its `{{name}}` placeholders filled in.
//! - `tn!("key", n, …)` picks the plural form for `n` (`key.one`, `key.other` and the
//!   language's other CLDR categories) and fills `{{count}}` with `n` in the language's digits.
//! - `k!("key")` is the key itself, for tables of choices kept in constants; [`tr`] reads it.
//!
//! Label artwork, file formats, log lines and everything agents read stay in English.

use std::fmt::Display;
use std::sync::Once;

use rune_i18n::{I18n, Key, LocaleInfo, PluralKey};

mod catalog {
    include!(concat!(env!("OUT_DIR"), "/i18n.rs"));
}

/// The one translator every window and view reads.
pub static I18N: I18n = I18n::new(&catalog::CATALOG);

/// The key called `name`. Used in a `const` (as the macros do), a name English lacks fails the
/// build.
pub const fn key(name: &str) -> Key {
    Key::named(catalog::KEYS, name)
}

pub fn key_name(key: Key) -> &'static str {
    catalog::KEYS[key.index()]
}

/// The plural base called `name`: English has `name.one` and `name.other`.
pub const fn plural_key(name: &str) -> PluralKey {
    PluralKey::named(catalog::PLURALS, name)
}

/// The current language's message, else English's.
#[macro_export]
macro_rules! t {
    ($key:literal) => {
        $crate::i18n::I18N.text({
            const KEY: ::rune_i18n::Key = $crate::i18n::key($key);
            KEY
        })
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::I18N.format(
            {
                const KEY: ::rune_i18n::Key = $crate::i18n::key($key);
                KEY
            },
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    };
}

thread_local! {
    static ENGLISH_DIAGNOSTICS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    static DIAGNOSTIC_KEYS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Check a refusal by its stable catalogue key across languages and detailed English wording.
#[cfg(test)]
pub(crate) fn assert_diagnostic<T>(key: Key, action: impl FnOnce() -> Result<T, String>) {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            DIAGNOSTIC_KEYS.set(self.0);
        }
    }
    let _restore = Restore(DIAGNOSTIC_KEYS.replace(true));
    assert_eq!(action().err().as_deref(), Some(key_name(key)));
}

/// Use the source language for a command's diagnostics without changing the window's language.
pub fn english_diagnostics<R>(action: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            ENGLISH_DIAGNOSTICS.set(self.0);
        }
    }
    let _restore = Restore(ENGLISH_DIAGNOSTICS.replace(true));
    action()
}

pub fn diagnostic(key: Key) -> &'static str {
    #[cfg(test)]
    if DIAGNOSTIC_KEYS.get() {
        return key_name(key);
    }
    if ENGLISH_DIAGNOSTICS.get() {
        english(key)
    } else {
        tr(key)
    }
}

/// A stock command keeps its original detailed diagnostic in English.
pub fn diagnostic_with_detail(key: Key, detail: &'static str) -> &'static str {
    #[cfg(test)]
    if DIAGNOSTIC_KEYS.get() {
        return key_name(key);
    }
    if ENGLISH_DIAGNOSTICS.get() || I18N.locale() == 0 {
        detail
    } else {
        tr(key)
    }
}

/// Render the diagnostic selected by the producer, with its original literal arguments.
#[macro_export]
macro_rules! diag {
    ($key:literal) => { $crate::i18n::diagnostic($crate::k!($key)) };
    ($key:literal; $detail:literal) => { $crate::i18n::diagnostic_with_detail($crate::k!($key), $detail) };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {
        ::rune_i18n::render($crate::diag!($key), &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

/// The plural form of `key` for `count`, with `{{count}}` in the language's digits and any
/// other placeholders filled in.
#[macro_export]
macro_rules! tn {
    ($key:literal, $count:expr $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::plural(
            {
                const KEY: ::rune_i18n::PluralKey = $crate::i18n::plural_key($key);
                KEY
            },
            ($count) as u64,
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),*],
        )
    };
}

/// A key checked at build time, for a constant table read later with [`tr`].
#[macro_export]
macro_rules! k {
    ($key:literal) => {{
        const KEY: ::rune_i18n::Key = $crate::i18n::key($key);
        KEY
    }};
}

pub mod names;

/// The current language's message for `key`.
pub fn tr(key: Key) -> &'static str {
    I18N.text(key)
}

/// English's message for `key`, for words that leave the window: replies to agents and the
/// diagnostics copied for support. English is the catalogue's first, source language.
pub fn english(key: Key) -> &'static str {
    I18N.text_in(0, key)
}

/// The plural form of `key` for `n`, with `{{count}}` as [`count`] writes `n`.
pub fn plural(key: PluralKey, n: u64, args: &[(&str, &dyn Display)]) -> String {
    let count = count(n);
    let mut all: Vec<(&str, &dyn Display)> = Vec::with_capacity(args.len() + 1);
    all.extend_from_slice(args);
    all.push(("count", &count));
    rune_i18n::render(I18N.plural(key, n), &all)
}

/// A count or quantity in the current language's digits and grouping: `1,234`, `1.234`.
pub fn count<N: TryInto<i64>>(n: N) -> String {
    I18N.integer(n.try_into().unwrap_or(i64::MAX))
}

/// Display a recorded instant in the local time zone.
pub fn local_time(stamp: chrono::DateTime<chrono::Utc>) -> String {
    stamp
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// How long ago something happened, `seconds` before now: `just now`, `5 min ago`.
pub fn ago(seconds: u64) -> String {
    relative_time(
        seconds,
        k!("time.just_now"),
        [
            plural_key("time.minutes_ago"),
            plural_key("time.hours_ago"),
            plural_key("time.days_ago"),
        ],
    )
}

/// The compact elapsed time next to a design in the library.
pub fn used_ago(seconds: u64) -> String {
    relative_time(
        seconds,
        k!("library.card.used.just_now"),
        [
            plural_key("library.card.used.minutes_ago"),
            plural_key("library.card.used.hours_ago"),
            plural_key("library.card.used.days_ago"),
        ],
    )
}

fn relative_time(seconds: u64, now: Key, [minutes, hours, days]: [PluralKey; 3]) -> String {
    match seconds {
        0..=59 => tr(now).into(),
        60..=3_599 => plural(minutes, seconds / 60, &[]),
        3_600..=86_399 => plural(hours, seconds / 3_600, &[]),
        _ => plural(days, seconds / 86_400, &[]),
    }
}

/// The languages the interface speaks, English first, each with the name it calls itself.
pub fn languages() -> &'static [LocaleInfo] {
    I18N.locales()
}

/// The language the system asks for, matched to the ones the interface speaks; English when
/// none matches.
pub fn system_language() -> LocaleInfo {
    let preferred = rune_i18n::system_languages();
    languages()[I18N.negotiate(preferred.iter().map(String::as_str))]
}

/// The language a saved choice names: a language's id, or `None` to follow the system. An id
/// the interface doesn't speak (from a newer or hand-edited settings file) follows the system.
pub fn chosen(choice: Option<&str>) -> LocaleInfo {
    choice
        .and_then(|id| I18N.find_locale(id))
        .map_or_else(system_language, |index| languages()[index])
}

/// Speaks the language `choice` names (see [`chosen`]) from the next frame on, in every view
/// and in Rune's own menus, and draws Han text with that language's fonts. Returns whether
/// the language changed.
pub fn apply(choice: Option<&str>) -> bool {
    static RUNE_LABELS: Once = Once::new();
    RUNE_LABELS.call_once(|| rune::set_labels(rune_label));
    let language = chosen(choice);
    let changed = I18N
        .find_locale(language.id())
        .is_some_and(|index| I18N.set_locale(index));
    rune::labels::set_locale(language.tag());
    rune::text::set_language(Some(language.tag()));
    changed
}

/// Rune's own words (a text field's menu, the macOS menu bar) in the current language.
fn rune_label(label: rune::Label<'_>) -> Option<String> {
    use rune::Label;
    Some(match label {
        Label::Cut => t!("system.cut").into(),
        Label::Copy => t!("system.copy").into(),
        Label::Paste => t!("system.paste").into(),
        Label::SelectAll => t!("system.select_all").into(),
        Label::Undo => t!("system.undo").into(),
        Label::Redo => t!("system.redo").into(),
        Label::LearnSpelling => t!("system.learn_spelling").into(),
        Label::NoGuesses => t!("system.no_guesses").into(),
        Label::Spellcheck => t!("system.spellcheck").into(),
        Label::SpellcheckLanguages => t!("system.spellcheck_languages").into(),
        Label::Menu("Edit") => t!("system.menu_edit").into(),
        Label::Menu("Window") => t!("system.menu_window").into(),
        Label::Minimize => t!("system.minimize").into(),
        Label::Close => t!("system.close").into(),
        Label::About(app) => t!("system.about", app = app),
        Label::Services => t!("system.services").into(),
        Label::Hide(app) => t!("system.hide", app = app),
        Label::HideOthers => t!("system.hide_others").into(),
        Label::ShowAll => t!("system.show_all").into(),
        Label::Quit(app) => t!("system.quit", app = app),
        Label::MoreNestedLines(n) => tn!("system.more_nested_lines", n),
        // A dictionary's name comes from Rune in the language set above; other menus are named
        // by the app where it makes them.
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
