//! Validated defaults for operations that depend on the configured printer or new label.
pub use crate::preferences::Settings as Prefs;

pub fn load() -> Result<Prefs, String> {
    use crate::preferences::{Unreadable, read};
    let dir = crate::dirs::config_dir().ok_or("The configuration folder is unavailable.")?;
    read(&dir.join("settings.json"))
        .map(Option::unwrap_or_default)
        .map_err(|reason| {
            let reason = match reason {
                Unreadable::TooLarge => "larger than 256 KiB".to_owned(),
                Unreadable::Newer => "written by a newer version".to_owned(),
                Unreadable::Io(error) | Unreadable::Invalid(error) => error,
            };
            format!("Could not read settings.json: {reason}")
        })
}
