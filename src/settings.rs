//! Global preferences, kept in `settings.json` in the user's configuration directory.
//!
//! Preferences are defaults read at entry points: a new design, launch, opening Press and
//! starting a run. They never rewrite an existing design's geometry, its variants' finishes,
//! approved masks or recorded run counts.
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub use peelwell::preferences::*;
#[cfg(test)]
use peelwell::{Stock, labels::Custom, printers};

static INCHES: AtomicBool = AtomicBool::new(false);

/// Whether lengths are shown and entered in inches. Stored values are always millimetres.
pub fn inches() -> bool {
    INCHES.load(Ordering::Relaxed)
}

/// The loaded preferences and where they live.
pub struct Store {
    dir: Option<PathBuf>,
    pub settings: Settings,
    /// Why the file couldn't be read or written, shown on the Settings page.
    pub problem: Option<String>,
    /// What `problem` says, kept to word it again once the chosen language is known.
    issue: Option<Issue>,
    /// The unreadable file is set aside before the first successful save replaces it.
    unreadable: bool,
}

/// Why the settings file couldn't be read or written.
enum Issue {
    NoDirectory,
    Unreadable(Unreadable),
    UnknownDisplay(Vec<&'static str>),
    NotAllowed(PathBuf),
    DiskFull,
    Unsaved(String),
}

impl Issue {
    fn describe(&self) -> String {
        match self {
            Issue::UnknownDisplay(fields) => {
                t!("prefs.problem.unknown_display", fields = fields.join(", "))
            }
            Issue::NoDirectory => t!("prefs.problem.no_directory").into(),
            Issue::Unreadable(Unreadable::TooLarge) => {
                t!("prefs.problem.unreadable_too_large").into()
            }
            Issue::Unreadable(Unreadable::Newer) => t!("prefs.problem.unreadable_newer").into(),
            Issue::Unreadable(Unreadable::Io(error) | Unreadable::Invalid(error)) => {
                t!("prefs.problem.unreadable", error = error)
            }
            Issue::NotAllowed(dir) => t!("prefs.problem.not_allowed", folder = dir.display()),
            Issue::DiskFull => t!("prefs.problem.disk_full").into(),
            Issue::Unsaved(error) => t!("prefs.problem.unsaved", error = error),
        }
    }
}

pub fn read_backup(path: &std::path::Path) -> Result<Option<Settings>, String> {
    let loaded = read_with_status(path).map_err(|e| Issue::Unreadable(e).describe())?;
    match loaded {
        Some(item) if !item.unknown_display.is_empty() => {
            Err(Issue::UnknownDisplay(item.unknown_display).describe())
        }
        other => Ok(other.map(|item| item.settings)),
    }
}

/// Serializes preference edits and library snapshots across processes.
pub(crate) fn lock(dir: &std::path::Path) -> io::Result<fs::File> {
    fs::create_dir_all(dir)?;
    let file = peelwell::dirs::open_lock(dir.join("settings.lock"))?;
    file.lock()?;
    Ok(file)
}

impl Store {
    pub fn load() -> Self {
        Self::from_dir(crate::dirs::config_dir())
    }

    pub fn from_dir(dir: Option<PathBuf>) -> Self {
        let mut store = Store {
            dir,
            settings: Settings::default(),
            problem: None,
            issue: None,
            unreadable: false,
        };
        match &store.dir {
            None => store.set_issue(Some(Issue::NoDirectory)),
            Some(dir) => match read_with_status(&dir.join("settings.json")) {
                Ok(Some(loaded)) => {
                    store.settings = loaded.settings;
                    if !loaded.unknown_display.is_empty() {
                        store.unreadable = true;
                        store.set_issue(Some(Issue::UnknownDisplay(loaded.unknown_display)));
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    store.set_issue(Some(Issue::Unreadable(e)));
                    store.unreadable = true;
                }
            },
        }
        INCHES.store(store.settings.units == Units::Inches, Ordering::Relaxed);
        store
    }

    fn set_issue(&mut self, issue: Option<Issue>) {
        self.problem = issue.as_ref().map(Issue::describe);
        self.issue = issue;
    }

    /// Words the problem again in the current language, once it's known: the settings are
    /// read before the language they choose is applied.
    pub fn reword_problem(&mut self) {
        self.problem = self.issue.as_ref().map(Issue::describe);
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join("settings.json"))
    }

    /// Applies a change and saves it at once.
    pub fn change(&mut self, f: impl FnOnce(&mut Settings)) -> Result<(), String> {
        self.try_change(|s| {
            f(s);
            Ok(())
        })
    }

