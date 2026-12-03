//! Reading a tool call's arguments, with errors that tell an agent exactly what to fix.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::Project;

pub struct Args<'a> {
    map: &'a Map<String, Value>,
}

static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);

impl<'a> Args<'a> {
    pub fn new(value: &'a Value) -> Result<Args<'a>, String> {
        match value {
            Value::Object(map) => Ok(Args { map }),
            Value::Null => Ok(Args { map: &EMPTY }),
            _ => Err("Arguments must be a JSON object.".into()),
        }
    }

    pub fn of(map: &'a Map<String, Value>) -> Args<'a> {
        Args { map }
    }

    /// Preserves an explicit null for settings that use it to return to their default.
    pub fn raw(&self, key: &str) -> Option<&'a Value> {
        self.map.get(key)
    }

    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.map.get(key).filter(|v| !v.is_null())
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Refuses keys the tool doesn't take, naming the ones it does.
    pub fn only(&self, allowed: &[&str]) -> Result<(), String> {
        if let Some(key) = self.map.keys().find(|k| !allowed.contains(&k.as_str())) {
            return Err(format!(
                "Unknown argument \"{key}\". This takes: {}.",
                allowed.join(", ")
            ));
        }
        Ok(())
    }

    pub fn str(&self, key: &str) -> Result<&'a str, String> {
        self.opt_str(key)?
            .ok_or_else(|| format!("\"{key}\" is required."))
    }

    pub fn opt_str(&self, key: &str) -> Result<Option<&'a str>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(format!("\"{key}\" must be a string.")),
        }
    }

    pub fn opt_f32(&self, key: &str) -> Result<Option<f32>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_f64()
                .map(|n| n as f32)
                .filter(|n| n.is_finite())
                .map(Some)
                .ok_or_else(|| format!("\"{key}\" must be a number.")),
        }
    }

    pub fn f32(&self, key: &str) -> Result<f32, String> {
        self.opt_f32(key)?
            .ok_or_else(|| format!("\"{key}\" is required."))
    }

    pub fn opt_u32(&self, key: &str) -> Result<Option<u32>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| format!("\"{key}\" must be a whole number.")),
        }
    }

    pub fn opt_u64(&self, key: &str) -> Result<Option<u64>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_u64()
                .map(Some)
                .ok_or_else(|| format!("\"{key}\" must be a whole number.")),
        }
    }

    pub fn u64(&self, key: &str) -> Result<u64, String> {
        self.opt_u64(key)?
            .ok_or_else(|| format!("\"{key}\" is required."))
    }

    pub fn opt_bool(&self, key: &str) -> Result<Option<bool>, String> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(format!("\"{key}\" must be true or false.")),
        }
    }

    pub fn bool_or(&self, key: &str, default: bool) -> Result<bool, String> {
        Ok(self.opt_bool(key)?.unwrap_or(default))
    }

    pub(super) const ITEM_CONFIRMATION: &str = "Check the item and pass confirm: true to continue.";

    pub(super) fn confirm_item(&self) -> Result<(), String> {
        self.confirmed(Self::ITEM_CONFIRMATION)
    }

    pub fn confirmed(&self, refusal: &str) -> Result<(), String> {
        if self.bool_or("confirm", false)? {
            Ok(())
        } else {
            Err(refusal.into())
        }
    }

    pub fn array(&self, key: &str) -> Result<&'a Vec<Value>, String> {
        match self.get(key) {
            Some(Value::Array(items)) => Ok(items),
            Some(_) => Err(format!("\"{key}\" must be an array.")),
            None => Err(format!("\"{key}\" is required.")),
        }
    }

    pub fn path(&self, key: &str) -> Result<PathBuf, String> {
        self.opt_path(key)?
            .ok_or_else(|| format!("\"{key}\" is required."))
    }

    pub fn opt_path(&self, key: &str) -> Result<Option<PathBuf>, String> {
        self.opt_str(key)?.map(expand).transpose()
    }

    pub fn design_path(&self, key: &str) -> Result<PathBuf, String> {
        design_file(self.path(key)?)
    }

    pub fn typed_path(&self, key: &str, extensions: &[&str]) -> Result<PathBuf, String> {
        super::paths::typed(self.path(key)?, extensions)
    }

    pub fn opt_typed_path(
        &self,
        key: &str,
        extensions: &[&str],
    ) -> Result<Option<PathBuf>, String> {
        self.opt_path(key)?
            .map(|path| super::paths::typed(path, extensions))
            .transpose()
    }

    /// A design file to read or change.
    pub fn design(&self) -> Result<(PathBuf, Project), String> {
        let path = self.design_path("path")?;
        let project = Project::load(&path)?;
        Ok((absolute(&path), project))
    }
}

