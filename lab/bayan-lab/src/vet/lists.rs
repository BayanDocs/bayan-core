//! The safety check's two outputs: the approved list, which the Word harness on the reference machine trusts, and the rejection report, which says why every other document is kept off the machine.
//!
//! Both are tab-separated text files, which GitHub shows as tables, written deterministically: a header line, then one line per document (per reason, for the report), sorted, each ending with a line feed. They identify documents by SHA-256 only and give reasons from the check's fixed list of messages, never anything a document contains. CI writes them anew from the corpus and fails unless they equal the committed files byte for byte; nobody edits them by hand.
//!
//! - **The approved list** (`lab/corpus/approved.tsv`): `sha256` and `tier`, one line per accepted document, sorted by SHA-256.
//! - **The rejection report** (`lab/corpus/public/rejected.tsv`): `sha256` and `reason`, one line per reason of every rejected document, sorted by SHA-256 and then in the order of [`Rejection`].

use std::collections::{BTreeMap, BTreeSet};

use super::Rejection;
use crate::hash::Sha256;
use crate::manifest::Tier;

/// The first line of the approved list.
pub const APPROVED_HEADER: &str = "sha256\ttier";

/// The first line of the rejection report.
pub const REJECTED_HEADER: &str = "sha256\treason";

/// The largest approved list or rejection report accepted, in bytes.
pub const MAX_LIST_SIZE: u64 = 64 * 1024 * 1024;

/// The check's verdicts on a set of documents.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdicts {
    /// The accepted documents and their tiers.
    pub approved: BTreeMap<Sha256, Tier>,
    /// The rejected documents and every reason to reject each.
    pub rejected: BTreeMap<Sha256, BTreeSet<Rejection>>,
}

impl Verdicts {
    /// Records the verdict on one document: accepted if `reasons` is empty.
    pub fn record(&mut self, sha256: Sha256, tier: Tier, reasons: BTreeSet<Rejection>) {
        if reasons.is_empty() {
            self.approved.insert(sha256, tier);
        } else {
            self.rejected.insert(sha256, reasons);
        }
    }

    /// The approved list's text.
    #[must_use]
    pub fn approved_list(&self) -> String {
        let mut text = format!("{APPROVED_HEADER}\n");
        for (sha256, tier) in &self.approved {
            text.push_str(&format!("{sha256}\t{tier}\n"));
        }
        text
    }

    /// The rejection report's text.
    #[must_use]
    pub fn rejection_report(&self) -> String {
        let mut text = format!("{REJECTED_HEADER}\n");
        for (sha256, reasons) in &self.rejected {
            for reason in reasons {
                text.push_str(&format!("{sha256}\t{}\n", reason.message()));
            }
        }
        text
    }

    /// How many rejected documents each reason applies to, in the order of [`Rejection`].
    #[must_use]
    pub fn counts(&self) -> BTreeMap<Rejection, usize> {
        let mut counts = BTreeMap::new();
        for reason in self.rejected.values().flatten() {
            *counts.entry(*reason).or_insert(0) += 1;
        }
        counts
    }
}

/// Reads an approved list: the accepted documents and their tiers.
///
/// # Errors
///
/// What is wrong with the first line or line that is wrong: the header, a line without two fields, a SHA-256 that is not 64 lower-case hexadecimal digits, a tier that is not one, or lines out of order.
pub fn parse_approved_list(text: &str) -> Result<BTreeMap<Sha256, Tier>, String> {
    let body = text
        .strip_suffix('\n')
        .ok_or("an approved list ends with a line feed")?;
    if body.contains('\r') {
        return Err("an approved list uses line feeds only, without carriage returns".to_owned());
    }
    let mut lines = body.split('\n');
    if lines.next() != Some(APPROVED_HEADER) {
        return Err(format!(
            "the first line of an approved list is `{}`",
            APPROVED_HEADER.replace('\t', "<TAB>")
        ));
    }
    let mut approved = BTreeMap::new();
    for (index, line) in lines.enumerate() {
        let number = index + 2;
        let Some((sha256, tier)) = line.split_once('\t') else {
            return Err(format!(
                "line {number}: two fields separated by a tab are expected"
            ));
        };
        let sha256: Sha256 = sha256
            .parse()
            .map_err(|_| format!("line {number}: not a SHA-256 in lower-case hexadecimal"))?;
        let tier: Tier = tier
            .parse()
            .map_err(|error| format!("line {number}: {error}"))?;
        if approved
            .last_key_value()
            .is_some_and(|(last, _)| *last >= sha256)
        {
            return Err(format!(
                "line {number}: lines are sorted by SHA-256, each once"
            ));
        }
        approved.insert(sha256, tier);
    }
    Ok(approved)
}

/// Reads a rejection report: the rejected documents and the messages of their reasons, as written.
///
/// # Errors
///
/// What is wrong with the first line or line that is wrong: the header, a line without two fields, a SHA-256 that is not one, an empty reason, or lines out of order.
pub fn parse_rejection_report(text: &str) -> Result<BTreeMap<Sha256, Vec<String>>, String> {
    let body = text
        .strip_suffix('\n')
        .ok_or("a rejection report ends with a line feed")?;
    if body.contains('\r') {
        return Err("a rejection report uses line feeds only, without carriage returns".to_owned());
    }
    let mut lines = body.split('\n');
    if lines.next() != Some(REJECTED_HEADER) {
        return Err(format!(
            "the first line of a rejection report is `{}`",
            REJECTED_HEADER.replace('\t', "<TAB>")
        ));
    }
    let mut rejected: BTreeMap<Sha256, Vec<String>> = BTreeMap::new();
    let mut previous: Option<Sha256> = None;
    for (index, line) in lines.enumerate() {
        let number = index + 2;
        let Some((sha256, reason)) = line.split_once('\t') else {
            return Err(format!(
                "line {number}: two fields separated by a tab are expected"
            ));
        };
        let sha256: Sha256 = sha256
            .parse()
            .map_err(|_| format!("line {number}: not a SHA-256 in lower-case hexadecimal"))?;
        if reason.is_empty() {
            return Err(format!("line {number}: the reason is empty"));
        }
        if previous.is_some_and(|previous| previous > sha256) {
            return Err(format!("line {number}: lines are sorted by SHA-256"));
        }
        previous = Some(sha256);
        rejected.entry(sha256).or_default().push(reason.to_owned());
    }
    Ok(rejected)
}
