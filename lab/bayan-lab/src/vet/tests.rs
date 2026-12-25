//! Unit tests of the safety check's pieces that its public interface reaches only through whole packages: the classification of field instructions, the patterns of the sample list, and the two lists' formats. `tests/lab/vetting.rs` checks the rules through [`super::vet`] with crafted packages.

use std::collections::BTreeSet;

use super::Rejection;
use super::fields::{ACCEPTED, ACTIVE, Instruction, MAX_INSTRUCTION};
use super::lists::{Verdicts, parse_approved_list, parse_rejection_report};
use super::markup::{BOUND, IN_TYPE, PARAGRAPH_CONTENT, SPELLINGS, THROUGH};
use super::policy::{Samples, names_crash_or_fuzz, pattern_matches};
use crate::hash::Sha256;
use crate::manifest::Tier;
use crate::scan::vocabulary::namespace;

fn classify(instruction: &str) -> Option<Rejection> {
    Instruction::of(instruction).classify()
}

#[test]
fn the_field_lists_are_sorted_disjoint_and_upper_case() {
    assert!(ACCEPTED.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(ACTIVE.windows(2).all(|pair| pair[0] < pair[1]));
    for name in ACCEPTED.iter().chain(&ACTIVE) {
        assert!(
            !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_uppercase()),
            "{name}"
        );
    }
    for name in ACTIVE {
        assert!(!ACCEPTED.contains(&name), "{name}");
    }
}

#[test]
fn the_two_names_of_each_namespace_are_one_vocabulary() {
    // A part may write each of these namespaces under one of its names only; the check reads both as one vocabulary.
    let mut names = BTreeSet::new();
    for (transitional, strict) in SPELLINGS {
        assert!(names.insert(transitional) && names.insert(strict));
        assert!(
            strict.starts_with("http://purl.oclc.org/ooxml/"),
            "{strict}"
        );
        let (ns, is_strict) = namespace(transitional).unwrap();
        assert!(!is_strict, "{transitional}");
        assert_eq!(namespace(strict), Some((ns, true)), "{strict}");
    }
}

#[test]
fn the_markup_lists_are_sorted_and_unique() {
    // The handler looks elements up in them by binary search.
    for list in [
        &THROUGH[..],
        &IN_TYPE[..],
        &BOUND[..],
        &PARAGRAPH_CONTENT[..],
    ] {
        assert!(list.windows(2).all(|pair| pair[0] < pair[1]), "{list:?}");
    }
    // The elements that make up fields are handled before either list is consulted.
    for element in [
        "fldChar",
        "fldSimple",
        "instrText",
        "delInstrText",
        "ins",
        "del",
        "moveFrom",
        "moveTo",
        "rPr",
    ] {
        assert!(!THROUGH.contains(&element), "{element}");
    }
}

#[test]
fn accepted_types_in_any_case_and_with_switches() {
    for instruction in [
        "PAGE",
        " page ",
        "\tPage\\* MERGEFORMAT",
        "PAGE\\* MERGEFORMAT",
        "  TOC \\o \"1-3\" \\h \\z \\u ",
        "=SUM(ABOVE)",
        "= 2 + 2 \\# \"0.00\"",
        "REF _Ref123 \\h",
        "\u{a0}DATE \\@ \"d MMMM yyyy\"",
        "MERGEFIELD Name",
        "ADDIN ZOTERO_ITEM CSL_CITATION {}",
    ] {
        assert_eq!(classify(instruction), None, "{instruction:?}");
    }
}

#[test]
fn every_active_type_is_refused_in_any_case() {
    for name in ACTIVE {
        for spelling in [
            name.to_owned(),
            name.to_ascii_lowercase(),
            format!("  {name} \"x\" \"y\""),
        ] {
            assert_eq!(
                classify(&spelling),
                Some(Rejection::ActiveField(name)),
                "{spelling:?}"
            );
        }
    }
    // DDEAUTO is not DDE followed by something: the whole word counts.
    assert_eq!(
        classify("DdEaUtO x y"),
        Some(Rejection::ActiveField("DDEAUTO"))
    );
}

#[test]
fn unknown_and_ill_formed_types_are_refused() {
    for instruction in [
        "",
        "   ",
        "\\* MERGEFORMAT",
        "BOOKMARKNAME",
        "PAGE2",
        "M:USERCONTENT",
        "PAGE\"x\"",
        "ＤＤＥ x",
        "İNCLUDETEXT x",
        "\"PAGE\"",
    ] {
        assert_eq!(
            classify(instruction),
            Some(Rejection::UnknownField),
            "{instruction:?}"
        );
    }
}

#[test]
fn a_type_cut_off_by_the_limit_is_unknown() {
    let long = "A".repeat(MAX_INSTRUCTION + 10);
    assert_eq!(classify(&long), Some(Rejection::UnknownField));
    // A long instruction after a known type is fine.
    let padded = format!("PAGE {}", " ".repeat(MAX_INSTRUCTION * 2));
    assert_eq!(classify(&padded), None);
}

