//! Argument handling shared by the desktop program and its companions.
use crate::i18n::I18N;
use rune_i18n::Key;
use std::ffi::{OsStr, OsString};

/// Read the system language before any window or settings file is opened.
pub fn message(key: Key) -> &'static str {
    let preferred = rune_i18n::system_languages();
    I18N.text_in(I18N.negotiate(preferred.iter().map(String::as_str)), key)
}

pub fn print_information(name: &str, flag: Option<OsString>, help: impl FnOnce()) -> bool {
    match flag.as_deref().and_then(OsStr::to_str) {
        Some("--version") => println!("{name} {}", env!("CARGO_PKG_VERSION")),
        Some("-h" | "--help") => help(),
        _ => return false,
    }
    true
}

pub fn unknown_argument(argument: &OsStr) -> ! {
    let text = rune_i18n::render(
        message(k!("cli.unknown_argument")),
        &[("argument", &argument.to_string_lossy())],
    );
    eprintln!("{text}");
    std::process::exit(2)
}

/// Reject options in a group of arguments that accepts only positional values.
pub fn positional(args: &[OsString]) {
    if let Some(flag) = args
        .iter()
        .find(|arg| arg.as_encoded_bytes().starts_with(b"-"))
    {
        unknown_argument(flag);
    }
}
