//! The supplies in a printer, as stock records them and as the verified printer reports them:
//! how many labels are probably left on the roll and the ribbon, the owner's own count of a
//! roll, and the stock changes Press offers when a run is refused for its supplies.
//!
//! Every offer here only changes what stock records as loaded. The run is still planned and
//! checked against the approved model, printhead, media and size before anything is sent.
use super::usage::{RunRefusal, pitch_mm};
use super::{Product, Ribbon, Status, Stock, ribbon_spec};
use crate::labels::{Preset, RollMatch};
use crate::{Approval, device::Verified, roll::RollStatus};
use serde::{Deserialize, Serialize};

/// A roll the owner counted by hand. From then on its estimate counts down from that count by
/// every label the printer reports using.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counted {
    /// The ID on the roll's tag, as 16 hex digits.
    pub tag: String,
    /// The used count the printer reported when the owner counted.
    pub used: u16,
    /// The labels the owner counted.
    pub left: u32,
}

/// The ID on a roll's tag as stock writes it, or `None` for a tag without one.
pub fn tag_id(tag: [u8; 8]) -> Option<String> {
    tag.iter()
        .any(|&b| b != 0)
        .then(|| tag.iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn valid_tag(tag: &str) -> bool {
    tag.len() == 16
        && tag
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && tag.bytes().any(|b| b != b'0')
}

pub(super) fn counts_valid(counted: &[Counted]) -> bool {
    let mut tags = std::collections::HashSet::new();
    counted.len() <= crate::units::STOCK_COUNTED_ROLLS
        && counted
            .iter()
            .all(|c| valid_tag(&c.tag) && tags.insert(&c.tag))
}

/// Where a roll's estimate comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The printer's count from the roll's tag.
    Tag,
    /// The owner's count, less what the printer has used since.
    Counted,
    /// Stock's own count for the roll recorded as loaded.
    Stock,
}

/// About how many labels are left on the roll in a printer, out of a full roll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub left: u32,
    pub full: u32,
    pub source: Source,
}

/// Whether `left` of `full` is at or below the share at which Press warns.
pub fn low(left: u32, full: u32) -> bool {
    full > 0
        && u64::from(left) * 100 <= u64::from(full) * u64::from(crate::units::SUPPLY_LOW_PERCENT)
}

impl Estimate {
    /// The roll is near its end: Press warns before a run.
    pub fn near_end(self) -> bool {
        low(self.left, self.full)
    }

    /// A run of `copies` would probably go past the end of the roll.
    pub fn short_for(self, copies: u32) -> bool {
        copies > self.left
    }
}

/// About how much is left on the ribbon in a printer, and the labels of one proof it covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RibbonEstimate {
    pub id: u64,
    pub left_mm: u32,
    pub full_mm: u32,
    /// Whole labels of the proof, each with the gap after it, that fit in `left_mm`.
    pub labels: u32,
}

impl RibbonEstimate {
    /// About a fifth or less is left: Press warns.
    pub fn low(self) -> bool {
        low(self.left_mm, self.full_mm)
    }
}

/// How to record the roll the printer reports as the one loaded.
#[derive(Clone, Debug, PartialEq)]
pub enum RollFix {
    /// A roll already in stock: the one with this tag, or an untagged roll of the product,
    /// which takes the tag.
    Load { roll: u64 },
    /// A new roll of a product already in stock.
    AddRoll { product: String },
    /// The approved product, new to stock, and a roll of it.
    AddProduct(Product),
}

/// The roll the verified printer reports, when it suits the approval, and how stock would
/// record it.
#[derive(Clone, Debug, PartialEq)]
pub struct Reported {
    pub fix: RollFix,
    /// The product's name and size, for the offer.
    pub name: String,
    pub size: Preset,
    /// The labels the roll probably has left, as stock will record them.
    pub left: u32,
    tag: Option<String>,
    /// The labels a full roll holds, by its tag.
    total: u16,
}

/// How to record the approved ribbon as loaded when stock records none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RibbonFix {
    /// A ribbon already in stock, of the approved colour, for this printer.
    Load(u64),
    /// A new ribbon of the approved colour.
    Add { family: String, colour: String },
}

/// What a queued run needs loaded before it can print, when that isn't what's loaded now: the
/// roll and the ribbon to load from stock. `None` for a supply that's already right.
#[derive(Clone, Debug, PartialEq)]
pub struct Swap {
    /// The roll to load: its id, its product's name and the labels stock says are left.
    pub roll: Option<SwapRoll>,
    /// The ribbon to load, by id and colour.
    pub ribbon: Option<(u64, crate::Ribbon)>,
    /// The approved product, when stock has no roll of it to load.
    pub missing_roll: Option<String>,
    /// The approved colour, when stock has no ribbon of it to load.
    pub missing_ribbon: Option<crate::Ribbon>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SwapRoll {
    pub id: u64,
    pub name: String,
    pub size: Preset,
    pub left: u32,
}

impl Swap {
    /// Stock holds everything the run needs, so recording it as loaded can go ahead.
    pub fn ready(&self) -> bool {
        self.missing_roll.is_none() && self.missing_ribbon.is_none()
    }
}

/// What Press offers next to a run refused for its supplies.
#[derive(Clone, Debug, PartialEq)]
pub enum Remedy {
    /// Record the roll the printer reports as loaded, adding it to stock if needed.
    UseReported(Box<Reported>),
    /// Choose the loaded roll in Stock: the printer reports no roll that suits.
    ChooseRoll,
    /// Choose another ribbon in Stock.
    ChooseRibbon,
    /// Correct the loaded ribbon's estimated length.
    CorrectRibbon(u64),
    /// Correct the loaded roll's stock count.
    CorrectRoll(u64),
    /// Count or settle the run that still holds the loaded supplies.
    Settle,
}

/// The size a roll of `proof`'s labels is, from the roll tag when it names the size, else from
/// the proof's dots to a tenth of a millimetre.
fn roll_size(
    model: &crate::printers::Model,
    proof: &Approval,
    verified: &Verified,
) -> Option<Preset> {
    let label = crate::labels::mask_size(model, &proof.mask);
    match crate::labels::roll_match(model, verified.stock_code.as_deref(), label) {
        RollMatch::Matches(size) => Some(size),
        RollMatch::Differs { .. } => None,
        RollMatch::Unknown => {
            let tenth = |mm: f32| (mm * 10.).round() / 10.;
            Some(Preset {
                across_mm: tenth(label.across_mm),
                along_mm: tenth(label.along_mm),
            })
        }
    }
}

/// The one product in `list`, if there's exactly one.
fn only<'a>(list: &[&'a Product]) -> Option<&'a Product> {
    match list {
        [one] => Some(one),
        _ => None,
    }
}