    pub fn try_change(
        &mut self,
        f: impl FnOnce(&mut Settings) -> Result<(), String>,
    ) -> Result<(), String> {
        let dir = self.dir.as_ref().ok_or(t!("prefs.problem.no_directory"))?;
        let _lock = lock(dir).map_err(|error| {
            let issue = Issue::Unsaved(error.to_string());
            let message = issue.describe();
            self.set_issue(Some(issue));
            message
        })?;
        if !self.unreadable
            && let Some(path) = self.path()
        {
            match read_with_status(&path) {
                Ok(Some(loaded)) if loaded.unknown_display.is_empty() => {
                    self.settings = loaded.settings
                }
                Ok(None) => self.settings = Settings::default(),
                Ok(Some(loaded)) => {
                    self.unreadable = true;
                    self.set_issue(Some(Issue::UnknownDisplay(loaded.unknown_display)));
                }
                Err(e) => {
                    self.unreadable = true;
                    self.set_issue(Some(Issue::Unreadable(e)));
                }
            }
        }
        let mut next = self.settings.clone();
        f(&mut next)?;
        let next = next.sanitised();
        if next == self.settings && self.problem.is_none() {
            return Ok(());
        }
        self.settings = next;
        INCHES.store(self.settings.units == Units::Inches, Ordering::Relaxed);
        if !self.unreadable {
            self.save();
        }
        self.problem.clone().map_or(Ok(()), Err)
    }

    pub fn add_label_size(&mut self, custom: peelwell::labels::Custom) -> Result<(), String> {
        self.try_change(|s| {
            if !custom.valid() {
                return Err(t!("workflow.media.size_name_invalid").into());
            }
            if s.labels
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(&custom.name))
            {
                return Err(t!("workflow.media.size_name_taken", name = custom.name));
            }
            if s.labels.len() >= peelwell::units::MAX_SAVED_SIZES {
                return Err("Remove a saved size before adding another.".into());
            }
            s.labels.push(custom);
            Ok(())
        })
    }

    pub fn remove_label_size(&mut self, name: &str) -> Result<(), String> {
        self.try_change(|s| {
            let i = s
                .labels
                .iter()
                .position(|c| c.name == name)
                .ok_or("Choose an existing saved label size.")?;
            s.labels.remove(i);
            Ok(())
        })
    }

    pub fn reset(&mut self) -> Result<(), String> {
        // Remembered locations, saved label sizes and line-up designs aren't preferences;
        // keep them.
        self.change(|s| {
            *s = Settings {
                labels: std::mem::take(&mut s.labels),
                lineup_designs: std::mem::take(&mut s.lineup_designs),
                last_design: s.last_design.take(),
                last_printer: s.last_printer.take(),
                last_printer_name: s.last_printer_name.take(),
                last_verified: s.last_verified.take(),
                last_verified_at: s.last_verified_at,
                verified_usb_ids: s.verified_usb_ids.take(),
                last_usb_printer: s.last_usb_printer.take(),
                ..Settings::default()
            }
        })
    }

    pub fn needs_replacement(&self) -> bool {
        self.unreadable
    }

    pub fn replace_unreadable(&mut self) {
        if self.unreadable
            && let Some(dir) = &self.dir
        {
            let _lock = match lock(dir) {
                Ok(file) => file,
                Err(e) => {
                    self.set_issue(Some(Issue::Unsaved(e.to_string())));
                    return;
                }
            };
            if read_backup(&dir.join("settings.json")).is_ok() {
                *self = Self::from_dir(self.dir.clone());
                return;
            }
            self.save();
        }
    }

    fn save(&mut self) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let result = (|| -> io::Result<()> {
            fs::create_dir_all(&dir)?;
            let path = dir.join("settings.json");
            if self.unreadable {
                // Keep the original until the replacement is durable, and preserve earlier backups.
                let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.9fZ");
                let backup = dir.join(format!(
                    "settings-unreadable-{stamp}-{}.json",
                    peelwell::new_id()
                ));
                peelwell::dirs::atomic_create_new(&backup, |out| {
                    io::copy(&mut fs::File::open(&path)?, out).map(|_| ())
                })?;
            }
            let mut bytes = serde_json::to_vec_pretty(&self.settings)?;
            bytes.push(b'\n');
            peelwell::dirs::atomic_write(&path, &bytes)
        })();
        match result {
            Ok(()) => {
                self.unreadable = false;
                self.set_issue(None);
            }
            Err(e) => self.set_issue(Some(match e.kind() {
                io::ErrorKind::PermissionDenied => Issue::NotAllowed(dir),
                io::ErrorKind::StorageFull => Issue::DiskFull,
                _ => Issue::Unsaved(e.to_string()),
            })),
        }
    }
}