#[test]
fn links_only_within_the_document() {
    for instruction in [
        "HYPERLINK \\l \"_Toc123\"",
        "HYPERLINK \\l _Toc123",
        "HYPERLINK \\l \"a \\\"quoted\\\" mark\" \\o \"tip\" \\t \"_blank\" \\m \\n",
        "HYPERLINK \\l",
        "HYPERLINK \\l\"x\"",
        "hyperlink \\L \"x\" \\* MERGEFORMAT",
    ] {
        assert_eq!(classify(instruction), None, "{instruction:?}");
    }
    for instruction in [
        "HYPERLINK \"https://example.invalid/\"",
        "HYPERLINK https://example.invalid/",
        "HYPERLINK \\l \"x\" \"https://example.invalid/\"",
        "HYPERLINK \\lx",
        "HYPERLINK \\x \"y\"",
        "HYPERLINK \\l \"unterminated",
        "HYPERLINK \\l a\"b\"",
        "HYPERLINK \\",
    ] {
        assert_eq!(
            classify(instruction),
            Some(Rejection::OutsideLink),
            "{instruction:?}"
        );
    }
    let long = format!("HYPERLINK \\l \"{}\"", "x".repeat(MAX_INSTRUCTION));
    assert_eq!(classify(&long), Some(Rejection::OutsideLink));
}

#[test]
fn whether_a_type_has_ended() {
    let mut instruction = Instruction::default();
    instruction.push("  ");
    assert!(!instruction.type_has_ended());
    instruction.push("DD");
    assert!(!instruction.type_has_ended());
    instruction.push("E ");
    assert!(instruction.type_has_ended());
    assert!(Instruction::of("=").type_has_ended());
    assert!(Instruction::of("PAGE\\").type_has_ended());
    assert!(!Instruction::of("PAGE").type_has_ended());
}

#[test]
fn sample_patterns() {
    assert!(pattern_matches(
        "test-data/document/clusterfuzz-testcase-minimized-*",
        "test-data/document/clusterfuzz-testcase-minimized-POIFuzzer-1.docx"
    ));
    assert!(pattern_matches(
        "test-data/integration/stress*",
        "TEST-DATA/Integration/STRESS001.docx"
    ));
    assert!(pattern_matches("a/*/c.docx", "a/b/x/c.docx"));
    assert!(pattern_matches("*", "anything/at/all.docx"));
    assert!(pattern_matches("a*b*c", "abbbc"));
    assert!(!pattern_matches(
        "test-data/integration/stress*",
        "test-data/document/stress001.docx"
    ));
    assert!(!pattern_matches("a/b.docx", "a/b.docx.bak"));
    assert!(!pattern_matches("a*c", "abcd"));
    assert!(names_crash_or_fuzz("TestFiles/DA235-Crashes.docx"));
    assert!(names_crash_or_fuzz("fuzzing/corpus/a.docx"));
    assert!(names_crash_or_fuzz("x/CRASH-1.docx"));
    assert!(!names_crash_or_fuzz("test-data/document/51921.docx"));
}

