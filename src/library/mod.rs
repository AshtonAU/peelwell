//! The local catalogue: every design this computer has opened or saved, and the projects the
//! user names. Design files stay the source of truth for artwork and production
//! records; the catalogue keeps their identities, locations, project filing, search text and
//! thumbnails. Updates merge under a lock shared by every Peelwell window.
//!
//! `catalogue.json` replaces the 48-entry `library.json` used by earlier builds. That file is
//! never rewritten. Its entries are imported, and anything a still-running older window adds
//! later is merged on the next refresh.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use peelwell::{Mask, Project, Ribbon, Stock, new_id};
use rune::{Pixels, TextEdit};
use serde::{Deserialize, Serialize};

pub mod backup;
mod migrate;
mod store;
mod thumbnail;

use migrate::*;
pub use store::canonical;
pub use store::read_bounded;
use store::*;

/// Version 3 groups designs into named projects. Version 2 assigned customers directly.
const CATALOGUE_VERSION: u8 = 3;
pub const RECENT_LIMIT: usize = 48;
const MAX_PINS: usize = 12;
const MAX_DESIGNS: usize = 10_000;
const MAX_CUSTOMERS: usize = 5_000;
const MAX_PROJECTS: usize = 5_000;
const MAX_THUMB_W: u32 = 320;
const MAX_THUMB_H: u32 = 152;
const CATALOGUE_SIZE_LIMIT: u64 = 128 * 1024 * 1024;
const LEGACY_SIZE_LIMIT: u64 = 8 * 1024 * 1024;
/// Rows rendered before "Show more", so a large catalogue stays quick to draw.
pub const PAGE: usize = 60;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// Keep ordinary paths readable in JSON while supporting arbitrary Unix file names.
#[cfg(unix)]
mod native_path {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::{
        ffi::OsString,
        os::unix::ffi::{OsStrExt, OsStringExt},
        path::{Path, PathBuf},
    };

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Repr {
        Text(String),
        Bytes(Vec<u8>),
    }