/// The products in `list` whose colour is `stock`'s, or all of them when none is.
fn coloured<'a>(list: &[&'a Product], stock: crate::Stock) -> Vec<&'a Product> {
    let same: Vec<_> = list
        .iter()
        .copied()
        .filter(|p| p.shows_colour(stock))
        .collect();
    if same.is_empty() { list.to_vec() } else { same }
}

/// The approved product, made from the approval's choice of stock and what the tag says.
fn approved_product(
    proof: &Approval,
    model: &crate::printers::Model,
    size: Preset,
    total: u16,
) -> Product {
    let family = model
        .name
        .split('_')
        .next()
        .unwrap_or(model.name)
        .to_owned();
    let (id, name, colour) = match &proof.stock_product {
        Some(chosen) => (
            chosen.id.clone(),
            chosen.name.clone(),
            chosen.colour.clone(),
        ),
        None => (
            crate::new_id(),
            format!(
                "{} {} × {} mm",
                proof.stock.name(),
                size.across_mm,
                size.along_mm
            ),
            proof.stock.name().to_ascii_lowercase(),
        ),
    };
    Product {
        id,
        finish: name.clone(),
        name,
        material: "Substrate unspecified".into(),
        across_mm: size.across_mm,
        along_mm: size.along_mm,
        media: proof.media(),
        families: vec![family],
        labels_per_roll: u32::from(total),
        colour,
        threshold: None,
    }
}

impl Stock {
    fn counted_for(&self, tag: &str) -> Option<&Counted> {
        self.counted.iter().find(|c| c.tag == tag)
    }

    /// About how many labels are left on the roll in `printer`: the owner's count when they
    /// corrected this roll, else the printer's tag, else stock's count for the loaded roll.
    pub fn roll_estimate(&self, printer: &str, verified: Option<&Verified>) -> Option<Estimate> {
        if let Some(status) = verified.and_then(Verified::roll_status) {
            return Some(self.tag_estimate(status));
        }
        let (product, roll) = self.loaded_roll(printer)?;
        Some(Estimate {
            left: roll.remaining,
            full: roll.full(product),
            source: Source::Stock,
        })
    }

    fn tag_estimate(&self, status: RollStatus) -> Estimate {
        let full = u32::from(status.total);
        match tag_id(status.tag).and_then(|tag| self.counted_for(&tag)) {
            Some(counted) => Estimate {
                left: counted
                    .left
                    .saturating_sub(u32::from(status.used.saturating_sub(counted.used)))
                    .min(status.left()),
                full,
                source: Source::Counted,
            },
            None => Estimate {
                left: status.left(),
                full,
                source: Source::Tag,
            },
        }
    }

    /// Records the owner's count of the roll in `printer`. A roll the printer reports by its
    /// tag keeps the count against that tag, and may not exceed the printer's own count; the
    /// roll recorded as loaded takes the count too unless a run still holds it. Without a tag,
    /// the count is the loaded roll's stock count.
    pub fn count_roll(
        &mut self,
        printer: &str,
        verified: Option<&Verified>,
        left: u32,
    ) -> Result<(), String> {
        self.require_idle()?;
        let loaded = self.loaded_roll(printer).map(|(_, roll)| roll.id);
        let Some(status) = verified.and_then(Verified::roll_status) else {
            let roll = loaded.ok_or(crate::diag!("inventory.count.no_roll"; "Record the loaded roll before counting it."))?;
            return self.adjust_roll(roll, left);
        };
        let tag = tag_id(status.tag).ok_or(
            crate::diag!("inventory.count.no_id"; "This roll’s tag has no ID. Correct the loaded roll’s stock count instead."),
        )?;
        if left > status.left() {
            return Err(crate::diag!(
                "inventory.count.above_tag",
                left = status.left()
            ));
        }
        self.counted.retain(|c| c.tag != tag);
        if self.counted.len() >= crate::units::STOCK_COUNTED_ROLLS {
            self.counted.remove(0);
        }
        self.counted.push(Counted {
            tag: tag.clone(),
            used: status.used,
            left,
        });
        if let Some(id) = loaded.filter(|&id| !self.has_pending_item(id)) {
            let free = !self
                .rolls
                .iter()
                .any(|r| r.id != id && r.tag.as_deref() == Some(tag.as_str()));
            // The loaded roll is this one: it takes the tag and, with it, the tag's full count.
            if free {
                self.take_tag(id, &tag, status.total);
            }
            let full = self
                .loaded_roll(printer)
                .map_or(left, |(product, roll)| roll.full(product));
            self.adjust_roll(id, left.min(full))?;
        }
        Ok(())
    }

    /// Records `tag` on roll `id` if it has none, and the tag's `total` as the roll's full
    /// count where it differs from the product's. A roll that already has a tag keeps it.
    fn take_tag(&mut self, id: u64, tag: &str, total: u16) {
        let Some(roll) = self.rolls.iter_mut().find(|r| r.id == id) else {
            return;
        };
        if roll.tag.as_deref().is_some_and(|t| t != tag) {
            return;
        }
        roll.tag = Some(tag.to_owned());
        let default = self
            .products
            .iter()
            .find(|p| p.id == roll.product)
            .map(|p| p.labels_per_roll);
        let total = u32::from(total);
        if roll.remaining <= total {
            roll.capacity = (default != Some(total)).then_some(total);
        }
    }

    /// About how much ribbon is left in `printer`, and how many of `proof`'s labels it covers.
    pub fn ribbon_estimate(&self, printer: &str, proof: &Approval) -> Option<RibbonEstimate> {
        let ribbon = self.loaded_ribbon(printer)?;
        let model = proof.target_model().ok()?;
        let pitch = pitch_mm(crate::labels::mask_size(&model, &proof.mask), proof.media());
        Some(RibbonEstimate {
            id: ribbon.id,
            left_mm: ribbon.remaining_mm,
            full_mm: ribbon.capacity_mm,
            labels: (f64::from(ribbon.remaining_mm) / f64::from(pitch)).floor() as u32,
        })
    }

