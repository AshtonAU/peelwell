//! Per-user consumables. Inventory edits from different processes share a stable lock file.
use crate::{Media, dirs, printers::Model};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub mod supplies;
pub mod usage;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub material: String,
    pub finish: String,
    pub across_mm: f32,
    pub along_mm: f32,
    pub media: Media,
    pub families: Vec<String>,
    pub labels_per_roll: u32,
    pub colour: String,
    pub threshold: Option<u32>,
}

impl Product {
    pub fn is_low(&self, total: u64) -> bool {
        total < u64::from(self.threshold.unwrap_or(self.labels_per_roll))
    }

    pub fn fits(&self, model: &Model) -> bool {
        self.families.iter().any(|family| {
            model.name.eq_ignore_ascii_case(family)
                || model
                    .name
                    .split('_')
                    .next()
                    .is_some_and(|base| base.eq_ignore_ascii_case(family))
        })
    }

    pub fn fits_design(&self, master: &crate::Master) -> bool {
        master.printer_model().is_some_and(|model| {
            let (across_mm, along_mm) =
                crate::labels::roll_size(&model, master.width_mm, master.height_mm);
            self.fits(&model)
                && self.media == master.media()
                && crate::labels::same_size(
                    crate::labels::Preset {
                        across_mm,
                        along_mm,
                    },
                    crate::labels::Preset {
                        across_mm: self.across_mm,
                        along_mm: self.along_mm,
                    },
                )
        })
    }

    fn validate(&self) -> Result<(), String> {
        if ![
            &self.id,
            &self.name,
            &self.material,
            &self.finish,
            &self.colour,
        ]
        .into_iter()
        .all(|s| text_ok(s))
            || preview_rgb(&self.colour).is_none()
            || self.labels_per_roll == 0
            || self.families.is_empty()
            || !self.families.iter().all(|s| text_ok(s))
            || !crate::units::label_side_ok(self.across_mm)
            || !crate::units::label_side_ok(self.along_mm)
        {
            return Err(crate::diag!("inventory.product_required"; "Enter a product name, material, finish, colour, printer family, size and full roll count.").into());
        }
        Ok(())
    }
}