#[test]
fn sample_lists_are_checked() {
    let good =
        "source\tpattern\twhy\nalpha\tdocs/fuzz*\tfuzzer findings\nbeta\tcrash-*\tcrash samples\n";
    let samples = Samples::parse(good).unwrap();
    assert!(samples.covers("alpha", "docs/fuzz/1.docx"));
    assert!(!samples.covers("beta", "docs/fuzz/1.docx"));
    for bad in [
        "source\tpattern\twhy",
        "source\tpattern\n",
        "source\tpattern\twhy\r\n",
        "source\tpattern\twhy\nalpha\t\twhy\n",
        "source\tpattern\twhy\nalpha\t/abs\twhy\n",
        "source\tpattern\twhy\nalpha\ta/../b\twhy\n",
        "source\tpattern\twhy\nalpha\tx\t\n",
        "source\tpattern\twhy\nbeta\tx\twhy\nalpha\tx\twhy\n",
        "source\tpattern\twhy\nalpha\tx\twhy\nalpha\tx\twhy\n",
        "source\tpattern\twhy\nalpha\tx\n",
        "source\tpattern\twhy\nnot a source\tx\twhy\n",
    ] {
        assert!(Samples::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_lists_are_written_sorted_and_read_back() {
    let mut verdicts = Verdicts::default();
    let (a, b, c) = (Sha256::of(b"a"), Sha256::of(b"b"), Sha256::of(b"c"));
    verdicts.record(b, Tier::T1, BTreeSet::new());
    verdicts.record(a, Tier::T0, BTreeSet::new());
    verdicts.record(
        c,
        Tier::T1,
        BTreeSet::from([
            Rejection::SvgPicture,
            Rejection::ActiveField("DDE"),
            Rejection::PrivateTier,
        ]),
    );
    let approved = verdicts.approved_list();
    let read = parse_approved_list(&approved).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!(read.get(&a), Some(&Tier::T0));
    let lines: Vec<&str> = approved.lines().collect();
    assert_eq!(lines.first(), Some(&"sha256\ttier"));
    let report = verdicts.rejection_report();
    let rejected = parse_rejection_report(&report).unwrap();
    assert_eq!(
        rejected.get(&c).unwrap(),
        &[
            Rejection::PrivateTier.message(),
            Rejection::SvgPicture.message(),
            "a field that fetches content from outside the document or runs something: DDE"
                .to_owned(),
        ]
    );
    assert!(parse_approved_list("sha256\ttier\nnot-a-digest\tT1\n").is_err());
    let (low, high) = if a < b { (a, b) } else { (b, a) };
    assert!(parse_approved_list(&format!("sha256\ttier\n{low}\tT1\n{high}\tT1\n")).is_ok());
    assert!(parse_approved_list(&format!("sha256\ttier\n{high}\tT1\n{low}\tT1\n")).is_err());
    assert!(parse_approved_list(&format!("sha256\ttier\n{low}\tT1\n{low}\tT1\n")).is_err());
    assert!(parse_approved_list(&format!("sha256\ttier\n{a}\tT9\n")).is_err());
    assert!(parse_rejection_report(&format!("sha256\treason\n{a}\t\n")).is_err());
}

/// A number for each kind of reason, from an exhaustive match: a new kind does not compile until it has one, and then [`every_reason_is_listed_with_a_fixed_and_distinct_message`] fails until [`Rejection::all`] lists it.
fn kind(reason: Rejection) -> usize {
    match reason {
        Rejection::PrivateTier => 0,
        Rejection::CrashOrFuzzPath => 1,
        Rejection::SamplePath => 2,
        Rejection::TooLarge => 3,
        Rejection::CompoundFile => 4,
        Rejection::PackageRefused => 5,
        Rejection::MissingPart => 6,
        Rejection::Template => 7,
        Rejection::MacroEnabled => 8,
        Rejection::NotWordprocessing => 9,
        Rejection::XmlRefused => 10,
        Rejection::TooManyParts => 11,
        Rejection::BytesOutsidePackage => 12,
        Rejection::ZipFreeFormBytes => 13,
        Rejection::Zip64EndRecords => 14,
        Rejection::UnacceptedExtraField => 15,
        Rejection::ExtraFieldContents => 16,
        Rejection::DescriptorWidth => 17,
        Rejection::EntryNotPart => 18,
        Rejection::UnacceptedPart => 19,
        Rejection::NotAPicture => 20,
        Rejection::UnacceptedRelationship => 21,
        Rejection::ExternalRelationship => 22,
        Rejection::UnresolvableTarget => 23,
        Rejection::UnreadTarget => 24,
        Rejection::PictureTarget => 25,
        Rejection::RelationshipsMarkup => 26,
        Rejection::MixedSpellings => 27,
        Rejection::ProcessContent => 28,
        Rejection::Macros => 29,
        Rejection::EmbeddedObject => 30,
        Rejection::ActiveX => 31,
        Rejection::AltChunk => 32,
        Rejection::DataBinding => 33,
        Rejection::BoundContent => 34,
        Rejection::ControlBlocks => 35,
        Rejection::EmbeddedFonts => 36,
        Rejection::DigitalSignature => 37,
        Rejection::SvgPicture => 38,
        Rejection::Metafile => 39,
        Rejection::WebExtension => 40,
        Rejection::PrinterSettings => 41,
        Rejection::MailMerge => 42,
        Rejection::SubdocumentOrFrame => 43,
        Rejection::AttachedTemplate => 44,
        Rejection::SchemaLibrary => 45,
        Rejection::OnlineVideo => 46,
        Rejection::OutsideLink => 47,
        Rejection::ActiveField(_) => 48,
        Rejection::UnknownField => 49,
        Rejection::ComputedFieldType => 50,
        Rejection::SplitField => 51,
        Rejection::UnreadableField => 52,
    }
}

#[test]
fn every_reason_is_listed_with_a_fixed_and_distinct_message() {
    let all = Rejection::all();
    // In the order of the report, each once.
    assert!(all.windows(2).all(|pair| pair[0] < pair[1]));
    let kinds: BTreeSet<usize> = all.iter().map(|reason| kind(*reason)).collect();
    assert_eq!(kinds, (0..=52).collect());
    assert_eq!(all.len(), 52 + ACTIVE.len());
    let messages: BTreeSet<String> = all.iter().map(|reason| reason.message()).collect();
    assert_eq!(messages.len(), all.len());
    for message in &messages {
        assert!(
            !message.is_empty() && !message.contains('\t') && !message.contains('\n'),
            "{message}"
        );
        assert_eq!(message.trim(), message);
    }
}