    /// The roll `verified` reports in `printer`, when it suits `proof` and stock doesn't
    /// already record it as loaded there. The printer must be the approved model, and its roll
    /// tag must name a balance, the approved media and a size no other than the proof's. The
    /// product is the one the approval names, or the one product in stock that suits the proof,
    /// or a new one made from the approval when stock has none.
    pub fn reported_roll(
        &self,
        printer: &str,
        proof: &Approval,
        verified: &Verified,
    ) -> Option<Reported> {
        let model = proof.target_model().ok()?;
        let status = verified.roll_status()?;
        if verified.model != model.name
            || verified.roll_type != Some(proof.media().label_type())
            || status.left() == 0
        {
            return None;
        }
        let size = roll_size(&model, proof, verified)?;
        let label = crate::labels::mask_size(&model, &proof.mask);
        if self
            .loaded_roll(printer)
            .is_some_and(|(_, roll)| self.has_pending_item(roll.id))
        {
            return None;
        }
        let product = match &proof.stock_product {
            Some(chosen) => match self.products.iter().find(|p| p.id == chosen.id) {
                Some(p) if p.matches_proof(&model, proof.media(), Some(chosen), label) => Some(p),
                // Stock has a product of that name that no longer suits the approval.
                Some(_) => return None,
                None => None,
            },
            None => {
                let suits: Vec<_> = self
                    .products
                    .iter()
                    .filter(|p| p.matches_proof(&model, proof.media(), None, label))
                    .collect();
                let exact = verified
                    .stock_code
                    .as_deref()
                    .and_then(crate::labels::tagged_product_id);
                let counted: Vec<_> = suits
                    .iter()
                    .copied()
                    .filter(|p| p.labels_per_roll == u32::from(status.total))
                    .collect();
                match exact.and_then(|id| suits.iter().find(|p| p.id == id)) {
                    Some(p) => Some(*p),
                    None if suits.is_empty() => None,
                    None => {
                        let found = only(&coloured(&counted, proof.stock))
                            .or_else(|| only(&coloured(&suits, proof.stock)));
                        // Several products suit and the tag can't tell them apart.
                        Some(found?)
                    }
                }
            }
        };
        let tag = tag_id(status.tag);
        let estimate = self.tag_estimate(status).left;
        let Some(product) = product else {
            let new = approved_product(proof, &model, size, status.total);
            return Some(Reported {
                name: new.name.clone(),
                size,
                left: estimate,
                fix: RollFix::AddProduct(new),
                tag,
                total: status.total,
            });
        };
        // Stock already records a roll of the product as loaded here, and nothing says it's
        // another physical roll.
        if self.loaded_roll(printer).is_some_and(|(loaded, roll)| {
            loaded.id == product.id && (roll.tag.is_none() || roll.tag == tag)
        }) {
            return None;
        }
        let reported = |fix| Reported {
            fix,
            name: product.name.clone(),
            size: Preset {
                across_mm: product.across_mm,
                along_mm: product.along_mm,
            },
            left: estimate,
            tag: tag.clone(),
            total: status.total,
        };
        if let Some(roll) = tag
            .as_deref()
            .and_then(|tag| self.rolls.iter().find(|r| r.tag.as_deref() == Some(tag)))
        {
            // The tag is this physical roll: it must be the product, free to load, and not
            // already the one loaded here.
            if roll.product != product.id
                || self.has_pending_item(roll.id)
                || matches!(&roll.status, Status::Loaded(p) if p == printer)
            {
                return None;
            }
            return Some(reported(RollFix::Load { roll: roll.id }));
        }
        // An untagged roll of the product is the one loaded: opened if the printer has used
        // some of it, sealed if not.
        let opened = status.used > 0;
        let spare = self
            .rolls
            .iter()
            .filter(|r| {
                r.product == product.id
                    && r.tag.is_none()
                    && r.remaining > 0
                    && !matches!(r.status, Status::Loaded(_))
                    && !self.has_pending_item(r.id)
            })
            .max_by_key(|r| (matches!(r.status, Status::Open) == opened, r.remaining));
        Some(reported(match spare {
            Some(roll) => RollFix::Load { roll: roll.id },
            None => RollFix::AddRoll {
                product: product.id.clone(),
            },
        }))
    }

    /// Records the roll `verified` reports as loaded in `printer`, as [`Stock::reported_roll`]
    /// offers it now, adding the product and roll to stock where they're missing.
    pub fn use_reported_roll(
        &mut self,
        printer: &str,
        proof: &Approval,
        verified: &Verified,
    ) -> Result<Reported, String> {
        self.require_idle()?;
        let reported = self.reported_roll(printer, proof, verified).ok_or(
            crate::diag!("inventory.reported.changed"; "The printer’s roll no longer suits this proof. Verify the printer again."),
        )?;
        let roll = match &reported.fix {
            RollFix::Load { roll } => *roll,
            RollFix::AddRoll { product } => self.add_rolls(product, 1, "")?[0],
            RollFix::AddProduct(product) => {
                self.upsert_product(product.clone())?;
                self.add_rolls(&product.id, 1, "")?[0]
            }
        };
        let item = self
            .rolls
            .iter()
            .find(|r| r.id == roll)
            .ok_or(crate::diag!("inventory.missing"; "Unknown roll."))?;
        // A new roll, a sealed one whose count is still the product's, or one stock counts as
        // empty, starts from the tag: its full count and what it says is left. An opened roll
        // keeps stock's count, which the owner may have corrected.
        let from_tag = matches!(item.status, Status::Sealed) || item.remaining == 0;
        if from_tag && let Some(item) = self.rolls.iter_mut().find(|r| r.id == roll) {
            // Within the tag's full count, whatever the product's is.
            item.remaining = item.remaining.min(reported.left);
        }
        match &reported.tag {
            Some(tag) => self.take_tag(roll, tag, reported.total),
            None => {
                if let Some(item) = self.rolls.iter_mut().find(|r| r.id == roll)
                    && item.remaining <= u32::from(reported.total)
                {
                    item.capacity = Some(u32::from(reported.total));
                }
            }
        }
        if from_tag {
            self.adjust_roll(roll, reported.left)?;
        }
        self.set_loaded_roll(printer, Some(roll))?;
        Ok(reported)
    }