/// A path from an agent: `~` is the home folder, and a relative path is taken from the
/// server's working directory.
fn expand(text: &str) -> Result<PathBuf, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("The path is empty.".into());
    }
    let path = match text.strip_prefix("~/").or((text == "~").then_some("")) {
        Some(rest) => crate::dirs::home_dir()
            .ok_or("The home folder is unknown, so \"~\" can't be used.")?
            .join(rest),
        None => PathBuf::from(text),
    };
    super::paths::confined(&path)
}

/// A design named without its extension, as `create_design` accepts, finds the saved
/// `.peelwell` file.
pub fn design_file(mut path: PathBuf) -> Result<PathBuf, String> {
    if path.extension().is_none() {
        path.set_extension(crate::dirs::DESIGN_EXT);
    }
    super::paths::typed(super::paths::confined(&path)?, &[crate::dirs::DESIGN_EXT])
}

pub fn absolute(path: &Path) -> PathBuf {
    if let Ok(real) = path.canonicalize() {
        return real;
    }
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

/// A variant by index (from 0) or by name.
pub fn variant_index(project: &Project, value: Option<&Value>) -> Result<usize, String> {
    let names: Vec<&str> = project.variants.iter().map(|v| v.name.as_str()).collect();
    pick("variant", &names, value)
}

/// A variant a change applies to: unlike [`variant_index`], it must be named, so a missing
/// argument never falls back to the first variant.
pub fn chosen_variant(project: &Project, value: Option<&Value>) -> Result<usize, String> {
    let value = value
        .filter(|v| !v.is_null())
        .ok_or("\"variant\" is required: an index or a name.")?;
    variant_index(project, Some(value))
}

/// A layer by index (from 0, bottom first) or by name.
pub fn layer_index(project: &Project, value: Option<&Value>) -> Result<usize, String> {
    let names: Vec<&str> = project
        .master
        .layers
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    if names.is_empty() {
        return Err("This design has no layers.".into());
    }
    let value = value
        .filter(|v| !v.is_null())
        .ok_or("\"layer\" is required: an index or a name.")?;
    pick("layer", &names, Some(value))
}

fn pick(what: &str, names: &[&str], value: Option<&Value>) -> Result<usize, String> {
    let list = || {
        names
            .iter()
            .enumerate()
            .take(40)
            .map(|(i, n)| format!("{i}: {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match value {
        None | Some(Value::Null) => Ok(0),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(|i| i as usize)
            .filter(|i| *i < names.len())
            .ok_or_else(|| format!("There is no {what} {n}. The {what}s are {}.", list())),
        Some(Value::String(name)) => {
            let mut exact = names.iter().enumerate().filter(|(_, n)| *n == name);
            match (exact.next(), exact.next()) {
                (Some((i, _)), None) => return Ok(i),
                (Some(_), Some(_)) => {
                    return Err(format!(
                        "More than one {what} is called \"{name}\"; use its index. The {what}s are {}.",
                        list()
                    ));
                }
                _ => {}
            }
            let folded = name.trim().to_lowercase();
            let mut matches = names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.trim().to_lowercase() == folded);
            match (matches.next(), matches.next()) {
                (Some((i, _)), None) => Ok(i),
                (Some(_), Some(_)) => Err(format!(
                    "More than one {what} is called \"{name}\"; use its index. The {what}s are {}.",
                    list()
                )),
                _ => Err(format!(
                    "There is no {what} called \"{name}\". The {what}s are {}.",
                    list()
                )),
            }
        }
        Some(_) => Err(format!("\"{what}\" must be an index or a name.")),
    }
}