    pub fn serialize<S: Serializer>(p: &Path, s: S) -> Result<S::Ok, S::Error> {
        match p.to_str() {
            Some(v) => s.serialize_str(v),
            None => s.serialize_bytes(p.as_os_str().as_bytes()),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<PathBuf, D::Error> {
        Ok(match Repr::deserialize(de)? {
            Repr::Text(v) => PathBuf::from(v),
            Repr::Bytes(v) => PathBuf::from(OsString::from_vec(v)),
        })
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Thumbnail {
    mask: Mask,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paper: Option<[u8; 3]>,
    stock: Stock,
    ribbon: Ribbon,
}

#[derive(Clone)]
pub struct Preview {
    pub pixels: Pixels,
    pub ratio: f32,
}

pub struct Sample {
    pub variant: usize,
    pub name: String,
    pub stock: Stock,
    pub ribbon: Ribbon,
    pub preview: Preview,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct VariantName {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// One saved label design (a `.peelwell` file) in the catalogue. `id` matches the identity
/// embedded in the file, or, for a file saved before identities existed, the one it receives on
/// its next explicit save. Its project grouping lives only here, never in the file.
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    #[cfg_attr(unix, serde(with = "native_path"))]
    pub path: PathBuf,
    pub title: String,
    pub width_mm: f32,
    pub height_mm: f32,
    #[serde(default)]
    pub variants: Vec<VariantName>,
    pub variant_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<(String, peelwell::order::JobStatus)>,
    pub last_used: u64,
    #[serde(default)]
    pub pinned: bool,
    /// The project this design is filed under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Version 2 assigned a customer directly; read only to migrate it into a project.
    #[serde(default, skip_serializing)]
    customer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Production totals as last seen in the file, for project overviews.
    #[serde(default)]
    pub proofs: usize,
    #[serde(default)]
    pub ordered: u64,
    #[serde(default)]
    pub printed: u64,
    #[serde(default)]
    pub unconfirmed: u64,
    /// The printer model the design is laid out for, as last seen in the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preview: Option<Thumbnail>,
}

impl Record {
    fn describe(&mut self, project: &Project) {
        self.title = project.title.clone();
        self.width_mm = project.master.width_mm;
        self.height_mm = project.master.height_mm;
        self.variant_count = project.variants.len();
        self.printer = Some(project.master.printer_name().to_string());
        self.variants = project
            .variants
            .iter()
            .map(|v| VariantName {
                name: v.name.clone(),
                detail: v.detail.clone(),
            })
            .collect();
        if let Some(source) = project.identity.as_ref().and_then(|i| i.source.clone()) {
            self.source = Some(source);
        }
        self.count_production(project);
        self.preview = Thumbnail::from_project(project, 0);
        self.last_used = now();
    }

    fn count_production(&mut self, project: &Project) {
        self.job = project
            .job_card
            .as_ref()
            .map(|c| (c.reference.clone(), project.job_status()));
        self.proofs = project.approvals.len();
        // A proof continuing a run in another mode orders nothing new.
        self.ordered = project
            .approvals
            .iter()
            .filter(|a| a.variant_quantity.is_none())
            .map(|a| u64::from(a.quantity))
            .sum();
        self.printed = project
            .approvals
            .iter()
            .map(|a| u64::from(a.confirmed))
            .sum();
        self.unconfirmed = project
            .approvals
            .iter()
            .map(|a| u64::from(a.sent.saturating_sub(a.confirmed)))
            .sum();
    }

    fn new(id: String, path: PathBuf, project: &Project) -> Self {
        let mut record = Record {
            id,
            path,
            title: String::new(),
            width_mm: 0.0,
            height_mm: 0.0,
            variants: Vec::new(),
            variant_count: 0,
            job: None,
            last_used: 0,
            pinned: false,
            group: None,
            customer: None,
            source: None,
            proofs: 0,
            ordered: 0,
            printed: 0,
            unconfirmed: 0,
            printer: None,
            preview: None,
        };
        record.describe(project);
        record
    }

    /// The first variant whose name or detail contains `query`, for explaining a match.
    pub fn matching_variant(&self, query: &str) -> Option<&VariantName> {
        if query.is_empty() {
            return None;
        }
        self.variants.iter().find(|v| {
            v.name.to_lowercase().contains(query) || v.detail.to_lowercase().contains(query)
        })
    }
}

/// Customer details recorded by earlier builds. Peelwell no longer shows or edits them, but
/// they stay in the catalogue file exactly as written so nothing anyone entered is lost.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
struct Customer {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    contact: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    email: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notes: String,
    #[serde(default)]
    created: u64,
}

/// A named project: wherever someone keeps related label designs together, such as
/// "Corner Bakery", "Pantry" or "Warehouse".
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// Customer details an earlier build linked to this project. Preserved, never shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    customer: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing)]
    pub collapsed: bool,
    #[serde(default)]
    pub created: u64,
}

/// `text` trimmed, or `None` when it's longer than `max` characters or spans lines.
fn clean_line(text: &str, max: usize) -> Option<String> {
    let text = text.trim().to_string();
    if text.chars().count() > max || text.chars().any(char::is_control) {
        return None;
    }
    Some(text)
}

fn project_name(name: &str) -> Result<String, String> {
    const MAX: usize = 120;
    let Some(name) = clean_line(name, MAX) else {
        return Err(tn!("catalogue.project_name.too_long", MAX));
    };
    if name.is_empty() {
        return Err(t!("catalogue.project_name.empty").into());
    }
    Ok(name)
}

#[derive(Serialize, Deserialize)]
struct Catalogue {
    #[serde(skip)]
    warning: Option<String>,
    version: u8,
    #[serde(default, rename = "projects")]
    designs: Vec<Record>,
    #[serde(default)]
    customers: Vec<Customer>,
    #[serde(default, rename = "groups")]
    projects: Vec<Group>,
    /// Digest of the last `library.json` merged, so entries an older window adds still arrive
    /// without reviving ones removed here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rejected_legacy_digest: Option<String>,
}

impl Default for Catalogue {
    fn default() -> Self {
        Self {
            warning: None,
            version: CATALOGUE_VERSION,
            designs: Vec::new(),
            customers: Vec::new(),
            projects: Vec::new(),
            legacy_digest: None,
            rejected_legacy_digest: None,
        }
    }
}

/// An entry in an earlier build's 48-project `library.json`.
#[derive(Deserialize)]
struct LegacyEntry {
    #[cfg_attr(unix, serde(with = "native_path"))]
    path: PathBuf,
    title: String,
    width_mm: f32,
    height_mm: f32,
    variants: usize,
    last_used: u64,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    preview: Option<Thumbnail>,
}

#[derive(Deserialize)]
struct LegacyIndex {
    version: u8,
    entries: Vec<LegacyEntry>,
}

/// How an opened or saved file relates to the catalogue.
#[derive(Debug, PartialEq)]
pub enum Link {
    Linked {
        id: String,
        moved_from: Option<PathBuf>,
    },
    /// Another existing file is already linked under this file's identity, typically an
    /// operating-system copy. Nothing changed.
    Conflict { id: String, original: PathBuf },
    /// The catalogue couldn't be read or written; the warning explains why.
    Unavailable,
}

/// What the main library area shows.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Filter {
    /// Pinned designs, recent work and every design, searchable.
    Home,
    /// One project's overview and designs.
    Group(String),
    /// Designs not filed under any project.
    Unfiled,
    /// Reusable logos, text, codes and templates.
    Assets,
    Stock,
}

/// Which designs the home list shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HomeList {
    All,
    Recent,
    Pinned,
}

pub struct FilingDrag {
    pub design: String,
    pub point: [f32; 2],
    pub over: Option<Filter>,
}

pub struct FilingMove {
    pub design: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// What a right-click in the library opened a menu for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ContextTarget {
    Design(String),
    Project(String),
}

/// A library context menu: its subject, where it hangs in window points, and the element
/// focus returns to when it closes.
#[derive(Clone, Debug)]
pub struct ContextMenu {
    pub target: ContextTarget,
    pub at: [f32; 2],
    pub opener: String,
}

pub struct Library {
    pub filing_drag: Option<FilingDrag>,
    dir: Option<PathBuf>,
    window: bool,
    /// Saved designs, most recently used first.
    pub designs: Vec<Record>,
    /// Pinned first, then by latest activity.
    pub projects: Vec<Group>,
    availability: Option<std::sync::mpsc::Receiver<HashSet<String>>>,
    previews: RefCell<HashMap<String, Option<Preview>>>,
    pub unavailable: HashSet<String>,
    pub samples: Vec<Sample>,
    pub search: TextEdit,
    pub filter: Filter,
    pub list: HomeList,
    /// How many rows the current list shows.
    pub shown: usize,
    pub pending: Option<PathBuf>,
    pub relocating: Option<String>,
    pub has_workspace: bool,
    pub warning: Option<String>,
    pub can_rebuild: bool,
    /// The project a "New design" from a project overview belongs to.
    pub new_for: Option<String>,
    /// Designs whose variants are listed in the sidebar.
    pub expanded: HashSet<String>,
    /// The variant to select once the design being opened has loaded: index and name.
    pub pending_variant: Option<(usize, String)>,
    pub picker: TextEdit,
    /// The project whose More menu is open.
    pub menu_open: Option<String>,
    /// The menu a right-click opened on a design or project.
    pub context: Option<ContextMenu>,
    /// The design whose tile ⋯ menu is open, and its tile.
    pub tile_menu: Option<(String, usize)>,
    /// The project whose name is being edited.
    pub renaming: Option<String>,
    pub rename: TextEdit,
    pub rename_error: Option<String>,
    pub design_name: TextEdit,
    /// The sidebar's inline "New project" field.
    pub adding: bool,
    pub new_name: TextEdit,
    pub new_error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenMode {
    Window,
    Catalogue,
}

impl Library {
    pub fn load() -> Self {
        Self::from_dir(crate::dirs::state_dir())
    }

    fn from_dir(dir: Option<PathBuf>) -> Self {
        Self::open(dir, OpenMode::Window)
    }

    pub(crate) fn catalogue(dir: PathBuf) -> Result<Self, String> {
        let library = Self::open(Some(dir), OpenMode::Catalogue);
        if let Some(error) = &library.warning {
            return Err(error.clone());
        }
        Ok(library)
    }

    fn open(dir: Option<PathBuf>, mode: OpenMode) -> Self {
        let window = mode == OpenMode::Window;
        let samples = if window {
            Self::demo_samples()
        } else {
            Vec::new()
        };
        let mut this = Self {
            window,
            filing_drag: None,
            dir,
            designs: Vec::new(),
            projects: Vec::new(),
            availability: None,
            previews: RefCell::new(HashMap::new()),
            unavailable: HashSet::new(),
            samples,
            search: TextEdit::new(""),
            filter: Filter::Home,
            list: HomeList::All,
            shown: PAGE,
            pending: None,
            relocating: None,
            has_workspace: false,
            warning: None,
            can_rebuild: false,
            new_for: None,
            expanded: HashSet::new(),
            pending_variant: None,
            picker: TextEdit::new(""),
            menu_open: None,
            context: None,
            tile_menu: None,
            renaming: None,
            rename: TextEdit::new(""),
            rename_error: None,
            design_name: TextEdit::new(""),
            adding: false,
            new_name: TextEdit::new(""),
            new_error: None,
        };
        this.refresh();
        this
    }

    fn demo_samples() -> Vec<Sample> {
        let demo = Project::demo();
        demo.variants
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                Some(Sample {
                    variant: i,
                    name: v.name.clone(),
                    stock: v.stock,
                    ribbon: v.ribbon,
                    preview: Thumbnail::from_project(&demo, i)?.display()?,
                })
            })
            .collect()
    }

    pub fn refresh(&mut self) {
        // A failure is already shown as the library warning.
        self.availability = None;
        let _ = self.run(|_| Ok(((), false)));
        if self.window && self.availability.is_none() {
            self.check_paths();
        }
    }

    fn apply(&mut self, mut catalogue: Catalogue) {
        catalogue
            .designs
            .sort_by(|a, b| b.last_used.cmp(&a.last_used).then(a.title.cmp(&b.title)));
        let mut last_used = HashMap::new();
        // Designs are newest first, so the first date for a project is its latest.
        for design in &catalogue.designs {
            if let Some(id) = design.group.as_deref() {
                last_used.entry(id).or_insert(design.last_used);
            }
        }
        let activity = |g: &Group| {
            last_used
                .get(g.id.as_str())
                .copied()
                .unwrap_or(0)
                .max(g.created)
        };
        let mut groups = catalogue.projects;
        groups.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(activity(b).cmp(&activity(a)))
                .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then(a.id.cmp(&b.id))
        });
        let old: HashMap<_, _> = self.designs.iter().map(|r| (&r.id, r)).collect();
        let paths_changed = self.designs.len() != catalogue.designs.len()
            || catalogue
                .designs
                .iter()
                .any(|r| old.get(&r.id).is_none_or(|before| before.path != r.path));
        for record in &catalogue.designs {
            if old
                .get(&record.id)
                .is_none_or(|before| before.preview != record.preview)
            {
                self.previews.get_mut().remove(&record.id);
            }
        }
        let ids: HashSet<_> = catalogue.designs.iter().map(|r| &r.id).collect();
        self.previews.get_mut().retain(|id, _| ids.contains(id));
        let collapsed: HashMap<_, _> = self.projects.iter().map(|g| (&g.id, g.collapsed)).collect();
        for group in &mut groups {
            if let Some(&value) = collapsed.get(&group.id) {
                group.collapsed = value;
            }
        }
        self.designs = catalogue.designs;
        self.projects = groups;
        if self.window && paths_changed {
            self.check_paths();
        }
        if let Filter::Group(id) = &self.filter
            && !self.projects.iter().any(|g| &g.id == id)
        {
            self.filter = Filter::Home;
        }
    }

    fn check_paths(&mut self) {
        let paths: Vec<_> = self
            .designs
            .iter()
            .map(|r| (r.id.clone(), r.path.clone()))
            .collect();
        let (send, receive) = std::sync::mpsc::channel();
        self.availability = Some(receive);
        std::thread::spawn(move || {
            let missing = paths
                .into_iter()
                .filter_map(|(id, path)| (!path.is_file()).then_some(id))
                .collect();
            let _ = send.send(missing);
        });
    }

    pub fn poll_paths(&mut self, tx: &mut rune::Tx) -> bool {
        let Some(rx) = &self.availability else {
            return false;
        };
        match rx.try_recv() {
            Ok(missing) => {
                self.unavailable = missing;
                self.availability = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                tx.wake_after(std::time::Duration::from_millis(80));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.availability = None;
                false
            }
        }
    }

    pub(crate) fn rebuild_in(dir: &Path) -> Result<(), String> {
        rebuild(dir).map_err(|error| t!("catalogue.update_failed", error = error))
    }

    pub fn rebuild_catalogue(&mut self) {
        let Some(dir) = self.dir.as_ref() else {
            return;
        };
        match Self::rebuild_in(dir) {
            Ok(()) => self.refresh(),
            Err(error) => self.warning = Some(error),
        }
    }

    /// Runs one locked catalogue change. Storage failures become the library warning;
    /// rejected input comes back to the caller.
    fn run<T>(
        &mut self,
        change: impl FnOnce(&mut Catalogue) -> Result<(T, bool), String>,
    ) -> Result<T, String> {
        let Some(dir) = self.dir.clone() else {
            let why = t!("catalogue.no_state_dir").to_string();
            self.warning = Some(why.clone());
            return Err(why);
        };
        match update(&dir, change) {
            Ok((catalogue, result)) => {
                self.can_rebuild = false;
                self.warning = result
                    .as_ref()
                    .err()
                    .cloned()
                    .or_else(|| catalogue.warning.clone());
                self.apply(catalogue);
                result
            }
            Err(e) => {
                self.can_rebuild = e
                    .get_ref()
                    .and_then(|inner| inner.downcast_ref::<serde_json::Error>())
                    .is_some_and(|json| json.is_syntax() || json.is_eof());
                let why = t!("catalogue.update_failed", error = e);
                self.warning = Some(why.clone());
                Err(why)
            }
        }
    }

    // ---- Lookups --------------------------------------------------------------------------

    pub fn record(&self, id: &str) -> Option<&Record> {
        self.designs.iter().find(|r| r.id == id)
    }

    pub fn group(&self, id: &str) -> Option<&Group> {
        self.projects.iter().find(|g| g.id == id)
    }

    pub fn group_of(&self, record: &Record) -> Option<&Group> {
        self.group(record.group.as_deref()?)
    }

    /// A project's designs, or the unfiled ones for `None`: pinned first, then most recent.
    pub fn designs(&self, group: Option<&str>) -> Vec<&Record> {
        let mut rows: Vec<&Record> = self
            .designs
            .iter()
            .filter(|r| r.group.as_deref() == group)
            .collect();
        // Stable, so recency order holds within pinned and unpinned designs.
        rows.sort_by_key(|r| !r.pinned);
        rows
    }

    pub fn unfiled_count(&self) -> usize {
        self.designs.iter().filter(|r| r.group.is_none()).count()
    }

    /// A short distinguishing note for projects that share a display name.
    pub fn group_hint(&self, group: &Group) -> Option<String> {
        let twins = self
            .projects
            .iter()
            .filter(|g| g.id != group.id && g.name.eq_ignore_ascii_case(&group.name))
            .count();
        if twins == 0 {
            return None;
        }
        let designs = self.designs(Some(&group.id));
        Some(match designs.first() {
            Some(r) => format!("{} · {}", r.title, tn!("count.designs", designs.len())),
            None => t!("catalogue.hint.no_designs").into(),
        })
    }

    /// Whether a project's name matches a lowercase search.
    pub fn group_matches(&self, group: &Group, query: &str) -> bool {
        query.is_empty() || group.name.to_lowercase().contains(query)
    }

    /// Whether a design matches a lowercase search across its title, location, variants and
    /// its project.
    pub fn matches(&self, record: &Record, query: &str) -> bool {
        query.is_empty()
            || record.title.to_lowercase().contains(query)
            || record.path.to_string_lossy().to_lowercase().contains(query)
            || record
                .job
                .as_ref()
                .is_some_and(|(name, _)| name.to_lowercase().contains(query))
            || record.matching_variant(query).is_some()
            || self
                .group_of(record)
                .is_some_and(|g| self.group_matches(g, query))
    }

    pub fn recent(&self) -> impl Iterator<Item = &Record> {
        self.designs.iter().take(RECENT_LIMIT)
    }

    /// The artwork thumbnail, built the first time a row shows it.
    pub fn preview(&self, id: &str) -> Option<Preview> {
        self.previews
            .borrow_mut()
            .entry(id.to_string())
            .or_insert_with(|| {
                self.designs
                    .iter()
                    .find(|r| r.id == id)?
                    .preview
                    .as_ref()?
                    .display()
            })
            .clone()
    }

    // ---- Designs --------------------------------------------------------------------------

    /// Records an opened or saved design. `relocate` names the record the operator chose to
    /// locate; `group` replaces its project when given.
    pub fn link(
        &mut self,
        path: &Path,
        project: &Project,
        relocate: Option<&str>,
        group: Option<Option<String>>,
    ) -> Link {
        let path = match fs::canonicalize(path) {
            Ok(p) => p,
            Err(e) => {
                self.warning = Some(t!(
                    "catalogue.record_failed",
                    path = path.display(),
                    error = e
                ));
                return Link::Unavailable;
            }
        };
        self.run(|c| link_record(c, path, project, relocate, group))
            .unwrap_or(Link::Unavailable)
    }

    /// File an explicitly selected path. The requested record and destination must still
    /// exist when the lock is acquired, including if another window just removed either.
    pub(crate) fn file_existing(
        &mut self,
        path: &Path,
        project: &Project,
        relocate: Option<&str>,
        group: Option<Option<String>>,
    ) -> Result<Link, String> {
        self.run(|catalogue| {
            if let Some(id) = relocate {
                let row = catalogue.designs.iter().find(|r| r.id == id).ok_or(t!("catalogue.design_gone"))?;
                if row.path != path && row.path.try_exists().map_err(|e| e.to_string())? {
                    return Err("The original still exists. Open the other file and resolve its identity conflict.".into());
                }
            }
            if group
                .as_ref()
                .and_then(Option::as_ref)
                .is_some_and(|id| !catalogue.projects.iter().any(|g| g.id == *id))
            {
                return Err(t!("catalogue.project_gone").into());
            }
            link_record(catalogue, path.to_owned(), project, relocate, group)
        })
    }

    pub fn pin(&mut self, id: &str, pinned: bool) -> Result<(), String> {
        self.run(|c| {
            let count = c.designs.iter().filter(|r| r.pinned).count();
            let record = c
                .designs
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or(t!("catalogue.design_gone"))?;
            if pinned && !record.pinned && count >= MAX_PINS {
                return Err(tn!("catalogue.pin_limit", MAX_PINS));
            }
            record.pinned = pinned;
            Ok(((), true))
        })
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        self.run(|c| {
            c.designs.retain(|r| r.id != id);
            Ok(((), true))
        })
    }

    /// Files a design under a project, or leaves it unfiled with `None`. The file is untouched.
    pub fn move_design(
        &mut self,
        id: &str,
        group: Option<&str>,
    ) -> Result<Option<FilingMove>, String> {
        self.change_filing(id, group, None)
    }

    pub fn undo_filing(&mut self, change: &FilingMove) -> Result<(), String> {
        self.change_filing(&change.design, change.from.as_deref(), Some(&change.to))
            .map(|_| ())
    }

    fn change_filing(
        &mut self,
        id: &str,
        group: Option<&str>,
        expected: Option<&Option<String>>,
    ) -> Result<Option<FilingMove>, String> {
        self.run(|c| {
            if let Some(group) = group
                && !c.projects.iter().any(|g| g.id == group)
            {
                return Err(t!("catalogue.project_gone").into());
            }
            let record = c
                .designs
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or(t!("catalogue.design_gone"))?;
            if expected.is_some_and(|expected| *expected != record.group) {
                return Err(t!("catalogue.moved_again").into());
            }
            if record.group.as_deref() == group {
                return Ok((None, false));
            }
            let to = group.map(str::to_string);
            let from = std::mem::replace(&mut record.group, to.clone());
            Ok((
                Some(FilingMove {
                    design: id.to_owned(),
                    from,
                    to,
                }),
                true,
            ))
        })
    }

    // ---- Projects -------------------------------------------------------------------------

    pub fn create_group(&mut self, name: &str) -> Result<String, String> {
        let name = project_name(name)?;
        self.run(|c| {
            if c.projects.len() >= MAX_PROJECTS {
                return Err(tn!("catalogue.limit.projects", MAX_PROJECTS));
            }
            let id = new_id();
            c.projects.push(Group {
                id: id.clone(),
                name,
                customer: None,
                pinned: false,
                collapsed: false,
                created: now(),
            });
            Ok((id, true))
        })
    }

    fn change_group(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Group) -> Result<(), String>,
    ) -> Result<(), String> {
        self.run(|c| {
            let group = c
                .projects
                .iter_mut()
                .find(|g| g.id == id)
                .ok_or(t!("catalogue.project_gone"))?;
            change(group)?;
            Ok(((), true))
        })
    }

    pub fn rename_group(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = project_name(name)?;
        self.change_group(id, |g| {
            g.name = name;
            Ok(())
        })
    }

    pub fn pin_group(&mut self, id: &str, pinned: bool) -> Result<(), String> {
        self.change_group(id, |g| {
            g.pinned = pinned;
            Ok(())
        })
    }

    pub fn set_collapsed(&mut self, id: &str, collapsed: bool) -> Result<(), String> {
        let group = self
            .projects
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or(t!("catalogue.project_gone"))?;
        group.collapsed = collapsed;
        Ok(())
    }

    /// Deletes a project. Its designs become quick labels; their files are kept.
    pub fn delete_group(&mut self, id: &str) -> Result<(), String> {
        self.run(|c| {
            c.projects.retain(|g| g.id != id);
            for r in &mut c.designs {
                if r.group.as_deref() == Some(id) {
                    r.group = None;
                }
            }
            Ok(((), true))
        })
    }
}

#[cfg(test)]
mod tests;