    /// The approved ribbon to record as loaded in `printer`, when stock records none there: a
    /// ribbon of the approved colour already in stock, else a new one.
    pub fn approved_ribbon(&self, printer: &str, proof: &Approval) -> Option<RibbonFix> {
        let model = proof.target_model().ok()?;
        if !model.uses_ribbon() || self.loaded_ribbon(printer).is_some() {
            return None;
        }
        ribbon_spec(model.name)?;
        let colour = proof.ribbon;
        let spare = self
            .ribbons
            .iter()
            .filter(|r| {
                r.fits(model.name)
                    && crate::Ribbon::from_name(&r.colour) == Some(colour)
                    && r.remaining_mm > 0
                    && !matches!(r.status, Status::Loaded(_))
                    && !self.has_pending_item(r.id)
            })
            .max_by_key(|r| (matches!(r.status, Status::Open), r.remaining_mm));
        Some(match spare {
            Some(ribbon) => RibbonFix::Load(ribbon.id),
            None => RibbonFix::Add {
                family: model.name.to_owned(),
                colour: colour.name().to_owned(),
            },
        })
    }

    /// What `proof` needs loaded in `printer` that isn't, for a queued run to go ahead after a
    /// roll or ribbon change: a roll of its approved product (an open roll first, then the fullest)
    /// and a ribbon of its colour. `None` when the loaded roll and ribbon already suit it, or the
    /// proof names no product to look for.
    pub fn swap_for(&self, printer: &str, proof: &Approval) -> Option<Swap> {
        let model = proof.target_model().ok()?;
        let size = crate::labels::mask_size(&model, &proof.mask);
        let fits = |p: &Product| {
            p.matches_proof(&model, proof.media(), proof.stock_product.as_ref(), size)
        };
        let roll_ok = self
            .loaded_roll(printer)
            .is_some_and(|(product, _)| fits(product));
        let ribbon_ok = !model.uses_ribbon()
            || self.loaded_ribbon(printer).is_some_and(|r| {
                r.fits(model.name) && crate::Ribbon::from_name(&r.colour) == Some(proof.ribbon)
            });
        if roll_ok && ribbon_ok {
            return None;
        }
        let wanted = proof.stock_product.as_ref()?;
        let roll = (!roll_ok)
            .then(|| {
                self.rolls
                    .iter()
                    .filter(|r| {
                        r.remaining > 0
                            && !matches!(r.status, Status::Loaded(_))
                            && !self.has_pending_item(r.id)
                    })
                    .filter_map(|r| Some((r, self.products.iter().find(|p| p.id == r.product)?)))
                    .filter(|(_, p)| fits(p))
                    .max_by_key(|(r, _)| (matches!(r.status, Status::Open), r.remaining))
                    .map(|(r, p)| SwapRoll {
                        id: r.id,
                        name: p.name.clone(),
                        size: Preset {
                            across_mm: p.across_mm,
                            along_mm: p.along_mm,
                        },
                        left: r.remaining,
                    })
            })
            .flatten();
        let ribbon = (!ribbon_ok)
            .then(|| {
                self.ribbons
                    .iter()
                    .filter(|r| {
                        r.fits(model.name)
                            && crate::Ribbon::from_name(&r.colour) == Some(proof.ribbon)
                            && r.remaining_mm > 0
                            && !matches!(r.status, Status::Loaded(_))
                            && !self.has_pending_item(r.id)
                    })
                    .max_by_key(|r| (matches!(r.status, Status::Open), r.remaining_mm))
                    .map(|r| (r.id, proof.ribbon))
            })
            .flatten();
        Some(Swap {
            missing_roll: (!roll_ok && roll.is_none()).then(|| wanted.name.clone()),
            missing_ribbon: (!ribbon_ok && ribbon.is_none()).then_some(proof.ribbon),
            roll,
            ribbon,
        })
    }

    /// Records the roll and ribbon of `swap` as loaded in `printer`, once the person has put them
    /// in. Refused while a run is being counted, or when stock lacks one of them.
    pub fn apply_swap(&mut self, printer: &str, swap: &Swap) -> Result<(), String> {
        self.require_idle()?;
        if !swap.ready() {
            return Err(crate::diag!("inventory.swap.missing"; "Stock has no roll or ribbon of the approved kind to load.").into());
        }
        if let Some(roll) = &swap.roll {
            self.set_loaded_roll(printer, Some(roll.id))?;
        }
        if let Some((id, _)) = swap.ribbon {
            self.set_loaded_ribbon(printer, Some(id))?;
        }
        Ok(())
    }

    /// Records the approved ribbon as loaded in `printer`, as [`Stock::approved_ribbon`]
    /// offers it now.
    pub fn use_approved_ribbon(&mut self, printer: &str, proof: &Approval) -> Result<u64, String> {
        self.require_idle()?;
        let id = match self.approved_ribbon(printer, proof).ok_or(
            crate::diag!("inventory.reported.ribbon_changed"; "A ribbon is already recorded for this printer."),
        )? {
            RibbonFix::Load(id) => id,
            RibbonFix::Add { family, colour } => self.add_ribbon(&family, &colour)?,
        };
        self.set_loaded_ribbon(printer, Some(id))?;
        Ok(id)
    }

