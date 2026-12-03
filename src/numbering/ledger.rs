//! A compact set of printed strings. Each reservation represents exactly its
//! numbered labels, including gaps from steps and repeated tokens on one layer.
mod scan;

use super::{NumberedTemplate, SerialRange};
use crate::{
    LayerKind, Master, Project, Variant,
    fields::{self, Context},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[path = "overlap.rs"]
mod overlap;
use overlap::{Namespace, visible_counter_affix};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Slot {
    before: String,
    width: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Pattern {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    namespace: Option<Namespace>,
    slots: Vec<Slot>,
    tail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scan: Option<(crate::CodeKind, bool)>,
}

impl Pattern {
    fn value(&self, number: u64) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        for s in &self.slots {
            out.push_str(&s.before);
            write!(out, "{number:0width$}", width = usize::from(s.width))
                .expect("writing a String");
        }
        out.push_str(&self.tail);
        out
    }

    fn may_overlap(&self, other: &Self) -> bool {
        if self.legacy() || other.legacy() {
            return true;
        }
        let left = &self.slots[0].before;
        let right = &other.slots[0].before;
        fn compatible_prefix(short: &str, long: &str) -> bool {
            long.strip_prefix(short)
                .is_some_and(|extra| extra.is_empty() || extra.as_bytes()[0].is_ascii_digit())
        }
        fn compatible_suffix(short: &str, long: &str) -> bool {
            long.strip_suffix(short).is_some_and(|extra| {
                extra.is_empty() || extra.as_bytes()[extra.len() - 1].is_ascii_digit()
            })
        }
        (compatible_prefix(left, right) || compatible_prefix(right, left))
            && (compatible_suffix(&self.tail, &other.tail)
                || compatible_suffix(&other.tail, &self.tail))
    }

    fn fixed_scanned_overlap(&self, other: &Self) -> bool {
        // Numeric symbologies can trim spaces, add a check digit, or compress UPC.
        // Only a fixed non-digit in the other output proves their namespaces disjoint.
        let numeric = |p: &Pattern| {
            p.scan
                .is_some_and(|(code, _)| code != crate::CodeKind::Code39)
        };
        let can_be_numeric = |p: &Pattern| {
            numeric(p)
                || p.slots
                    .iter()
                    .all(|s| s.before.bytes().all(|b| b.is_ascii_digit()))
                    && p.tail.bytes().all(|b| b.is_ascii_digit())
        };
        if numeric(self) {
            return can_be_numeric(other);
        }
        if numeric(other) {
            return can_be_numeric(self);
        }
        // Code 39 optionally adds a character at the end; the prefix remains literal.
        if self.scan.is_none() && other.scan.is_none() {
            return self.may_overlap(other);
        }
        let mut a = self.clone();
        let mut b = other.clone();
        a.tail.clear();
        b.tail.clear();
        a.may_overlap(&b)
    }
    fn matching_number(&self, value: &str, run: &Spent) -> Option<u64> {
        self.raw_matching_number(value, run)
            .or_else(|| self.legacy_visible()?.raw_matching_number(value, run))
    }
    fn raw_matching_number(&self, value: &str, run: &Spent) -> Option<u64> {
        let slot = self.slots.first()?;
        let rest = value.strip_prefix(&slot.before)?;
        if !rest.ends_with(&self.tail) {
            return None;
        }
        // An adjacent literal or second token may also start with digits. Check
        // every possible u64 width and compare the full printed string.
        let digits = rest
            .bytes()
            .take(usize::from(crate::units::SERIAL_DIGITS))
            .take_while(u8::is_ascii_digit)
            .count();
        (usize::from(slot.width)..=digits)
            .filter_map(|w| rest[..w].parse::<u64>().ok())
            .find(|&n| run.contains(n) && self.value(n) == value)
    }
}

// Two different all-digit markers survive QR escaping, telephone normalization
// and case conversion. Comparing both distinguishes a slot from identical
// literal text, including a marker supplied by a spreadsheet.
fn calendar_token(token: &str) -> bool {
    matches!(
        token.split([':', '+', '-']).next().map(str::trim_end),
        Some("date" | "time")
    )
}

fn marked(
    kind: &LayerKind,
    v: &Variant,
    ctx: &Context,
    digit: char,
    wildcard: bool,
) -> Result<String, String> {
    let resolve = |text: &str| -> Result<String, String> {
        let mut input = text.to_owned();
        if wildcard {
            let dates: Vec<_> = fields::tokens(text)
                .filter(|(_, expr)| calendar_token(expr))
                .map(|(range, _)| range)
                .collect();
            for range in dates.into_iter().rev() {
                input.replace_range(range, &format!("{digit}99{digit}"));
            }
        }
        let (mut out, ranges) = fields::numbered_text(&input, v, ctx)?;
        let widths = fields::tokens(text)
            .filter_map(|(_, e)| fields::serial_padding(e, &v.counter))
            .collect::<Result<Vec<_>, _>>()?;
        for (r, width) in ranges.into_iter().zip(widths).rev() {
            out.replace_range(r, &format!("{digit}{width:02}{digit}"));
        }
        Ok(out)
    };
    match kind {
        LayerKind::Text {
            value, uppercase, ..
        } => {
            let value = resolve(value)?;
            Ok(overlap::visible_text(&if *uppercase {
                value.to_uppercase()
            } else {
                value
            }))
        }
        LayerKind::Code {
            qr: Some(helper), ..
        } => {
            let mut filled = helper.clone();
            for (key, _, text) in helper.active_fields() {
                filled.set(key, &resolve(text)?);
            }
            filled.payload()
        }
        LayerKind::Code {
            value,
            code: crate::CodeKind::Codabar,
            ..
        } => crate::codes::scan_text(crate::CodeKind::Codabar, &resolve(value)?, false),
        LayerKind::Code { value, .. } => resolve(value),
        _ => Err("Only text and codes can contain serials.".into()),
    }
}

fn parts(
    kind: &LayerKind,
    v: &Variant,
    ctx: &Context,
    wildcard: bool,
) -> Result<(Vec<Slot>, String), String> {
    let a = marked(kind, v, ctx, '7', wildcard)?;
    let b = marked(kind, v, ctx, '8', wildcard)?;
    if a.len() != b.len() {
        return Err("The serial format changes the code structure.".into());
    }
    let (mut pos, mut start) = (0, 0);
    let mut slots = Vec::new();
    let mut literal = String::new();
    while pos < a.len() {
        if a.as_bytes()[pos] == b.as_bytes()[pos] {
            pos += 1;
            continue;
        }
        let (x, y) = (
            a.as_bytes().get(pos..pos + 4),
            b.as_bytes().get(pos..pos + 4),
        );
        let (Some([b'7', t, u, b'7']), Some([b'8', t2, u2, b'8'])) = (x, y) else {
            return Err("Cannot determine the printed serial format.".into());
        };
        if t != t2 || u != u2 || !t.is_ascii_digit() || !u.is_ascii_digit() {
            return Err("Invalid serial slot.".into());
        }
        literal.push_str(&a[start..pos]);
        if *t == b'9' && *u == b'9' && wildcard {
            literal.push('\0');
        } else {
            slots.push(Slot {
                before: std::mem::take(&mut literal),
                width: ((t - b'0') * 10 + (u - b'0')).max(1),
            });
        }
        pos += 4;
        start = pos;
    }
    if slots.is_empty() {
        return Err("The code omits its serial field.".into());
    }
    literal.push_str(&a[start..]);
    Ok((slots, literal))
}

fn patterns(m: &Master, v: &Variant, ctx: &Context) -> Result<BTreeSet<Pattern>, String> {
    layer_patterns(m, v, ctx, false)
}
fn layer_patterns(
    m: &Master,
    v: &Variant,
    ctx: &Context,
    choice: bool,
) -> Result<BTreeSet<Pattern>, String> {
    let mut patterns = BTreeSet::new();
    if !m.dynamic_fields {
        return Ok(patterns);
    }
    // A table's cells each print as a text layer of their own.
    let sources = m
        .layers
        .iter()
        .filter(|l| !l.hidden)
        .flat_map(|l| match &l.kind {
            LayerKind::Table { table } => table
                .areas()
                .into_iter()
                .map(|a| std::borrow::Cow::Owned(table.text_kind(a.top, a.left, m.dpi)))
                .collect(),
            kind => vec![std::borrow::Cow::Borrowed(kind)],
        });
    for source in sources {
        let kind: &LayerKind = &source;
        if !fields::templates(kind).iter().any(|t| {
            fields::tokens(t).any(|(_, e)| fields::serial_padding(e, &v.counter).is_some())
        }) {
            continue;
        }
        let scan = match kind {
            LayerKind::Code { code, check, .. }
                if matches!(
                    code,
                    crate::CodeKind::Ean13
                        | crate::CodeKind::Ean8
                        | crate::CodeKind::UpcA
                        | crate::CodeKind::UpcE
                        | crate::CodeKind::Itf
                        | crate::CodeKind::Itf14
                ) || (*code == crate::CodeKind::Code39 && *check) =>
            {
                Some((*code, *check))
            }
            _ => None,
        };
        let dated = fields::templates(kind)
            .into_iter()
            .any(|t| fields::tokens(t).any(|(_, e)| calendar_token(e)));
        let (slots, tail) = parts(kind, v, ctx, choice && dated)?;
        let namespace = if dated {
            let (before, after) = if choice {
                (slots.clone(), tail.clone())
            } else {
                parts(kind, v, ctx, true)?
            };
            Namespace::Calendar {
                before: before.into_iter().map(|s| s.before).collect(),
                tail: after,
            }
        } else {
            Namespace::Fixed
        };
        patterns.insert(Pattern {
            scan,
            slots,
            tail,
            namespace: Some(namespace),
        });
    }
    Ok(patterns)
}

// The chosen format is independent of when the user opens a copy or approves it.
// Actual spent strings always use the timestamp of their own frozen proof.
fn choice_patterns(m: &Master, v: &Variant) -> Result<BTreeSet<Pattern>, String> {
    layer_patterns(
        m,
        v,
        &Context {
            stamp: chrono::DateTime::UNIX_EPOCH.fixed_offset(),
            number: v.counter.start,
        },
        true,
    )
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Spent {
    #[serde(default = "default_counter_id")]
    counter_id: String,
    pattern: Pattern,
    first: u64,
    step: u64,
    count: u32,
}
fn default_counter_id() -> String {
    crate::fields::DEFAULT_COUNTER.into()
}
impl Spent {
    fn contains(&self, n: u64) -> bool {
        SerialRange {
            first: self.first,
            step: self.step,
        }
        .contains(n, self.count)
    }
    fn last(&self) -> Result<u64, String> {
        SerialRange {
            first: self.first,
            step: self.step,
        }
        .at(self
            .count
            .checked_sub(1)
            .ok_or("Empty serial reservation.")?)
    }
}

/// How a copy chose to number a counter. Only a new series lets a copy reserve numbers:
/// the original never learns about the copy's runs, so continuing its counter could
/// print the same serial twice. Files that recorded `continue` still open and must make
/// a new choice before their next numbered run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ForkChoice {
    NewSeries,
    Continue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Decision {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    counter_id: String,
    choice: ForkChoice,
    start: u64,
    patterns: BTreeSet<Pattern>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SeriesOrigin {
    counter: crate::fields::Counter,
    formats: BTreeSet<Pattern>,
    excluded: BTreeSet<Pattern>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PrintedLedger {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    counter_high: BTreeMap<String, u64>,
    // A newly started counter must stay distinct from the namespaces it replaced.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    origins: BTreeMap<String, SeriesOrigin>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    namespaces: BTreeSet<Pattern>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    spent: BTreeSet<Spent>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unreadable_history: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fork: Option<Fork>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Fork {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    counter_high: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    high: Option<u64>,
    inherited: BTreeSet<Pattern>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    choices: Vec<Decision>,
}

impl NumberedTemplate {
    pub(super) fn printed_patterns(&self) -> Result<BTreeSet<Pattern>, String> {
        let ctx = Context {
            stamp: self
                .stamp
                .parse()
                .map_err(|_| "Invalid numbered proof timestamp.")?,
            number: self.variant.counter.start,
        };
        patterns(&self.master, &self.variant, &ctx)
    }
}

impl PrintedLedger {
    fn mark(&mut self, id: &str, high: u64) {
        let entry = self.counter_high.entry(id.to_owned()).or_insert(high);
        *entry = (*entry).max(high);
    }
    fn add_run(
        &mut self,
        counter_id: &str,
        pattern: Pattern,
        range: SerialRange,
        count: u32,
    ) -> Result<(), String> {
        let row = Spent {
            counter_id: counter_id.into(),
            pattern,
            first: range.first,
            step: range.step,
            count,
        };
        self.mark(counter_id, row.last()?);
        self.spent.insert(row);
        Ok(())
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.counter_high.is_empty()
            && self.origins.is_empty()
            && self.namespaces.is_empty()
            && self.spent.is_empty()
            && self.fork.is_none()
            && !self.unreadable_history
    }
    pub(super) fn known(&self, id: &str) -> bool {
        id == crate::fields::DEFAULT_COUNTER || self.origins.contains_key(id)
    }
    pub(crate) fn validate(&self) -> Result<(), String> {
        let check = |p: &Pattern| -> Result<(), String> {
            if p.slots.is_empty()
                || p.slots
                    .iter()
                    .any(|s| !(1..=crate::units::SERIAL_DIGITS).contains(&s.width))
            {
                Err("Invalid printed serial pattern.".into())
            } else {
                Ok(())
            }
        };
        for pattern in &self.namespaces {
            check(pattern)?;
        }
        for (id, origin) in &self.origins {
            origin.counter.validate()?;
            let v = Variant {
                counter: origin.counter.clone(),
                ..Default::default()
            };
            if id == crate::fields::DEFAULT_COUNTER
                || id != &origin.counter.id
                || origin.formats.is_empty()
                || !visible_counter_affix(&v)
            {
                return Err("Invalid new-series decision.".into());
            }
            for pattern in origin.formats.iter().chain(&origin.excluded) {
                check(pattern)?;
            }
            if origin.formats.iter().any(|p| {
                origin
                    .excluded
                    .iter()
                    .any(|old| old.possible_scanned_overlap(p))
            }) {
                return Err("The new-series decision overlaps a previous format.".into());
            }
        }
        for id in self.counter_high.keys() {
            if !self.known(id) {
                return Err("Unknown serial counter identity.".into());
            }
        }
        for s in &self.spent {
            if !self.known(&s.counter_id) {
                return Err("Unknown spent serial counter.".into());
            }
            check(&s.pattern)?;
            s.last()?;
        }
        if let Some(f) = &self.fork {
            for p in &f.inherited {
                check(p)?;
            }
            for d in &f.choices {
                for p in &d.patterns {
                    check(p)?;
                }
                if !d.counter_id.is_empty() {
                    if !self.known(&d.counter_id) {
                        return Err("Unknown chosen serial counter.".into());
                    }
                    f.check_choice(d)?;
                }
            }
        }
        Ok(())
    }
}

impl Fork {
    fn check_choice(&self, d: &Decision) -> Result<(), String> {
        if d.choice == ForkChoice::NewSeries
            && d.patterns.iter().any(|p| {
                self.inherited.iter().any(|old| {
                    // Distinct fixed text at either end separates these formats for
                    // all future numbers, even where a prefix or suffix ends in digits.
                    old.possible_scanned_overlap(p)
                })
            })
        {
            return Err(crate::diag!("workflow.approval.series_problem.distinct").into());
        }
        Ok(())
    }
    /// The new series this copy started for the variant's counter, if any.
    fn new_series(&self, v: &Variant) -> Option<&Decision> {
        self.choices
            .iter()
            .rev()
            .find(|d| d.counter_id == v.counter.key() && d.choice == ForkChoice::NewSeries)
    }
}

impl Project {
    fn printed_history(&self) -> Result<PrintedLedger, String> {
        let mut history = self.printed_ledger.clone();
        if history.unreadable_history {
            return Err(history.history_error.clone().unwrap_or_else(|| {
                crate::diag!("workflow.approval.series_problem.history").into()
            }));
        }
        if !history.counter_high.is_empty() {
            return Ok(history);
        }
        for run in &self.printed_ledger.spent {
            history.mark(&run.counter_id, run.last()?);
        }
        for a in &self.approvals {
            let Some(t) = &a.numbered else { continue };
            if a.segments.is_empty() {
                continue;
            }
            let formats = t.printed_patterns()?;
            for s in &a.segments {
                let r = s
                    .serials
                    .ok_or("Numbered reservation is missing its range.")?;
                history.mark(
                    t.variant.counter.key(),
                    r.at(s.reserved.checked_sub(1).ok_or("Empty serial range.")?)?,
                );
                for p in &formats {
                    history.spent.retain(|old| {
                        !(old.pattern.legacy()
                            && old.pattern.same_recorded(p)
                            && old.counter_id == t.variant.counter.key()
                            && old.first == r.first
                            && old.step == r.step
                            && old.count == s.reserved)
                    });
                    history.add_run(t.variant.counter.key(), p.clone(), r, s.reserved)?;
                }
            }
        }
        Ok(history)
    }
    pub(crate) fn migrate_numbering(&mut self) {
        // A pre-v5 version copy may have no source identity. An inherited
        // counter ceiling with no corresponding frozen segment identifies it.
        let source_link = self.identity.as_ref().is_some_and(|id| id.source.is_some());
        // A source-linked v4 copy dropped its source proofs. Its first inherited
        // mark may have been overwritten by a later reservation in this copy.
        if !source_link {
            let recovered = self.recorded_counter_marks();
            self.serial_marks
                .retain(|m| recovered.get(&m.series).is_none_or(|high| *high < m.last));
        }
        let is_fork = source_link || !self.serial_marks.is_empty();
        self.printed_ledger = if is_fork {
            self.fork_ledger()
        } else {
            self.printed_history().unwrap_or_else(|e| PrintedLedger {
                history_error: Some(e),
                unreadable_history: true,
                ..self.printed_ledger.clone()
            })
        };
    }
    pub(crate) fn migrate_counters(&mut self) {
        if self.printed_ledger.spent.iter().any(|r| r.pattern.legacy()) {
            self.printed_ledger = self.printed_history().unwrap_or_else(|e| PrintedLedger {
                history_error: Some(e),
                unreadable_history: true,
                ..self.printed_ledger.clone()
            });
        }
        let high = self
            .printed_ledger
            .spent
            .iter()
            .filter_map(|r| r.last().ok())
            .max()
            .max(self.printed_ledger.fork.as_ref().and_then(|f| f.high));
        if let Some(n) = high {
            self.printed_ledger.mark(crate::fields::DEFAULT_COUNTER, n);
        }
        if let Some(f) = &mut self.printed_ledger.fork {
            // Old new-series grants had no durable counter identity, and a recorded
            // continue never permits a run. Either way the copy chooses again.
            f.counter_high = self.printed_ledger.counter_high.clone();
            f.choices.clear();
            if high.is_none()
                && f.inherited.is_empty()
                && self.serial_marks.is_empty()
                && !self.printed_ledger.unreadable_history
            {
                self.printed_ledger.fork = None;
            }
        }
    }
    pub(crate) fn fork_ledger(&self) -> PrintedLedger {
        let mut ledger = match self.printed_history() {
            Ok(history) => history,
            Err(e) => {
                return PrintedLedger {
                    history_error: Some(e),
                    unreadable_history: true,
                    fork: Some(Fork::default()),
                    ..self.printed_ledger.clone()
                };
            }
        };
        let mut inherited = ledger
            .fork
            .as_ref()
            .map(|f| f.inherited.clone())
            .unwrap_or_default();
        inherited.extend(ledger.namespaces.iter().cloned());
        inherited.extend(ledger.spent.iter().map(|s| s.pattern.clone()));
        for (master, variant) in self.variants.iter().map(|v| (&self.master, v)).chain(
            self.approvals
                .iter()
                .filter_map(|a| a.numbered.as_ref())
                .map(|t| (&t.master, &t.variant)),
        ) {
            match choice_patterns(master, variant) {
                Ok(patterns) => inherited.extend(patterns),
                Err(reason) => {
                    ledger.history_error = Some(reason);
                    ledger.unreadable_history = true;
                    ledger.fork = Some(Fork::default());
                    return ledger;
                }
            }
        }
        let high = self
            .recorded_counter_marks()
            .values()
            .copied()
            .max()
            .max(self.serial_marks.iter().map(|m| m.last).max())
            .max(ledger.spent.iter().filter_map(|r| r.last().ok()).max())
            .max(ledger.fork.as_ref().and_then(|f| f.high));
        // A copy needs a numbering choice only when the source has numbering history or
        // artwork that uses a serial. Anything else copies as a plain design.
        if inherited.is_empty()
            && high.is_none()
            && self.serial_marks.is_empty()
            && ledger.counter_high.is_empty()
            && ledger.origins.is_empty()
        {
            ledger.fork = None;
            return ledger;
        }
        ledger.fork = Some(Fork {
            counter_high: ledger.counter_high.clone(),
            high,
            inherited,
            choices: Vec::new(),
        });
        ledger
    }
    pub fn inherited_serial_high(&self) -> Option<u64> {
        self.printed_ledger.fork.as_ref().and_then(|f| f.high)
    }
    pub(super) fn valid_high(&self, id: &str, high: u64) -> bool {
        self.printed_ledger
            .counter_high
            .get(id)
            .is_some_and(|&n| n >= high)
    }
    pub(super) fn validate_counter_highs(&self) -> Result<(), String> {
        for row in &self.printed_ledger.spent {
            if !self.valid_high(&row.counter_id, row.last()?) {
                return Err("A counter ceiling is below a reserved number.".into());
            }
        }
        Ok(())
    }
    pub fn counter_high(&self, index: usize) -> Option<u64> {
        let id = self.variants.get(index)?.counter.key();
        self.printed_ledger.counter_high.get(id).copied().max(
            self.printed_ledger
                .fork
                .as_ref()
                .and_then(|f| f.counter_high.get(id).copied()),
        )
    }
    pub fn numbering_choice_required(&self, index: usize) -> Result<bool, String> {
        let v = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        let p = choice_patterns(&self.master, v)?;
        if p.is_empty() {
            return Ok(false);
        }
        self.require_recoverable_history()?;
        Ok(!self.counter_permitted(v, &p))
    }

    fn counter_permitted(&self, v: &Variant, p: &BTreeSet<Pattern>) -> bool {
        if let Some(old) = self.printed_ledger.origins.get(v.counter.key()) {
            if !visible_counter_affix(v)
                || p.iter().any(|new| {
                    old.excluded
                        .iter()
                        .any(|old| old.possible_scanned_overlap(new))
                })
            {
                return false;
            }
        } else if v.counter.key() != crate::fields::DEFAULT_COUNTER {
            return false;
        }
        self.printed_ledger
            .fork
            .as_ref()
            .is_none_or(|f| f.new_series(v).is_some())
    }

    pub fn start_numbering_series(
        &mut self,
        index: usize,
        prefix: String,
        suffix: String,
        start: u64,
    ) -> Result<(), String> {
        self.require_recoverable_history()?;
        let previous = self
            .variants
            .get(index)
            .ok_or(crate::diag!("validation.no_variant"))?;
        let mut v = previous.clone();
        v.counter.prefix = prefix;
        v.counter.suffix = suffix;
        v.counter.start = start;
        v.counter.validate()?;
        if !visible_counter_affix(&v) {
            return Err(crate::diag!("workflow.approval.series_problem.visible").into());
        }
        let patterns = choice_patterns(&self.master, &v)?;
        if patterns.is_empty() {
            return Err(crate::diag!("workflow.approval.series_problem.no_field").into());
        }
        let history = self.fork_ledger();
        if history.unreadable_history {
            return Err(history.history_error.clone().unwrap_or_else(|| {
                crate::diag!("workflow.approval.series_problem.history").into()
            }));
        }
        let old = history.fork.map(|f| f.inherited).unwrap_or_default();
        if patterns
            .iter()
            .any(|p| old.iter().any(|old| old.possible_scanned_overlap(p)))
        {
            return Err(crate::diag!("workflow.approval.series_problem.overlap").into());
        }
        let id = crate::model::new_id();
        v.counter.id = id.clone();
        self.printed_ledger.origins.insert(
            id.clone(),
            SeriesOrigin {
                counter: v.counter.clone(),
                formats: patterns.clone(),
                excluded: old,
            },
        );
        self.printed_ledger
            .namespaces
            .extend(patterns.iter().cloned());
        if let Some(f) = &mut self.printed_ledger.fork {
            f.choices.push(Decision {
                counter_id: id,
                choice: ForkChoice::NewSeries,
                start,
                patterns,
            });
        }
        self.variants[index] = v;
        Ok(())
    }
    fn require_recoverable_history(&self) -> Result<(), String> {
        if let Some(reason) = &self.printed_ledger.history_error {
            return Err(format!(
                "The original printed serial history is unavailable: {reason}"
            ));
        }
        if self.printed_ledger.unreadable_history || !self.serial_marks.is_empty() {
            return Err(crate::diag!("workflow.approval.series_problem.legacy").into());
        }
        Ok(())
    }
    pub(crate) fn guard_choice(&self, t: &NumberedTemplate) -> Result<(), String> {
        self.require_recoverable_history()?;
        if !self.counter_permitted(&t.variant, &choice_patterns(&t.master, &t.variant)?) {
            return Err(crate::diag!("workflow.approval.reprint_problem.fork").into());
        }
        Ok(())
    }
    pub(crate) fn include_fork_artwork(&mut self) {
        if self.printed_ledger.fork.is_none() {
            self.printed_ledger = self.fork_ledger();
        }
        if let Some(f) = &mut self.printed_ledger.fork {
            for v in &self.variants {
                match choice_patterns(&self.master, v) {
                    Ok(patterns) => f.inherited.extend(patterns),
                    Err(reason) => {
                        self.printed_ledger.history_error = Some(reason);
                        self.printed_ledger.unreadable_history = true;
                        return;
                    }
                }
            }
        }
    }

    pub(crate) fn printed_range(
        &self,
        t: &NumberedTemplate,
        count: u32,
    ) -> Result<SerialRange, String> {
        let counter = &t.variant.counter;
        let ps = t.printed_patterns()?;
        let history = self.printed_history()?;
        let mut range = SerialRange {
            first: counter.start,
            step: counter.step,
        };
        if count > t.variant.quantity {
            return Err(crate::diag!("validation.balance").into());
        }
        let last_index = count.checked_sub(1).ok_or("Choose at least one copy.")?;
        if let Some(origin) = history.origins.get(counter.key()) {
            range.first = range.first.max(origin.counter.start);
        }
        if let Some(d) = self
            .printed_ledger
            .fork
            .as_ref()
            .and_then(|f| f.new_series(&t.variant))
        {
            range.first = range.first.max(d.start);
        }
        if let Some(&high) = history.counter_high.get(counter.key())
            && high >= range.first
        {
            range.first = high
                .checked_add(range.step)
                .ok_or(crate::diag!("workflow.print.blocker.serial_exhausted"))?;
        }
        range.at(last_index)?;

        // Check aliases between numeric literals, minimum paddings and repeated
        // slots against every earlier reservation and against the other labels
        // in this proposed run. Identical layers on the same label are allowed.
        let proposed: Vec<_> = ps
            .iter()
            .map(|p| Spent {
                counter_id: counter.key().into(),
                pattern: p.clone(),
                first: range.first,
                step: range.step,
                count,
            })
            .collect();
        scan::validate_range(&history.spent, &proposed)?;
        Ok(range)
    }
    pub(super) fn inherit_fork_limits(&mut self, original: &Self) {
        if let Some(fork) = &mut self.printed_ledger.fork {
            let source = original.fork_ledger();
            self.printed_ledger.unreadable_history |= source.unreadable_history;
            if let Some(incoming) = source.fork {
                fork.inherited.extend(incoming.inherited);
                for (id, high) in incoming.counter_high {
                    let prev = fork.counter_high.entry(id).or_insert(high);
                    *prev = (*prev).max(high);
                }
                fork.high = fork.high.max(incoming.high);
                fork.choices.clear();
            }
        }
    }
    fn merge_counters(&mut self, other: &PrintedLedger) -> Result<bool, String> {
        let mut changed = false;
        for (id, origin) in &other.origins {
            if let Some(current) = self.printed_ledger.origins.get(id) {
                if current != origin {
                    return Err("The two copies disagree about a counter identity.".into());
                }
            } else {
                self.printed_ledger
                    .origins
                    .insert(id.clone(), origin.clone());
                changed = true;
            }
        }
        for (id, &high) in &other.counter_high {
            if self
                .printed_ledger
                .counter_high
                .get(id)
                .is_none_or(|&n| n < high)
            {
                self.printed_ledger.mark(id, high);
                changed = true;
            }
        }
        for p in &other.namespaces {
            changed |= self.printed_ledger.namespaces.insert(p.clone());
        }
        Ok(changed)
    }
    pub(crate) fn inherit_printed(&mut self, old: &Self) -> Result<bool, String> {
        let history = old.printed_history()?;
        let changed = self.merge_counters(&history)?;
        let previous = self.printed_ledger.spent.len();
        self.printed_ledger.spent.extend(history.spent);
        Ok(changed || previous != self.printed_ledger.spent.len())
    }
    pub(crate) fn ledger_after_run(
        &self,
        t: &NumberedTemplate,
        r: SerialRange,
        count: u32,
    ) -> Result<PrintedLedger, String> {
        let mut ledger = self.printed_history()?;
        ledger.mark(
            t.variant.counter.key(),
            r.at(count.checked_sub(1).ok_or("Empty serial range.")?)?,
        );
        ledger
            .namespaces
            .extend(choice_patterns(&t.master, &t.variant)?);
        for p in t.printed_patterns()? {
            ledger.add_run(t.variant.counter.key(), p, r, count)?;
        }
        Ok(ledger)
    }
}

#[test]
fn malformed_saved_namespaces_fail_validation() {
    let mut ledger = PrintedLedger::default();
    let invalid = serde_json::json!({"slots": [], "tail": ""});
    ledger
        .namespaces
        .insert(serde_json::from_value(invalid).unwrap());
    assert!(ledger.validate().is_err());
}
