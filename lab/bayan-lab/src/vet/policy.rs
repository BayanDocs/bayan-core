//! The safety check's policy: documents kept off the reference machine for where they were found, whatever their content.
//!
//! Test suites keep their fuzzer findings and crash samples among their other test files, such as Apache POI's `test-data/document/clusterfuzz-testcase-minimized-*`. Such files were made to break programs that read documents, and a sample that passes every content rule of the check may still break Word, through a flaw the check does not look for (ADR-0031, residual risk 1). So, besides the content checks, the check refuses ([LAB-002] scope, "Policy exclusion"):
//!
//! - a document whose path, in any place where it was found, contains "crash" or "fuzz" in any letter case ([`Rejection::CrashOrFuzzPath`]);
//! - a document found in a part of a source's test suite that holds exploit, crash or fuzzer samples, by the reviewed list [`Samples`] ([`Rejection::SamplePath`]);
//! - a private (T2) document, which never reaches the reference machine (ADR-0031 Decision 2; [`Rejection::PrivateTier`]).
//!
//! [LAB-002]: https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/LAB-002-word-ground-truth-harness.md

use std::collections::BTreeSet;

use super::Rejection;
use crate::manifest::{Document, is_source_name};

/// The first line of a list of sample folders and file-name patterns.
pub const SAMPLES_HEADER: &str = "source\tpattern\twhy";

/// The largest list of samples accepted, in bytes.
pub const MAX_SAMPLES_SIZE: u64 = 1024 * 1024;

/// One part of a source's test suite that holds exploit, crash or fuzzer samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleRule {
    /// The source, by its name in the manifest.
    pub source: String,
    /// The paths it covers: a path in the source, in which `*` stands for any characters, `/` included, compared without regard to the case of ASCII letters, as a whole.
    pub pattern: String,
    /// What the samples are.
    pub why: String,
}

/// The reviewed list of the parts of each source's test suite that hold exploit, crash or fuzzer samples.
///
/// It is a tab-separated text file, which GitHub shows as a table: its first line is [`SAMPLES_HEADER`], and every other line names a source, a pattern for the paths it covers (see [`SampleRule::pattern`]) and what the samples there are. Lines are sorted by source and pattern, each pair once, and end with a line feed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Samples {
    rules: Vec<SampleRule>,
}

impl Samples {
    /// Reads a list of samples.
    ///
    /// # Errors
    ///
    /// Every problem found, one per line, each naming its line: a wrong header, a line without exactly three fields, an invalid source name, an empty or ill-formed pattern, an empty reason, or lines out of order.
    pub fn parse(text: &str) -> Result<Self, String> {
        let Some(body) = text.strip_suffix('\n') else {
            return Err("a list of samples ends with a line feed".to_owned());
        };
        if body.contains('\r') {
            return Err(
                "a list of samples uses line feeds only, without carriage returns".to_owned(),
            );
        }
        let mut lines = body.split('\n');
        if lines.next() != Some(SAMPLES_HEADER) {
            return Err(format!(
                "the first line of a list of samples is `{}`",
                SAMPLES_HEADER.replace('\t', "<TAB>")
            ));
        }
        let mut problems = Vec::new();
        let mut rules: Vec<SampleRule> = Vec::new();
        for (index, line) in lines.enumerate() {
            let number = index + 2;
            let [source, pattern, why] = line.split('\t').collect::<Vec<_>>()[..] else {
                problems.push(format!(
                    "line {number}: three fields separated by tabs are expected"
                ));
                continue;
            };
            if !is_source_name(source) {
                problems.push(format!("line {number}: `{source}` is not a source name"));
            }
            if !is_pattern(pattern) {
                problems.push(format!(
                    "line {number}: the pattern is empty, starts or ends with spaces, starts with `/` or has a `..` segment"
                ));
            }
            if why.trim().is_empty() || why.trim() != why {
                problems.push(format!(
                    "line {number}: the description is empty or starts or ends with spaces"
                ));
            }
            if rules.last().is_some_and(|previous| {
                (previous.source.as_str(), previous.pattern.as_str()) >= (source, pattern)
            }) {
                problems.push(format!(
                    "line {number}: lines are sorted by source and pattern, each pair once"
                ));
            }
            rules.push(SampleRule {
                source: source.to_owned(),
                pattern: pattern.to_owned(),
                why: why.to_owned(),
            });
        }
        if problems.is_empty() {
            Ok(Self { rules })
        } else {
            Err(problems.join("\n"))
        }
    }

    /// The rules, in the order of the list.
    #[must_use]
    pub fn rules(&self) -> &[SampleRule] {
        &self.rules
    }

    /// Whether the path `path` of the source `source` is covered by a rule.
    #[must_use]
    pub fn covers(&self, source: &str, path: &str) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.source == source && pattern_matches(&rule.pattern, path))
    }
}

/// Whether `pattern` is a pattern a list may hold: a relative path, possibly with `*`, without spaces around it and without `..` segments.
fn is_pattern(pattern: &str) -> bool {
    !pattern.is_empty()
        && pattern.trim() == pattern
        && !pattern.starts_with('/')
        && !pattern.split('/').any(|segment| segment == "..")
        && !pattern.chars().any(char::is_control)
}

/// Whether `path` matches `pattern` as a whole, `*` standing for any characters (`/` included) and ASCII letters compared without regard to case.
#[must_use]
pub fn pattern_matches(pattern: &str, path: &str) -> bool {
    let pattern: Vec<char> = pattern
        .chars()
        .map(|character| character.to_ascii_lowercase())
        .collect();
    let path: Vec<char> = path
        .chars()
        .map(|character| character.to_ascii_lowercase())
        .collect();
    // The classic two-pointer match: on a mismatch, the last `*` takes one more character.
    let (mut p, mut s) = (0_usize, 0_usize);
    let mut star: Option<(usize, usize)> = None;
    while s < path.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, s));
                p += 1;
            }
            Some(&character) if path.get(s) == Some(&character) => {
                p += 1;
                s += 1;
            }
            _ => match star {
                Some((star_p, star_s)) => {
                    p = star_p + 1;
                    s = star_s + 1;
                    star = Some((star_p, star_s + 1));
                }
                None => return false,
            },
        }
    }
    pattern
        .get(p..)
        .is_some_and(|rest| rest.iter().all(|&character| character == '*'))
}

/// Whether a path contains "crash" or "fuzz", in any letter case.
#[must_use]
pub fn names_crash_or_fuzz(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("crash") || lower.contains("fuzz")
}

/// The policy's reasons to keep `document` off the reference machine, whatever its content: where it was found, and its tier.
#[must_use]
pub fn policy(document: &Document, samples: &Samples) -> BTreeSet<Rejection> {
    let mut reasons = BTreeSet::new();
    if document.tier.is_private() {
        reasons.insert(Rejection::PrivateTier);
    }
    for place in &document.provenance {
        let Some(path) = &place.path else {
            continue;
        };
        if names_crash_or_fuzz(path) {
            reasons.insert(Rejection::CrashOrFuzzPath);
        }
        if samples.covers(&place.source, path) {
            reasons.insert(Rejection::SamplePath);
        }
    }
    reasons
}