    /// What Press offers for a run of `proof` that stock refused with `refusal`.
    pub fn remedy(
        &self,
        printer: &str,
        proof: &Approval,
        verified: Option<&Verified>,
        refusal: &RunRefusal,
    ) -> Option<Remedy> {
        match refusal {
            RunRefusal::Printer(_) => None,
            RunRefusal::Pending => Some(Remedy::Settle),
            RunRefusal::LoadProduct | RunRefusal::Product => Some(
                verified
                    .and_then(|v| self.reported_roll(printer, proof, v))
                    .map_or(Remedy::ChooseRoll, |r| Remedy::UseReported(Box::new(r))),
            ),
            // The printer's own count: Press offers to print what's left, then change rolls.
            RunRefusal::RollBalance(_) if verified.and_then(Verified::roll_status).is_some() => {
                None
            }
            RunRefusal::RollBalance(_) => self
                .loaded_roll(printer)
                .map(|(_, roll)| Remedy::CorrectRoll(roll.id)),
            RunRefusal::Ribbon => Some(Remedy::ChooseRibbon),
            RunRefusal::RibbonShort(_) => self
                .loaded_ribbon(printer)
                .map(|ribbon: &Ribbon| Remedy::CorrectRibbon(ribbon.id)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::assert_diagnostic;

    /// A queued run for laser silver and a black ribbon, with gold labels and a blue ribbon in the
    /// printer: stock offers the open laser silver roll over the sealed one, and a black ribbon.
    #[test]
    fn a_run_for_other_supplies_is_offered_the_right_roll_and_ribbon() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        let gold = stock.add_rolls("m2-gold-40x20", 1, "").unwrap()[0];
        let sealed = stock.add_rolls(LASER, 1, "").unwrap()[0];
        let open = stock.add_rolls(LASER, 1, "").unwrap()[0];
        stock.adjust_roll(open, 200).unwrap();
        let blue = stock.add_ribbon("M3", "blue").unwrap();
        stock.set_loaded_roll(PRINTER, Some(gold)).unwrap();
        stock.set_loaded_ribbon(PRINTER, Some(blue)).unwrap();
        // Make one roll open: it was loaded once and put back.
        stock.set_loaded_roll(PRINTER, Some(open)).unwrap();
        stock.set_loaded_roll(PRINTER, Some(gold)).unwrap();
        assert!(matches!(
            stock.rolls.iter().find(|r| r.id == open).unwrap().status,
            Status::Open
        ));

        // No black ribbon yet: the roll is offered, the ribbon is missing, and nothing can be applied.
        let swap = stock.swap_for(PRINTER, proof).unwrap();
        assert_eq!(swap.roll.as_ref().map(|r| r.id), Some(open));
        assert_eq!(swap.missing_ribbon, Some(crate::Ribbon::Black));
        assert!(!swap.ready());
        assert!(stock.apply_swap(PRINTER, &swap).is_err());
        assert_eq!(stock.loaded_roll(PRINTER).unwrap().1.id, gold);

        let black = stock.add_ribbon("M3", "black").unwrap();
        let swap = stock.swap_for(PRINTER, proof).unwrap();
        assert_eq!(
            (swap.roll.as_ref().map(|r| r.id), swap.ribbon),
            (Some(open), Some((black, crate::Ribbon::Black)))
        );
        stock.apply_swap(PRINTER, &swap).unwrap();
        assert_eq!(stock.loaded_roll(PRINTER).unwrap().1.id, open);
        assert_eq!(stock.loaded_ribbon(PRINTER).unwrap().id, black);
        // Everything fits now, so there's nothing to change, and the run passes stock's check.
        assert_eq!(stock.swap_for(PRINTER, proof), None);
        assert!(stock.check_run(PRINTER, proof, 1, None).is_ok());
        let _ = sealed;
    }

    const PRINTER: &str = "press";
    const LASER: &str = "m2-laser-silver-40x20";

    /// A 40 × 20 mm proof for the M3, approved for laser silver stock and a black ribbon.
    fn approved(choose: bool) -> crate::Project {
        let mut project = crate::Project::demo();
        let model = project.master.printer_model().unwrap();
        assert_eq!(model.name, "M3");
        (project.master.width_mm, project.master.height_mm) =
            crate::labels::design_size(&model, 40., 20.);
        project.variants[0].stock = crate::Stock::Silver;
        project.variants[0].ribbon = crate::Ribbon::Black;
        if choose {
            let product = Stock::default()
                .products
                .into_iter()
                .find(|p| p.id == LASER)
                .unwrap();
            project.variants[0].choose_product(&product);
        }
        project.approve(0).unwrap();
        project
    }

    /// The M3 reporting a tagged 40 × 20 mm gap roll with `used` of `total` labels used.
    fn m3(used: u16, total: u16) -> Verified {
        Verified {
            model: "M3".into(),
            model_id: 0,
            protocol: 4,
            high_speed: false,
            usb_identity: None,
            sample_routine: None,
            connection_warning: None,
            firmware: None,
            hardware: None,
            battery: None,
            head_dots: crate::printers::named("M3").unwrap().head_dots,
            roll: Some((used, total)),
            stock_code: Some("40x20".into()),
            roll_tag: Some([0xa1, 2, 3, 4, 5, 6, 7, 8]),
            roll_type: Some(1),
            roll_printed: 0,
            starting_roll: None,
            attempts: 1,
        }
    }

    const TAG: &str = "a102030405060708";

    #[test]
    fn tags_are_written_as_hex_and_an_empty_tag_has_no_id() {
        assert_eq!(tag_id([0xa1, 2, 3, 4, 5, 6, 7, 8]).as_deref(), Some(TAG));
        assert_eq!(tag_id([0; 8]), None);
        assert!(valid_tag(TAG));
        assert!(!valid_tag("A102030405060708"));
        assert!(!valid_tag("0000000000000000"));
        assert!(!valid_tag("a1020304"));
    }

    #[test]
    fn a_missing_roll_offers_the_reported_roll_and_adds_it_to_stock() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        let verified = m3(14, 200);
        assert!(matches!(
            stock.check_run(PRINTER, proof, 1, None),
            Err(RunRefusal::LoadProduct)
        ));
        let Some(Remedy::UseReported(offer)) =
            stock.remedy(PRINTER, proof, Some(&verified), &RunRefusal::LoadProduct)
        else {
            panic!("the reported roll is offered");
        };
        assert_eq!(
            offer.fix,
            RollFix::AddRoll {
                product: LASER.into()
            }
        );
        assert_eq!((offer.name.as_str(), offer.left), ("Laser Silver", 186));
        let used = stock.use_reported_roll(PRINTER, proof, &verified).unwrap();
        assert_eq!(used, *offer);
        let (product, roll) = stock.loaded_roll(PRINTER).unwrap();
        assert_eq!(product.id, LASER);
        assert_eq!((roll.remaining, roll.tag.as_deref()), (186, Some(TAG)));
        assert_eq!(roll.status, Status::Loaded(PRINTER.into()));
        stock.validate().unwrap();
        // An untagged roll of the product recorded as loaded is taken to be this one.
        stock.rolls[0].tag = None;
        assert_eq!(stock.reported_roll(PRINTER, proof, &verified), None);
        stock.rolls[0].tag = Some(TAG.into());
        assert!(stock.check_run(PRINTER, proof, 1, None).is_ok());
        // Recorded now, so there's nothing more to offer.
        assert_eq!(stock.reported_roll(PRINTER, proof, &verified), None);
    }

    #[test]
    fn the_tagged_roll_in_stock_or_a_spare_untagged_roll_is_loaded_rather_than_added() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let verified = m3(14, 200);
        let mut stock = Stock::default();
        let [sealed, open] = stock.add_rolls(LASER, 2, "").unwrap()[..] else {
            unreachable!()
        };
        stock.adjust_roll(open, 300).unwrap();
        // The printer has used some of this roll, so it's the opened one.
        let offer = stock.reported_roll(PRINTER, proof, &verified).unwrap();
        assert_eq!(offer.fix, RollFix::Load { roll: open });
        stock.use_reported_roll(PRINTER, proof, &verified).unwrap();
        let roll = stock.rolls.iter().find(|r| r.id == open).unwrap();
        // Stock keeps its own count for a roll it already had.
        assert_eq!((roll.remaining, roll.tag.as_deref()), (300, Some(TAG)));
        // A loaded roll of the product with another tag is another physical roll.
        stock.rolls.iter_mut().find(|r| r.id == open).unwrap().tag = Some("ff".repeat(8));
        assert_eq!(
            stock.reported_roll(PRINTER, proof, &verified).unwrap().fix,
            RollFix::Load { roll: sealed }
        );
        stock.rolls.iter_mut().find(|r| r.id == open).unwrap().tag = Some(TAG.into());
        // After the roll comes out, the tag finds it again rather than the sealed one.
        stock.set_loaded_roll(PRINTER, None).unwrap();
        assert_eq!(
            stock.reported_roll(PRINTER, proof, &verified).unwrap().fix,
            RollFix::Load { roll: open }
        );
        // A fresh roll the printer hasn't used is a sealed one.
        let mut other = m3(0, 200);
        other.roll_tag = Some([9; 8]);
        assert_eq!(
            stock.reported_roll(PRINTER, proof, &other).unwrap().fix,
            RollFix::Load { roll: sealed }
        );
    }

