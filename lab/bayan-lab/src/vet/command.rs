//! `bayan-lab corpus vet`: runs the document safety check over every document of a corpus manifest and writes the approved list and the rejection report.
//!
//! Each document is read from the store and checked against its SHA-256 before it is vetted, so the lists always describe the bytes that the manifest names. If a document cannot be read or does not match, the command writes neither list and fails: a list that left a document out would be wrong in silence. Messages name documents by SHA-256 only, and reasons by the check's fixed messages.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::lists::Verdicts;
use super::policy::{MAX_SAMPLES_SIZE, Samples, policy};
use super::{Rejection, vet};
use crate::cli::{Arguments, Outcome, load, manifest_path, read_up_to, store_of};
use crate::hash::Sha256;
use crate::scan::Limits;
use crate::store::Key;

/// `bayan-lab corpus vet --samples FILE --approved FILE --rejected FILE`, with the manifest and the store of every corpus command.
pub(crate) fn run(
    arguments: &Arguments,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<Outcome, String> {
    let manifest = load(&manifest_path(arguments)?, false)?;
    let store = store_of(arguments)?
        .ok_or_else(|| "give the store with --store ADDRESS (or BAYAN_LAB_STORE)".to_owned())?;
    let samples_path = required_path(arguments, "samples")?;
    let approved_path = required_path(arguments, "approved")?;
    let rejected_path = required_path(arguments, "rejected")?;
    let samples = match read_up_to(&samples_path, MAX_SAMPLES_SIZE) {
        Ok(Some(bytes)) => String::from_utf8(bytes)
            .map_err(|_| "the list of samples is not UTF-8 text".to_owned())
            .and_then(|text| Samples::parse(&text))
            .map_err(|error| format!("the list of samples is not valid:\n{error}"))?,
        Ok(None) => {
            return Err(format!(
                "the list of samples is larger than {MAX_SAMPLES_SIZE} bytes"
            ));
        }
        Err(error) => return Err(format!("cannot read the list of samples: {error}")),
    };
    for rule in samples.rules() {
        if !manifest.sources.contains_key(&rule.source) {
            return Err(format!(
                "the list of samples names the source `{}`, which the manifest does not have",
                rule.source
            ));
        }
    }
    let limits = Limits::DEFAULT;
    let mut verdicts = Verdicts::default();
    let mut unreadable = 0_usize;
    for document in &manifest.documents {
        let id = document.sha256.short();
        let bytes = match store
            .get(&Key::document(document.sha256))
            .map_err(|error| error.to_string())?
        {
            Some(bytes) if Sha256::of(&bytes) == document.sha256 => bytes,
            Some(_) => {
                let _ = writeln!(err, "{id}: the stored object does not match its SHA-256");
                unreadable += 1;
                continue;
            }
            None => {
                let _ = writeln!(err, "{id}: not in the store");
                unreadable += 1;
                continue;
            }
        };
        let mut reasons: BTreeSet<Rejection> = policy(document, &samples);
        reasons.extend(vet(&bytes, &limits));
        verdicts.record(document.sha256, document.tier, reasons);
    }
    if unreadable > 0 {
        let _ = writeln!(
            out,
            "corpus vet: {unreadable} documents could not be read; no list was written"
        );
        return Ok(Outcome::Failed);
    }
    write_atomically(&approved_path, &verdicts.approved_list())?;
    write_atomically(&rejected_path, &verdicts.rejection_report())?;
    let _ = writeln!(
        out,
        "corpus vet: {} documents, {} approved, {} rejected",
        manifest.documents.len(),
        verdicts.approved.len(),
        verdicts.rejected.len()
    );
    for (reason, count) in verdicts.counts() {
        let _ = writeln!(out, "  {count:>5}  {reason}");
    }
    Ok(Outcome::Success)
}

/// The path that a required option gives.
fn required_path(arguments: &Arguments, name: &str) -> Result<PathBuf, String> {
    match arguments.one(name)? {
        None => Err(format!("--{name} is required")),
        Some("") => Err(format!("--{name} cannot be empty")),
        Some(path) => Ok(PathBuf::from(path)),
    }
}

/// Writes `text` to `path` through a temporary file next to it, so an interrupted write never leaves half a list.
fn write_atomically(path: &Path, text: &str) -> Result<(), String> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".partial");
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, text)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    fs::rename(&temporary, path)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}