/// Formats a millimetre length in the chosen unit, without the unit.
pub fn fmt_len(mm: f32) -> String {
    fmt_len_in(mm, inches())
}

use peelwell::units::{describe_length as fmt_len_in, describe_size as fmt_size_in};

pub fn unit() -> &'static str {
    unit_in(inches())
}

fn unit_in(inches: bool) -> &'static str {
    if inches { "in" } else { "mm" }
}

/// "40 × 20 mm" in the chosen unit.
pub fn fmt_size(w: f32, h: f32) -> String {
    fmt_size_in(w, h, inches())
}

/// Parses a length typed in the chosen unit (a typed "mm" or "in" wins) into millimetres,
/// rounded to 0.1 mm as stored.
pub fn parse_len(text: &str) -> Option<f32> {
    parse_len_in(text, inches())
}

fn parse_len_in(text: &str, inches: bool) -> Option<f32> {
    peelwell::units::parse_length(text, inches).map(|mm| (mm * 10.).round() / 10.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_survive_restart_and_bad_values_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::from_dir(Some(dir.path().to_path_buf()));
        store
            .change(|s| {
                s.label.width_mm = 50.0;
                s.label.height_mm = 30.0;
                s.label.stock = Stock::White;
                s.density = 4;
                s.launch = Launch::LastDesign;
            })
            .unwrap();
        let again = Store::from_dir(Some(dir.path().to_path_buf()));
        assert_eq!(again.settings.label.width_mm, 50.0);
        assert_eq!(again.settings.label.stock, Stock::White);
        assert_eq!(again.settings.density, 4);
        assert_eq!(again.settings.launch, Launch::LastDesign);

        let mut bad = again.settings.clone();
        bad.density = 9;
        bad.label.width_mm = 900.0;
        bad.size_step_mm = 3.0;
        let clean = bad.sanitised();
        assert_eq!(clean.density, 3);
        assert_eq!(clean.label.width_mm, 40.0);
        assert_eq!(clean.size_step_mm, 0.5);
    }

    #[test]
    fn printer_models_and_saved_sizes_are_checked() {
        let mut s = Settings {
            printer_model: "NOT-A-PRINTER".into(),
            ..Settings::default()
        };
        assert_eq!(s.clone().sanitised().printer_model, "M3");
        s.printer_model = "d11".into();
        s.density = 5;
        let d11 = s.clone().sanitised();
        assert_eq!(d11.printer_model, "D11", "names are matched without case");
        let range = printers::named("D11").unwrap();
        assert!((range.density_min..=range.density_max).contains(&d11.density));
        // An experimental model stays only while the opt-in is on.
        let guessed = printers::all()
            .into_iter()
            .find(|m| m.tier == printers::Tier::Experimental)
            .unwrap();
        s.printer_model = guessed.name.into();
        s.experimental = true;
        assert_eq!(s.clone().sanitised().printer_model, guessed.name);
        s.experimental = false;
        s.density = 12;
        let back = s.clone().sanitised();
        assert_eq!((back.printer_model.as_str(), back.density), ("M3", 3));
        s.labels = vec![
            Custom {
                name: "Jars".into(),
                across_mm: 50.0,
                along_mm: 50.0,
            },
            Custom {
                name: "".into(),
                across_mm: 50.0,
                along_mm: 50.0,
            },
        ];
        assert_eq!(s.sanitised().labels.len(), 1);
    }

    #[test]
    fn older_settings_files_load_with_the_m3_and_no_saved_sizes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"density":4,"scan_on_press":true}"#,
        )
        .unwrap();
        let store = Store::from_dir(Some(dir.path().to_path_buf()));
        assert!(store.problem.is_none());
        assert_eq!(store.settings.printer_model, "M3");
        assert!(!store.settings.experimental);
        assert!(store.settings.labels.is_empty());
        assert!(store.settings.routine_samples.is_empty());
        assert!(
            serde_json::to_value(&store.settings)
                .unwrap()
                .get("routine_samples")
                .is_none()
        );
        assert_eq!(
            store.settings.features,
            Features::default(),
            "every part stays on"
        );
        assert!(store.settings.features.order && store.settings.features.finishes);
        assert!(!store.settings.virtual_printer);
        assert_eq!(store.settings.density, 4);
    }

    #[test]
    fn appearance_follows_the_system_until_chosen_and_persists() {
        assert_eq!(Settings::default().appearance, Appearance::System);
        assert!(Appearance::System.dark(true));
        assert!(!Appearance::System.dark(false));
        assert!(
            !Appearance::Light.dark(true),
            "light wins over a dark desktop"
        );
        assert!(
            Appearance::Dark.dark(false),
            "dark wins over a light desktop"
        );

        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::from_dir(Some(dir.path().to_path_buf()));
        store.change(|s| s.appearance = Appearance::Light).unwrap();
        let saved = fs::read_to_string(dir.path().join("settings.json")).unwrap();
        assert!(saved.contains(r#""appearance": "light""#), "{saved}");
        let again = Store::from_dir(Some(dir.path().to_path_buf()));
        assert_eq!(again.settings.appearance, Appearance::Light);

        // A file written before the setting existed follows the system.
        fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"launch":"last_design"}"#,
        )
        .unwrap();
        let old = Store::from_dir(Some(dir.path().to_path_buf()));
        assert!(old.problem.is_none());
        assert_eq!(old.settings.appearance, Appearance::System);
        assert_eq!(old.settings.launch, Launch::LastDesign);

        // A file that forces a mode, as headless screenshots do, loads as written.
        fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"appearance":"dark"}"#,
        )
        .unwrap();
        let forced = Store::from_dir(Some(dir.path().to_path_buf()));
        assert_eq!(forced.settings.appearance, Appearance::Dark);

        // Resetting preferences goes back to following the system.
        let mut store = Store::from_dir(Some(dir.path().to_path_buf()));
        store.reset().unwrap();
        assert_eq!(store.settings.appearance, Appearance::System);
    }

    #[test]
    fn language_follows_the_system_until_chosen_and_persists() {
        assert_eq!(Settings::default().language, None);
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::from_dir(Some(dir.path().to_path_buf()));
        store.change(|s| s.appearance = Appearance::Dark).unwrap();
        let saved = fs::read_to_string(dir.path().join("settings.json")).unwrap();
        assert!(!saved.contains("language"), "System isn't written: {saved}");

        store.change(|s| s.language = Some("ja".into())).unwrap();
        let saved = fs::read_to_string(dir.path().join("settings.json")).unwrap();
        assert!(saved.contains(r#""language": "ja""#), "{saved}");
        let again = Store::from_dir(Some(dir.path().to_path_buf()));
        assert_eq!(again.settings.language.as_deref(), Some("ja"));

        // A language this build doesn't speak follows the system.
        fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"language":"tlh"}"#,
        )
        .unwrap();
        let unknown = Store::from_dir(Some(dir.path().to_path_buf()));
        assert!(unknown.problem.is_none());
        assert_eq!(unknown.settings.language, None);
    }

    #[test]
    fn line_up_designs_persist_survive_a_reset_and_older_files_have_none() {
        let dir = tempfile::tempdir().unwrap();
        // A file written before the setting existed loads with no line-up designs, and
        // saving it again doesn't add the key.
        fs::write(
            dir.path().join("settings.json"),
            br#"{"version":1,"density":4}"#,
        )
        .unwrap();
        let mut store = Store::from_dir(Some(dir.path().to_path_buf()));
        assert!(store.problem.is_none());
        assert!(store.settings.lineup_designs.is_empty());
        store.change(|s| s.density = 2).unwrap();
        let saved = fs::read_to_string(dir.path().join("settings.json")).unwrap();
        assert!(!saved.contains("lineup_designs"), "{saved}");

        let promo = dir.path().join("promo.peelwell");
        let thanks = dir.path().join("thanks.peelwell");
        store
            .change(|s| s.lineup_designs = vec![promo.clone(), thanks.clone()])
            .unwrap();
        let again = Store::from_dir(Some(dir.path().to_path_buf()));
        assert_eq!(
            again.settings.lineup_designs,
            [promo.clone(), thanks.clone()]
        );

        // Relative paths and repeats are dropped, and the list is capped.
        let mut s = again.settings.clone();
        s.lineup_designs = vec![
            PathBuf::from("relative.peelwell"),
            promo.clone(),
            promo.clone(),
        ];
        assert_eq!(s.sanitised().lineup_designs, std::slice::from_ref(&promo));
        let many = Settings {
            lineup_designs: (0..40)
                .map(|i| dir.path().join(format!("{i}.peelwell")))
                .collect(),
            ..Settings::default()
        };
        assert_eq!(
            many.sanitised().lineup_designs.len(),
            peelwell::units::MAX_LINEUP_DESIGNS
        );

        // Line-up designs are a printing setup, not a preference: a reset keeps them.
        let mut store = Store::from_dir(Some(dir.path().to_path_buf()));
        store.reset().unwrap();
        assert_eq!(store.settings.lineup_designs, [promo, thanks]);
    }

    fn saved_original(dir: &std::path::Path) -> Vec<u8> {
        let paths: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(Result::unwrap)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("settings-unreadable-")
            })
            .collect();
        assert_eq!(paths.len(), 1);
        fs::read(paths[0].path()).unwrap()
    }

    #[test]
    fn unreadable_file_requires_explicit_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, b"{ not json").unwrap();
        let mut store = Store::from_dir(Some(dir.path().to_path_buf()));
        assert!(store.problem.is_some());
        assert_eq!(store.settings, Settings::default());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
        assert!(store.change(|s| s.density = 2).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{ not json");
        assert!(store.problem.is_some());
        store.replace_unreadable();
        assert!(store.problem.is_none());
        assert_eq!(saved_original(dir.path()), b"{ not json");
        assert_eq!(
            Store::from_dir(Some(dir.path().to_path_buf()))
                .settings
                .density,
            2
        );
    }

    #[test]
    fn unknown_display_choices_preserve_calibration_and_pause_automatic_saves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let original = br#"{"version":1,"proof_view":"future_view","appearance":"future_theme","density":4,"language":"de","offsets":{"M3":{"x":2,"y":-1}}}"#;
        fs::write(&path, original).unwrap();
        let mut store = Store::from_dir(Some(dir.path().to_owned()));
        assert_eq!(store.settings, read(&path).unwrap().unwrap());
        assert_eq!(store.settings.proof_view, ProofView::Finish);
        assert_eq!(store.settings.appearance, Appearance::System);
        assert_eq!(store.settings.offsets["M3"].x, 2);
        assert_eq!(store.settings.density, 4);
        assert_eq!(store.settings.language.as_deref(), Some("de"));
        assert!(store.needs_replacement());
        assert!(store.problem.as_deref().unwrap().contains("proof_view"));
        assert!(store.change(|s| s.show_samples = false).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
        store.replace_unreadable();
        assert_eq!(saved_original(dir.path()), original);
        let again = Store::from_dir(Some(dir.path().to_owned()));
        assert!(!again.needs_replacement());
        assert!(!again.settings.show_samples);
        assert_eq!(again.settings.density, 4);
        for invalid in [
            r#"{"version":2,"proof_view":"future","density":4}"#,
            r#"{"proof_view":null,"density":4}"#,
            r#"{"proof_view":"future","density":"4"}"#,
            r#"{"run_copies":"future","density":4}"#,
        ] {
            fs::write(&path, invalid).unwrap();
            assert!(read(&path).is_err(), "{invalid}");
            assert!(Store::from_dir(Some(dir.path().to_owned())).needs_replacement());
        }
    }

    #[test]
    fn write_errors_reach_the_caller_and_can_be_retried() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("prefs");
        let mut store = Store::from_dir(Some(config.clone()));
        fs::write(&config, b"occupied").unwrap();
        assert!(store.change(|s| s.density = 2).is_err());
        assert!(store.problem.is_some());
        fs::remove_file(&config).unwrap();
        assert!(!store.needs_replacement());
        store.change(|s| s.density = 2).unwrap();
        assert_eq!(Store::from_dir(Some(config)).settings.density, 2);
    }

    #[test]
    fn lengths_follow_the_chosen_unit_but_store_millimetres() {
        // The unit is passed in, so this test can't race others that load settings.
        assert_eq!(fmt_size_in(40.0, 20.0, false), "40 × 20 mm");
        assert_eq!(parse_len_in("50.5", false), Some(50.5));
        assert_eq!(parse_len_in("2 in", false), Some(50.8));
        assert_eq!(fmt_len_in(50.8, true), "2");
        assert_eq!(fmt_size_in(25.4, 12.7, true), "1 × 0.5 in");
        assert_eq!(parse_len_in("1.5", true), Some(38.1));
        assert_eq!(parse_len_in("40mm", true), Some(40.0));
    }
}

#[cfg(test)]
#[test]
fn interleaved_windows_merge_preference_edits() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = Store::from_dir(Some(dir.path().into()));
    let mut external = Store::from_dir(Some(dir.path().into()));
    external
        .change(|p| p.appearance = Appearance::Dark)
        .unwrap();
    window.change(|p| p.show_samples = false).unwrap();
    let saved = Store::from_dir(Some(dir.path().into())).settings;
    assert_eq!(saved.appearance, Appearance::Dark);
    assert!(!saved.show_samples);
}