    #[test]
    fn a_product_missing_from_stock_is_made_from_the_approval_and_the_tag() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let verified = m3(0, 260);
        let mut stock = Stock::default();
        stock.remove_product(LASER).unwrap();
        let offer = stock.reported_roll(PRINTER, proof, &verified).unwrap();
        let RollFix::AddProduct(product) = &offer.fix else {
            panic!("{offer:?}")
        };
        assert_eq!(product.id, LASER);
        assert_eq!(product.name, "Laser Silver");
        assert_eq!(product.colour, "silver");
        assert_eq!((product.across_mm, product.along_mm), (40., 20.));
        assert_eq!(
            (product.labels_per_roll, product.media),
            (260, crate::Media::Gap)
        );
        assert_eq!(product.families, ["M3"]);
        stock.use_reported_roll(PRINTER, proof, &verified).unwrap();
        stock.validate().unwrap();
        assert_eq!(stock.loaded_roll(PRINTER).unwrap().1.remaining, 260);
        assert!(stock.check_run(PRINTER, proof, 1, None).is_ok());

        // Without a chosen product, the approval's stock colour and size name the new one.
        let project = approved(false);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        stock.products.clear();
        let offer = stock.reported_roll(PRINTER, proof, &verified).unwrap();
        assert_eq!(offer.name, "Silver 40 × 20 mm");
        stock.use_reported_roll(PRINTER, proof, &verified).unwrap();
        stock.validate().unwrap();
        assert!(stock.check_run(PRINTER, proof, 1, None).is_ok());
    }

    #[test]
    fn several_suitable_products_without_a_choice_are_told_apart_by_count_and_colour() {
        let project = approved(false);
        let proof = &project.approvals[0];
        let stock = Stock::default();
        // Brushed silver and a white product hold 260; the proof's silver picks one.
        assert_eq!(
            stock
                .reported_roll(PRINTER, proof, &m3(0, 260))
                .unwrap()
                .fix,
            RollFix::AddRoll {
                product: "m2-brushed-silver-40x20".into()
            }
        );
        // Two silver products hold 345, and no product 85: no guess either way.
        assert_eq!(stock.reported_roll(PRINTER, proof, &m3(0, 345)), None);
        assert_eq!(stock.reported_roll(PRINTER, proof, &m3(0, 85)), None);
        // With one silver product in stock, the colour alone is enough.
        let mut only = Stock::default();
        only.products
            .retain(|p| !p.colour.eq_ignore_ascii_case("silver") || p.id == LASER);
        assert_eq!(
            only.reported_roll(PRINTER, proof, &m3(0, 85)).unwrap().fix,
            RollFix::AddRoll {
                product: LASER.into()
            }
        );
    }

    #[test]
    fn nothing_is_offered_for_a_roll_that_does_not_suit_the_approval() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let stock = Stock::default();
        let offer = |v: &Verified| stock.reported_roll(PRINTER, proof, v);
        assert!(offer(&m3(14, 200)).is_some());
        let mut v = m3(14, 200);
        v.model = "M2_H".into();
        assert_eq!(offer(&v), None, "another model");
        let mut v = m3(14, 200);
        v.roll_type = Some(crate::Media::Transparent.label_type());
        assert_eq!(offer(&v), None, "another media");
        let mut v = m3(14, 200);
        v.stock_code = Some("50x30".into());
        assert_eq!(offer(&v), None, "another size");
        assert_eq!(offer(&m3(200, 200)), None, "an empty roll");
        let mut v = m3(14, 200);
        v.roll = None;
        assert_eq!(offer(&v), None, "no balance on the tag");
        let mut v = m3(14, 200);
        v.roll_tag = None;
        assert_eq!(offer(&v), None, "no tag");
        // A tag the catalogue can't size still offers the approved product at the proof's size.
        let mut v = m3(14, 200);
        v.stock_code = Some("T11230".into());
        assert_eq!(
            offer(&v).unwrap().size,
            Preset {
                across_mm: 40.,
                along_mm: 20.
            }
        );
    }

    #[test]
    fn a_roll_held_by_an_uncounted_run_or_known_as_another_product_is_left_alone() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let verified = m3(14, 200);
        let mut stock = Stock::default();
        let other = stock.add_rolls("m2-white-40x20", 1, "").unwrap()[0];
        stock.rolls[0].tag = Some(TAG.into());
        assert_eq!(stock.reported_roll(PRINTER, proof, &verified), None);
        stock.rolls[0].tag = None;
        stock.set_loaded_roll(PRINTER, Some(other)).unwrap();
        // A wrong roll recorded as loaded is replaced by the reported one.
        assert!(matches!(
            stock.check_run(PRINTER, proof, 1, None),
            Err(RunRefusal::Product)
        ));
        assert!(matches!(
            stock.remedy(PRINTER, proof, Some(&verified), &RunRefusal::Product),
            Some(Remedy::UseReported(_))
        ));
        // Unless a run still holds it.
        let mut white = approved(false);
        white.variants[0].stock = crate::Stock::White;
        let white_id = white.approve(0).unwrap();
        let white_proof = white.approvals.iter().find(|a| a.id == white_id).unwrap();
        stock
            .bind_run(
                PRINTER,
                white_proof,
                1,
                None,
                stock.assignment(PRINTER),
                None,
            )
            .unwrap();
        assert_eq!(stock.reported_roll(PRINTER, proof, &verified), None);
        assert_eq!(
            stock.remedy(PRINTER, proof, Some(&verified), &RunRefusal::Pending),
            Some(Remedy::Settle)
        );
        assert_diagnostic(crate::k!("inventory.reported.changed"), || {
            stock.use_reported_roll(PRINTER, proof, &verified)
        });
    }

    #[test]
    fn every_supply_refusal_has_its_remedy() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        // No printer report: the roll is chosen in Stock.
        assert_eq!(
            stock.remedy(PRINTER, proof, None, &RunRefusal::LoadProduct),
            Some(Remedy::ChooseRoll)
        );
        assert_eq!(
            stock.remedy(PRINTER, proof, None, &RunRefusal::Product),
            Some(Remedy::ChooseRoll)
        );
        assert_eq!(
            stock.remedy(PRINTER, proof, None, &RunRefusal::Printer("x".into())),
            None
        );
        let roll = stock.add_rolls(LASER, 1, "").unwrap()[0];
        stock.set_loaded_roll(PRINTER, Some(roll)).unwrap();
        assert_eq!(
            stock.remedy(PRINTER, proof, None, &RunRefusal::RollBalance(2)),
            Some(Remedy::CorrectRoll(roll))
        );
        // The printer's own count is answered by printing what's left.
        assert_eq!(
            stock.remedy(
                PRINTER,
                proof,
                Some(&m3(198, 200)),
                &RunRefusal::RollBalance(2)
            ),
            None
        );
        let ribbon = stock.add_ribbon("M3", "Gold").unwrap();
        stock.set_loaded_ribbon(PRINTER, Some(ribbon)).unwrap();
        assert!(matches!(
            stock.check_run(PRINTER, proof, 1, None),
            Err(RunRefusal::Ribbon)
        ));
        assert_eq!(
            stock.remedy(PRINTER, proof, None, &RunRefusal::Ribbon),
            Some(Remedy::ChooseRibbon)
        );
        stock.ribbons[0].colour = "Black".into();
        stock.adjust_ribbon(ribbon, 2 * 23 + 10).unwrap();
        assert!(matches!(
            stock.check_run(PRINTER, proof, 3, None),
            Err(RunRefusal::RibbonShort(2))
        ));
        assert_eq!(
            stock.remedy(PRINTER, proof, None, &RunRefusal::RibbonShort(2)),
            Some(Remedy::CorrectRibbon(ribbon))
        );
    }

    #[test]
    fn a_hand_count_lowers_the_tag_estimate_and_counts_down_from_there() {
        let mut stock = Stock::default();
        let roll = stock.add_rolls(LASER, 1, "").unwrap()[0];
        stock.set_loaded_roll(PRINTER, Some(roll)).unwrap();
        // The tag says 85 left.
        let verified = m3(115, 200);
        let tagged = stock.roll_estimate(PRINTER, Some(&verified)).unwrap();
        assert_eq!(
            tagged,
            Estimate {
                left: 85,
                full: 200,
                source: Source::Tag
            }
        );
        assert!(tagged.short_for(86) && !tagged.short_for(85));
        assert_eq!(
            stock.count_roll(PRINTER, Some(&verified), 86).unwrap_err(),
            "The printer counts 85 left on this roll. Enter that many or fewer."
        );
        stock.count_roll(PRINTER, Some(&verified), 37).unwrap();
        stock.validate().unwrap();
        let counted = stock.roll_estimate(PRINTER, Some(&verified)).unwrap();
        assert_eq!((counted.left, counted.source), (37, Source::Counted));
        // The loaded roll takes the count and the tag.
        let r = &stock.rolls[0];
        assert_eq!((r.remaining, r.tag.as_deref()), (37, Some(TAG)));
        // Ten more labels used, wherever they printed.
        assert_eq!(
            stock
                .roll_estimate(PRINTER, Some(&m3(125, 200)))
                .unwrap()
                .left,
            27
        );
        assert!(
            stock
                .roll_estimate(PRINTER, Some(&m3(190, 200)))
                .unwrap()
                .near_end()
        );
        // It survives a save.
        let reread: Stock = serde_json::from_value(serde_json::to_value(&stock).unwrap()).unwrap();
        assert_eq!(
            reread
                .roll_estimate(PRINTER, Some(&m3(125, 200)))
                .unwrap()
                .left,
            27
        );
        // Another roll keeps the printer's own count.
        let mut other = m3(115, 200);
        other.roll_tag = Some([3; 8]);
        assert_eq!(
            stock.roll_estimate(PRINTER, Some(&other)).unwrap().source,
            Source::Tag
        );
        // Without a tag, the count is the loaded roll's stock count.
        stock.count_roll(PRINTER, None, 20).unwrap();
        assert_eq!(
            stock.roll_estimate(PRINTER, None).unwrap(),
            Estimate {
                left: 20,
                full: 345,
                source: Source::Stock
            }
        );
        let mut untagged = m3(0, 200);
        untagged.roll_tag = Some([0; 8]);
        assert_diagnostic(crate::k!("inventory.count.no_id"), || {
            stock.count_roll(PRINTER, Some(&untagged), 10)
        });
        stock.set_loaded_roll(PRINTER, None).unwrap();
        assert_diagnostic(crate::k!("inventory.count.no_roll"), || {
            stock.count_roll(PRINTER, None, 10)
        });
    }

    #[test]
    fn a_roll_takes_its_full_count_from_the_tag_rather_than_the_product() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        // Laser silver holds 345 by the catalogue; this roll's tag says 353, 3 used.
        let verified = m3(3, 353);
        stock.use_reported_roll(PRINTER, proof, &verified).unwrap();
        let (product, roll) = stock.loaded_roll(PRINTER).unwrap();
        assert_eq!(product.labels_per_roll, 345, "the product is unchanged");
        assert_eq!((roll.remaining, roll.full(product)), (350, 353));
        assert_eq!(roll.capacity, Some(353));
        stock.validate().unwrap();
        // A sealed roll already in stock takes the tag's counts too.
        let mut stock = Stock::default();
        let sealed = stock.add_rolls(LASER, 1, "").unwrap()[0];
        stock.use_reported_roll(PRINTER, proof, &verified).unwrap();
        let roll = &stock.rolls[0];
        assert_eq!(
            (roll.id, roll.remaining, roll.capacity),
            (sealed, 350, Some(353))
        );
        assert_eq!(roll.status, Status::Loaded(PRINTER.into()));
        // A smaller roll too, and a roll of the product's own count needs no override.
        let mut stock = Stock::default();
        stock
            .use_reported_roll(PRINTER, proof, &m3(0, 300))
            .unwrap();
        assert_eq!(
            (stock.rolls[0].remaining, stock.rolls[0].capacity),
            (300, Some(300))
        );
        let mut stock = Stock::default();
        stock
            .use_reported_roll(PRINTER, proof, &m3(0, 345))
            .unwrap();
        assert_eq!(
            (stock.rolls[0].remaining, stock.rolls[0].capacity),
            (345, None)
        );
        // Corrections stay within the roll's own full count.
        let id = stock.rolls[0].id;
        stock.rolls[0].capacity = Some(353);
        stock.adjust_roll(id, 353).unwrap();
        assert!(stock.adjust_roll(id, 354).is_err());
        // An older file without the field reads as the product's count.
        let mut value = serde_json::to_value(&stock).unwrap();
        value["rolls"][0]
            .as_object_mut()
            .unwrap()
            .remove("capacity");
        value["rolls"][0]["remaining"] = 345.into();
        let old: Stock = serde_json::from_value(value).unwrap();
        old.validate().unwrap();
        assert_eq!(old.rolls[0].capacity, None);
    }

    #[test]
    fn a_hand_count_survives_a_later_tag_reading_and_the_roll_being_recorded_again() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        let first = m3(115, 200);
        stock.use_reported_roll(PRINTER, proof, &first).unwrap();
        stock.count_roll(PRINTER, Some(&first), 37).unwrap();
        // The printer is verified again later: 5 more used, still 85 - 5 by its own count.
        let later = m3(120, 200);
        let estimate = stock.roll_estimate(PRINTER, Some(&later)).unwrap();
        assert_eq!((estimate.left, estimate.source), (32, Source::Counted));
        // The roll comes out and goes back in: recording it again keeps the hand count.
        stock.set_loaded_roll(PRINTER, None).unwrap();
        let again = stock.reported_roll(PRINTER, proof, &later).unwrap();
        assert_eq!(again.left, 32);
        stock.use_reported_roll(PRINTER, proof, &later).unwrap();
        assert_eq!(
            stock.loaded_roll(PRINTER).unwrap().1.remaining,
            37,
            "stock's own count"
        );
        assert_eq!(stock.roll_estimate(PRINTER, Some(&later)).unwrap().left, 32);
    }

    #[test]
    fn only_the_newest_counts_are_kept() {
        let mut stock = Stock::default();
        for n in 0..=crate::units::STOCK_COUNTED_ROLLS {
            let mut v = m3(0, 200);
            v.roll_tag = Some((n as u64 + 1).to_be_bytes());
            stock.count_roll(PRINTER, Some(&v), 100).unwrap();
        }
        assert_eq!(stock.counted.len(), crate::units::STOCK_COUNTED_ROLLS);
        assert_eq!(stock.counted[0].tag, "0000000000000002");
        stock.validate().unwrap();
        stock.counted.push(stock.counted[0].clone());
        assert!(stock.validate().is_err());
    }

    #[test]
    fn older_stock_files_read_without_tags_or_counts_and_stay_unchanged() {
        let mut stock = Stock::default();
        stock.add_rolls(LASER, 1, "").unwrap();
        let value = serde_json::to_value(&stock).unwrap();
        assert!(value.get("counted").is_none());
        assert!(value["rolls"][0].get("tag").is_none());
        let old: Stock = serde_json::from_value(value.clone()).unwrap();
        old.validate().unwrap();
        assert_eq!(serde_json::to_value(&old).unwrap(), value);
    }

    #[test]
    fn the_ribbon_estimate_counts_the_proof_s_labels_and_warns_at_a_fifth() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        assert_eq!(stock.ribbon_estimate(PRINTER, proof), None);
        assert_eq!(
            stock.approved_ribbon(PRINTER, proof),
            Some(RibbonFix::Add {
                family: "M3".into(),
                colour: "Black".into()
            })
        );
        let id = stock.use_approved_ribbon(PRINTER, proof).unwrap();
        let full = stock.ribbon_estimate(PRINTER, proof).unwrap();
        // 26 m of the proof's 20 mm labels, each with its 3 mm gap.
        let model = proof.target_model().unwrap();
        let pitch = pitch_mm(crate::labels::mask_size(&model, &proof.mask), proof.media());
        assert!((pitch - 23.).abs() < 0.1, "{pitch}");
        assert_eq!(
            (full.left_mm, full.full_mm, full.labels),
            (26_000, 26_000, (26_000. / pitch).floor() as u32)
        );
        assert!(!full.low());
        stock.adjust_ribbon(id, 5_200).unwrap();
        assert!(stock.ribbon_estimate(PRINTER, proof).unwrap().low());
        stock.adjust_ribbon(id, 5_201).unwrap();
        assert!(!stock.ribbon_estimate(PRINTER, proof).unwrap().low());
        // One is recorded now.
        assert_eq!(stock.approved_ribbon(PRINTER, proof), None);
        assert_diagnostic(crate::k!("inventory.reported.ribbon_changed"), || {
            stock.use_approved_ribbon(PRINTER, proof)
        });
    }

    #[test]
    fn a_spare_ribbon_of_the_approved_colour_is_loaded_before_a_new_one_is_added() {
        let project = approved(true);
        let proof = &project.approvals[0];
        let mut stock = Stock::default();
        stock.add_ribbon("M3", "Gold").unwrap();
        stock.add_ribbon("M2", "Black").unwrap();
        let black = stock.add_ribbon("M3", "Black").unwrap();
        assert_eq!(
            stock.approved_ribbon(PRINTER, proof),
            Some(RibbonFix::Load(black))
        );
        assert_eq!(stock.use_approved_ribbon(PRINTER, proof).unwrap(), black);
        assert_eq!(stock.ribbons.len(), 3);
        // A direct thermal printer takes no ribbon.
        let mut d11 = crate::Project::demo();
        let model = crate::printers::named("D11").unwrap();
        d11.master.retarget(&model).unwrap();
        (d11.master.width_mm, d11.master.height_mm) = crate::labels::design_size(&model, 12., 22.);
        d11.approve(0).unwrap();
        assert_eq!(stock.approved_ribbon("bench", &d11.approvals[0]), None);
    }
}