fn text_ok(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= crate::units::STOCK_TEXT_BYTES
        && !value.chars().any(char::is_control)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Sealed,
    Open,
    Loaded(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Roll {
    pub id: u64,
    pub product: String,
    pub remaining: u32,
    pub note: String,
    pub status: Status,
    /// The ID on the roll's tag, as 16 hex digits, once a printer has reported this roll.
    /// Older stock files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// The labels a full roll holds by its own tag, where that differs from the product's
    /// count. Rolls without a tag reading use the product's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity: Option<u32>,
}

impl Roll {
    /// The labels this roll held when full: its tag's count, else its product's.
    pub fn full(&self, product: &Product) -> u32 {
        self.capacity.unwrap_or(product.labels_per_roll)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Ribbon {
    pub id: u64,
    pub printer_family: String,
    pub colour: String,
    pub capacity_mm: u32,
    pub remaining_mm: u32,
    pub status: Status,
}

// Family on the roll, compatible cartridge, and nominal length in millimetres. The lengths are
// NIIMBOT's own ratings, "up to 24 m" for M2 ribbons and "up to 26 m" for M3 ribbons: no printer
// reports a ribbon's length, so a new ribbon's remaining length is an estimate from these, and
// the owner can correct it in Stock.
pub(crate) const RIBBON_FAMILIES: [(&str, &str, u32); 3] = [
    ("M2", "M2", 24_000),
    ("M2_H", "M2", 24_000),
    ("M3", "M3", 26_000),
];

pub(crate) fn ribbon_spec(family: &str) -> Option<(&'static str, u32)> {
    RIBBON_FAMILIES
        .iter()
        .find_map(|&(name, cartridge, mm)| (name == family).then_some((cartridge, mm)))
}

impl Ribbon {
    /// M2_H is the M2 family identifier returned by the printer.
    pub fn fits(&self, printer: &str) -> bool {
        self.printer_family == printer
            || ribbon_spec(&self.printer_family).is_some_and(|(cartridge, _)| {
                ribbon_spec(printer).is_some_and(|(other, _)| other == cartridge)
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stock {
    // Set under the inventory lock for the duration of a durable edit.
    #[serde(skip)]
    printing: bool,
    version: u32,
    next_id: u64,
    pub products: Vec<Product>,
    pub rolls: Vec<Roll>,
    pub ribbons: Vec<Ribbon>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) usage: BTreeMap<String, usage::Usage>,
    /// Rolls whose labels the owner counted by hand, against the printer's own count.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) counted: Vec<supplies::Counted>,
}

impl Default for Stock {
    fn default() -> Self {
        Self {
            printing: false,
            version: 1,
            next_id: 1,
            products: crate::labels::stock_products(),
            rolls: Vec::new(),
            ribbons: Vec::new(),
            usage: BTreeMap::new(),
            counted: Vec::new(),
        }
    }
}

impl Stock {
    fn path() -> Result<PathBuf, String> {
        dirs::state_dir()
            .map(|dir| dir.join("stock.json"))
            .ok_or_else(|| {
                crate::diag!("inventory.folder"; "Cannot locate the stock folder.").into()
            })
    }

    pub fn load() -> Result<Self, String> {
        Self::read(&Self::path()?)
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(crate::diag!("inventory.read_error", detail = e)),
        };
        let limit = crate::units::MAX_STOCK_BYTES;
        let data = crate::dirs::read_bounded(
            file,
            limit as usize,
            &crate::diag!("inventory.too_large", size = limit / (1024 * 1024)),
        )
        .map_err(|e| {
            if e.kind() == ErrorKind::InvalidData {
                e.to_string()
            } else {
                crate::diag!("inventory.read_error", detail = e)
            }
        })?;
        let stock: Self = serde_json::from_slice(&data)
            .map_err(|e| crate::diag!("inventory.read_error", detail = e))?;
        stock.validate()?;
        Ok(stock)
    }

    /// Pin the loaded assignments before reserving a run, including runs for which
    /// neither consumable is tracked. The operating system releases the lock on exit.
    pub fn hold_loaded_stock() -> Result<File, String> {
        let file = Self::print_lock(&Self::path()?)?;
        file.lock_shared()
            .map_err(|e| crate::diag!("inventory.read_error", detail = e))?;
        Ok(file)
    }

    pub fn print_lock(path: &Path) -> Result<File, String> {
        let io = |e: std::io::Error| crate::diag!("inventory.read_error", detail = e);
        fs::create_dir_all(
            path.parent()
                .ok_or(crate::diag!("inventory.folder"; "Missing stock folder."))?,
        )
        .map_err(io)?;
        crate::dirs::open_lock(path.with_extension("printing.lock")).map_err(io)
    }

    fn print_activity(path: &Path) -> Result<(File, bool), String> {
        let lock = Self::print_lock(path)?;
        let active = match lock.try_lock() {
            Ok(()) => false,
            Err(std::fs::TryLockError::WouldBlock) => true,
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(crate::diag!("inventory.read_error", detail = e));
            }
        };
        Ok((lock, active))
    }

    /// Retain this lock through the revision check and durable manual count.
    pub fn hold_reconciliation() -> Result<File, String> {
        let (lock, active) = Self::print_activity(&Self::path()?)?;
        if active {
            return Err(crate::diag!("workflow.print.wait_before_reconciling").into());
        }
        Ok(lock)
    }

    pub fn check_abandoned_checkpoint(project: &crate::Project) -> Result<(), String> {
        let _activity = Self::hold_reconciliation()?;
        project.check_saved_revision()
    }

    fn require_idle(&self) -> Result<(), String> {
        if self.printing {
            return Err(crate::diag!("inventory.printing").into());
        }
        Ok(())
    }

    pub fn update<T>(edit: impl FnOnce(&mut Stock) -> Result<T, String>) -> Result<T, String> {
        Self::update_at(&Self::path()?, edit)
    }

    /// Hold the inventory writer lock while taking or restoring a snapshot.
    pub fn lock(path: &Path) -> Result<File, String> {
        let io = |e: std::io::Error| crate::diag!("inventory.save_error", detail = e);
        fs::create_dir_all(
            path.parent()
                .ok_or(crate::diag!("inventory.folder"; "Missing stock folder."))?,
        )
        .map_err(io)?;
        let lock = crate::dirs::open_lock(path.with_extension("lock")).map_err(io)?;
        lock.lock().map_err(io)?;
        Ok(lock)
    }

    fn update_at<T>(
        path: &Path,
        edit: impl FnOnce(&mut Stock) -> Result<T, String>,
    ) -> Result<T, String> {
        let _lock = Self::lock(path)?;
        let io = |e: std::io::Error| crate::diag!("inventory.save_error", detail = e);
        let mut stock = Self::read(path)?;
        // While this edit holds the exclusive lock no run can start. If a run
        // already holds a shared lock, only edits that preserve its supplies may proceed.
        let (_activity, printing) = Self::print_activity(path)?;
        stock.printing = printing;
        let result = edit(&mut stock)?;
        stock.validate()?;
        let data = serde_json::to_vec_pretty(&stock).map_err(|e| e.to_string())?;
        if data.len() as u64 > crate::units::MAX_STOCK_BYTES {
            return Err(crate::diag!("inventory.size_limit").into());
        }
        dirs::atomic_write(path, &data).map_err(io)?;
        Ok(result)
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(crate::diag!("inventory.version", version = self.version));
        }
        let mut products = BTreeMap::new();
        for p in &self.products {
            p.validate()?;
            if products.insert(&p.id, p).is_some() {
                return Err(crate::diag!("inventory.duplicate"; "Duplicate stock product.").into());
            }
        }
        let mut ids = HashSet::new();
        let mut loaded = HashSet::new();
        let mut tags = HashSet::new();
        for r in &self.rolls {
            if let Some(tag) = &r.tag
                && (!supplies::valid_tag(tag) || !tags.insert(tag))
            {
                return Err(
                    crate::diag!("inventory.roll_invalid"; "Invalid roll count, note or number.")
                        .into(),
                );
            }
            let p = products
                .get(&r.product)
                .ok_or(crate::diag!("inventory.missing"; "Unknown roll product."))?;
            if r.remaining > r.full(p)
                || r.capacity
                    .is_some_and(|n| n == 0 || n > u32::from(u16::MAX))
                || r.note.len() > crate::units::STOCK_NOTE_BYTES
                || !ids.insert(r.id)
            {
                return Err(
                    crate::diag!("inventory.roll_invalid"; "Invalid roll count, note or number.")
                        .into(),
                );
            }
            check_loaded(&r.status, &mut loaded)?;
        }
        loaded.clear();
        for r in &self.ribbons {
            if r.remaining_mm > r.capacity_mm
                || r.capacity_mm == 0
                || ribbon_spec(&r.printer_family).is_none()
                || !text_ok(&r.colour)
                || !ids.insert(r.id)
            {
                return Err(crate::diag!("inventory.ribbon_invalid"; "Invalid ribbon.").into());
            }
            check_loaded(&r.status, &mut loaded)?;
        }
        if self.next_id == 0 || ids.iter().any(|id| *id == 0 || *id >= self.next_id) {
            return Err(
                crate::diag!("inventory.item_invalid"; "Invalid stock item number.").into(),
            );
        }
        if !supplies::counts_valid(&self.counted) {
            return Err(
                crate::diag!("inventory.roll_invalid"; "Invalid roll count, note or number.")
                    .into(),
            );
        }
        if !self.usage.values().all(|usage| usage.valid(self)) {
            return Err(
                crate::diag!("inventory.reservation_invalid"; "Invalid stock reservation.").into(),
            );
        }
        Ok(())
    }

    pub fn total(&self, product: &str) -> u64 {
        self.rolls
            .iter()
            .filter(|r| r.product == product)
            .map(|r| u64::from(r.remaining))
            .sum()
    }

    pub fn product_for_proof(
        &self,
        model: &Model,
        media: Media,
        colour: crate::Stock,
        selected: Option<&Selection>,
        size: crate::labels::Preset,
        loaded: Option<&str>,
    ) -> Option<&Product> {
        self.products
            .iter()
            .filter(|p| p.matches_proof(model, media, selected, size))
            .max_by_key(|p| {
                (
                    Some(p.id.as_str()) == loaded,
                    p.shows_colour(colour),
                    self.total(&p.id),
                )
            })
    }

    pub fn on_hand(&self, product: &str, observed: Option<(u64, u32)>) -> (usize, u64) {
        self.rolls
            .iter()
            .filter(|r| r.product == product)
            .map(|r| {
                observed
                    .filter(|(id, _)| *id == r.id)
                    .map_or(r.remaining, |(_, left)| left)
            })
            .filter(|&n| n > 0)
            .fold((0, 0), |(rolls, labels), n| {
                (rolls + 1, labels + u64::from(n))
            })
    }

    pub fn remove_product(&mut self, id: &str) -> Result<(), String> {
        if self.rolls.iter().any(|roll| roll.product == id) {
            return Err(crate::diag!("inventory.remove_rolls").into());
        }
        let index = self
            .products
            .iter()
            .position(|p| p.id == id)
            .ok_or(crate::diag!("inventory.missing"; "Unknown stock product."))?;
        self.products.remove(index);
        Ok(())
    }

    pub fn update_roll(
        &mut self,
        id: u64,
        remaining: Option<u32>,
        note: Option<&str>,
    ) -> Result<(), String> {
        self.require_idle()?;
        if let Some(count) = remaining {
            self.adjust_roll(id, count)?;
        }
        let roll = self
            .rolls
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or(crate::diag!("inventory.missing"; "Unknown roll."))?;
        if let Some(note) = note {
            if note.len() > crate::units::STOCK_NOTE_BYTES {
                return Err(crate::diag!("inventory.note_limit").into());
            }
            roll.note = note.into();
        }
        Ok(())
    }

    pub fn update_ribbon(
        &mut self,
        id: u64,
        remaining: Option<u32>,
        colour: Option<&str>,
    ) -> Result<(), String> {
        self.require_idle()?;
        if self.has_pending_item(id) {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before adjusting this ribbon.").into());
        }
        if let Some(count) = remaining {
            self.adjust_ribbon(id, count)?;
        }
        let ribbon = self
            .ribbons
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or(crate::diag!("inventory.missing"; "Unknown ribbon."))?;
        if let Some(colour) = colour {
            if !text_ok(colour) {
                return Err(crate::diag!("inventory.colour"; "Enter a ribbon colour.").into());
            }
            ribbon.colour = colour.into();
        }
        Ok(())
    }

    pub fn upsert_product(&mut self, product: Product) -> Result<(), String> {
        self.require_idle()?;
        if self
            .rolls
            .iter()
            .any(|r| r.product == product.id && self.has_pending_item(r.id))
        {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before changing this product.").into());
        }
        product.validate()?;
        if self
            .rolls
            .iter()
            .any(|r| r.product == product.id && r.remaining > r.full(&product))
        {
            return Err(
                crate::diag!("inventory.over_capacity"; "A roll holds more than the new capacity.")
                    .into(),
            );
        }
        if let Some(p) = self.products.iter_mut().find(|p| p.id == product.id) {
            *p = product
        } else {
            self.products.push(product)
        }
        Ok(())
    }

    pub fn add_rolls(&mut self, product: &str, qty: u32, note: &str) -> Result<Vec<u64>, String> {
        if !crate::units::STOCK_RECEIVE_ROLLS.contains(&qty)
            || note.len() > crate::units::STOCK_NOTE_BYTES
        {
            return Err(crate::diag!("inventory.receive_error"; "Add 1 to 1000 rolls and a note of up to 1024 bytes.").into());
        }
        let remaining = self
            .products
            .iter()
            .find(|p| p.id == product)
            .ok_or(crate::diag!("inventory.missing"; "Unknown stock product."))?
            .labels_per_roll;
        let end = self
            .next_id
            .checked_add(u64::from(qty))
            .ok_or(crate::diag!("inventory.id_limit"; "No stock numbers left."))?;
        let ids: Vec<_> = (self.next_id..end).collect();
        self.next_id = end;
        self.rolls.extend(ids.iter().map(|id| Roll {
            id: *id,
            product: product.to_owned(),
            remaining,
            note: note.to_owned(),
            status: Status::Sealed,
            tag: None,
            capacity: None,
        }));
        Ok(ids)
    }

    pub fn add_ribbon(&mut self, family: &str, colour: &str) -> Result<u64, String> {
        let (_, capacity_mm) = ribbon_spec(family)
            .ok_or(crate::diag!("inventory.ribbon_family"; "Choose an M2 or M3 ribbon."))?;
        if !text_ok(colour) {
            return Err(crate::diag!("inventory.colour"; "Enter a ribbon colour.").into());
        }
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or(crate::diag!("inventory.id_limit"; "No stock numbers left."))?;
        self.ribbons.push(Ribbon {
            id,
            printer_family: family.into(),
            colour: colour.into(),
            capacity_mm,
            remaining_mm: capacity_mm,
            status: Status::Sealed,
        });
        Ok(id)
    }

    pub fn loaded_roll(&self, printer: &str) -> Option<(&Product, &Roll)> {
        let roll = self
            .rolls
            .iter()
            .find(|r| matches!(&r.status,Status::Loaded(p) if p==printer))?;
        Some((self.products.iter().find(|p| p.id == roll.product)?, roll))
    }
    pub fn loaded_ribbon(&self, printer: &str) -> Option<&Ribbon> {
        self.ribbons
            .iter()
            .find(|r| matches!(&r.status,Status::Loaded(p) if p==printer))
    }
    pub fn set_loaded_roll(&mut self, printer: &str, id: Option<u64>) -> Result<(), String> {
        self.require_idle()?;
        let loaded = self.loaded_roll(printer).map(|(_, r)| r.id);
        if loaded != id
            && [loaded, id]
                .into_iter()
                .flatten()
                .any(|id| self.has_pending_item(id))
        {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before changing the loaded roll.").into());
        }
        if id.is_some_and(|id| !self.rolls.iter().any(|r| r.id == id && r.remaining > 0)) {
            return Err(crate::diag!("inventory.nonempty_roll").into());
        }
        assign(
            printer,
            id,
            self.rolls.iter_mut().map(|r| (r.id, &mut r.status)),
        )
    }
    pub fn set_loaded_ribbon(&mut self, printer: &str, id: Option<u64>) -> Result<(), String> {
        self.require_idle()?;
        let loaded = self.loaded_ribbon(printer).map(|r| r.id);
        if loaded != id
            && [loaded, id]
                .into_iter()
                .flatten()
                .any(|id| self.has_pending_item(id))
        {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before changing the loaded ribbon.").into());
        }
        if id.is_some_and(|id| {
            !self
                .ribbons
                .iter()
                .any(|r| r.id == id && r.remaining_mm > 0)
        }) {
            return Err(crate::diag!("inventory.nonempty_ribbon").into());
        }
        assign(
            printer,
            id,
            self.ribbons.iter_mut().map(|r| (r.id, &mut r.status)),
        )
    }
    pub fn adjust_roll(&mut self, id: u64, remaining: u32) -> Result<(), String> {
        self.require_idle()?;
        if self.has_pending_item(id) {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before adjusting this roll.").into());
        }
        let roll = self
            .rolls
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or(crate::diag!("inventory.missing"; "Unknown roll."))?;
        let product = self
            .products
            .iter()
            .find(|p| p.id == roll.product)
            .ok_or(crate::diag!("inventory.missing"; "Unknown roll product."))?;
        let full = roll.full(product);
        if remaining > full {
            return Err(
                crate::diag!("inventory.over_capacity"; "Count exceeds the full roll.").into(),
            );
        }
        roll.remaining = remaining;
        if remaining < full && roll.status == Status::Sealed {
            roll.status = Status::Open
        }
        Ok(())
    }
    pub fn adjust_ribbon(&mut self, id: u64, remaining_mm: u32) -> Result<(), String> {
        self.require_idle()?;
        if self.has_pending_item(id) {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before adjusting this ribbon.").into());
        }
        let r = self
            .ribbons
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or(crate::diag!("inventory.missing"; "Unknown ribbon."))?;
        if remaining_mm > r.capacity_mm {
            return Err(
                crate::diag!("inventory.ribbon_capacity_error"; "Length exceeds the full ribbon.")
                    .into(),
            );
        }
        r.remaining_mm = remaining_mm;
        if r.status == Status::Sealed && remaining_mm < r.capacity_mm {
            r.status = Status::Open
        }
        Ok(())
    }
    pub fn remove_ribbon(&mut self, id: u64) -> Result<(), String> {
        if self.has_pending_item(id) {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before removing this ribbon.").into());
        }
        let index = self
            .ribbons
            .iter()
            .position(|r| r.id == id)
            .ok_or(crate::diag!("inventory.missing"; "Unknown ribbon."))?;
        if matches!(self.ribbons[index].status, Status::Loaded(_)) {
            return Err(
                crate::diag!("inventory.unload_first"; "Unload the ribbon before removing it.")
                    .into(),
            );
        }
        self.ribbons.remove(index);
        Ok(())
    }
    pub fn remove_roll(&mut self, id: u64) -> Result<(), String> {
        if self.has_pending_item(id) {
            return Err(crate::diag!("inventory.pending"; "Count the outstanding run before removing this roll.").into());
        }
        let index = self
            .rolls
            .iter()
            .position(|r| r.id == id)
            .ok_or(crate::diag!("inventory.missing"; "Unknown roll."))?;
        if matches!(self.rolls[index].status, Status::Loaded(_)) {
            return Err(
                crate::diag!("inventory.unload_first"; "Unload the roll before removing it.")
                    .into(),
            );
        }
        self.rolls.remove(index);
        Ok(())
    }
}

fn check_loaded<'a>(status: &'a Status, loaded: &mut HashSet<&'a str>) -> Result<(), String> {
    if let Status::Loaded(p) = status
        && (!text_ok(p) || !loaded.insert(p))
    {
        return Err(
            crate::diag!("inventory.assignment"; "Invalid loaded stock assignment.").into(),
        );
    }
    Ok(())
}

fn assign<'a>(
    printer: &str,
    selected: Option<u64>,
    items: impl Iterator<Item = (u64, &'a mut Status)>,
) -> Result<(), String> {
    if !text_ok(printer) {
        return Err(crate::diag!("inventory.choose_printer").into());
    }
    for (id, status) in items {
        if Some(id) == selected {
            *status = Status::Loaded(printer.to_owned())
        } else if matches!(status,Status::Loaded(p) if p==printer) {
            *status = Status::Open
        }
    }
    Ok(())
}

/// The product chosen for a design. Preserve its display colour even on another computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub id: String,
    pub name: String,
    pub colour: String,
}
impl From<&Product> for Selection {
    fn from(p: &Product) -> Self {
        Self {
            id: p.id.clone(),
            name: p.name.clone(),
            colour: p.colour.clone(),
        }
    }
}
impl Selection {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !text_ok(&self.id) || !text_ok(&self.name) || preview_rgb(&self.colour).is_none() {
            return Err(crate::diag!("inventory.selection").into());
        }
        Ok(())
    }
}

/// RGB paper colour for a finish name or six-digit hex colour.
pub fn preview_rgb(value: &str) -> Option<[u8; 3]> {
    let value = value.trim().to_ascii_lowercase();
    if let Some(hex) = value.strip_prefix('#')
        && hex.len() == 6
        && hex.bytes().all(|c| c.is_ascii_hexdigit())
    {
        let rgb = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        return Some([rgb[1], rgb[2], rgb[3]]);
    }
    if let Some(stock) = crate::Stock::from_name(&value) {
        return Some(stock.rgb());
    }
    Some(match value.as_str() {
        "clear" => crate::Stock::White.rgb(),
        "black" => [32, 32, 32],
        "green" => [96, 160, 104],
        "blue" => [109, 154, 221],
        "red" => [210, 87, 85],
        "purple" => [162, 122, 186],
        "yellow" => [242, 212, 91],
        "orange" => [235, 158, 86],
        "pink" => [235, 169, 194],
        "kraft" | "brown" => [184, 148, 102],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LASER: &str = "m2-laser-silver-40x20";
    #[test]
    fn catalogue_counts_apply_to_a_finish_and_size() {
        let stock = Stock::default();
        stock.validate().unwrap();
        assert_eq!(
            crate::labels::tagged_product_id("NB595"),
            Some("m2-white-50x30")
        );
        assert_eq!(crate::labels::tagged_product_id("50x30"), None);
        for (id, count) in [
            (LASER, 345),
            ("m2-brushed-silver-40x20", 260),
            ("m2-white-40x20", 325),
            ("b-white-40x20", 320),
        ] {
            assert_eq!(
                stock
                    .products
                    .iter()
                    .find(|p| p.id == id)
                    .unwrap()
                    .labels_per_roll,
                count
            );
        }
    }

    #[test]
    fn reopen_after_concurrent_receipts_and_failed_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stock.json");
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| {
                    Stock::update_at(&path, |stock| stock.add_rolls(LASER, 2, "delivery")).unwrap()
                });
            }
        });
        let (a, b, r) = Stock::update_at(&path, |stock| {
            let (a, b) = (stock.rolls[0].id, stock.rolls[1].id);
            stock.set_loaded_roll("press", Some(a))?;
            stock.set_loaded_roll("press", Some(b))?;
            stock.adjust_roll(b, 212)?;
            let r = stock.add_ribbon("M3", "Black")?;
            stock.set_loaded_ribbon("press", Some(r))?;
            Ok((a, b, r))
        })
        .unwrap();
        assert!(
            Stock::update_at(&path, |stock| {
                stock.adjust_roll(a, 3)?;
                stock.adjust_roll(b, 346)
            })
            .is_err()
        );
        let stock = Stock::read(&path).unwrap();
        assert_eq!(stock.total(LASER), 11 * 345 + 212);
        let mut product = stock
            .products
            .iter()
            .find(|p| p.id == LASER)
            .unwrap()
            .clone();
        product.threshold = None;
        assert!(product.is_low(u64::from(product.labels_per_roll - 1)));
        assert!(!product.is_low(u64::from(product.labels_per_roll)));
        product.threshold = Some(4);
        assert!(product.is_low(3));
        assert!(!product.is_low(4));
        assert_eq!(stock.rolls[0].status, Status::Open);
        assert_eq!(stock.loaded_roll("press").unwrap().1.id, b);
        assert_eq!(stock.loaded_ribbon("press").unwrap().id, r);
        assert_eq!(stock.loaded_ribbon("press").unwrap().remaining_mm, 26_000);
    }

    #[test]
    fn assignments_stay_fixed_during_a_run_without_tracked_supplies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stock.json");
        let (roll, ribbon) = Stock::update_at(&path, |stock| {
            Ok((
                stock.add_rolls(LASER, 1, "")?[0],
                stock.add_ribbon("M3", "black")?,
            ))
        })
        .unwrap();
        let active = Stock::print_lock(&path).unwrap();
        active.lock_shared().unwrap();
        assert!(
            Stock::update_at(&path, |stock| stock.set_loaded_roll("press", Some(roll))).is_err()
        );
        assert!(
            Stock::update_at(&path, |stock| stock
                .set_loaded_ribbon("press", Some(ribbon)))
            .is_err()
        );
        assert_eq!(
            Stock::read(&path).unwrap().assignment("press"),
            (None, None)
        );
        drop(active);
        Stock::update_at(&path, |stock| {
            stock.set_loaded_roll("press", Some(roll))?;
            stock.set_loaded_ribbon("press", Some(ribbon))
        })
        .unwrap();
    }

    #[test]
    fn refuse_to_replace_unreadable_stock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stock.json");
        let mut value = serde_json::to_value(Stock::default()).unwrap();
        value["version"] = 2.into();
        let bytes = serde_json::to_vec(&value).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(Stock::update_at(&path, |s| s.add_rolls(LASER, 1, "")).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn an_oversized_stock_file_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stock.json");
        let size = crate::units::MAX_STOCK_BYTES + 1;
        File::create(&path).unwrap().set_len(size).unwrap();
        let error = Stock::read(&path).unwrap_err();
        assert_eq!(error, crate::diag!("inventory.too_large", size = 16));
        assert!(Stock::update_at(&path, |s| s.add_rolls(LASER, 1, "")).is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), size);
    }
}
