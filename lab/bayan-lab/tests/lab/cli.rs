//! The `bayan-lab corpus` commands, run in-process on corpora in temporary folders, with a local-directory store.

use std::fs;
use std::path::{Path, PathBuf};

use bayan_lab::cli::{Environment, Outcome, run_in};
use bayan_lab::hash::Sha256;
use bayan_lab::manifest::{Document, GroundTruth, Manifest, Provenance, Tier};
use bayan_lab::store::Key;

use crate::support::{Docx, temporary_folder};

// REUSE-IgnoreStart: REUSE would read the test source's copyright statement as this file's own.
const COPYRIGHT: &str = "Copyright (c) Example";
// REUSE-IgnoreEnd

/// What one command printed, and how it ended.
#[derive(Debug)]
struct Ran {
    outcome: Outcome,
    out: String,
    err: String,
}

fn lab(args: &[&str]) -> Ran {
    let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    // Never the environment of whoever runs the tests: an exported BAYAN_LAB_MANIFEST must not change what they do.
    let outcome = run_in(&Environment::default(), &args, &mut out, &mut err);
    Ran {
        outcome,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// A corpus in a temporary folder: a manifest path, a store folder and a source checkout.
struct Corpus {
    folder: PathBuf,
    manifest: PathBuf,
    store: PathBuf,
    source: PathBuf,
}

impl Corpus {
    fn new(name: &str) -> Self {
        let folder = temporary_folder(name);
        let source = folder.join("source");
        fs::create_dir_all(source.join("sub")).unwrap();
        fs::write(
            source.join("LICENSE"),
            format!("MIT License\n\n{COPYRIGHT}\n"),
        )
        .unwrap();
        Self {
            manifest: folder.join("manifest.json"),
            store: folder.join("store"),
            folder,
            source,
        }
    }

    /// Runs a corpus command with this corpus's manifest and store, given before any `--`.
    fn run(&self, command: &[&str]) -> Ran {
        let mut args = vec!["corpus"];
        args.extend_from_slice(command);
        let options = [
            "--manifest",
            text(&self.manifest),
            "--store",
            text(&self.store),
        ];
        let at = args
            .iter()
            .position(|&arg| arg == "--")
            .unwrap_or(args.len());
        args.splice(at..at, options);
        lab(&args)
    }

    fn add_source(&self) -> Ran {
        let license = format!("LICENSE={}", text(&self.source.join("LICENSE")));
        self.run(&[
            "source",
            "add",
            "example",
            "--url",
            "https://example.invalid/repository",
            "--revision",
            "0123456789abcdef0123456789abcdef01234567",
            "--license",
            "MIT",
            "--copyright",
            COPYRIGHT,
            "--license-file",
            &license,
        ])
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Sha256 {
        fs::write(self.source.join(path), bytes).unwrap();
        Sha256::of(bytes)
    }

    fn manifest(&self) -> Manifest {
        Manifest::from_json(&fs::read_to_string(&self.manifest).unwrap()).unwrap()
    }

    fn object(&self, sha256: Sha256) -> PathBuf {
        Key::document(sha256)
            .path()
            .split('/')
            .fold(self.store.clone(), |path, segment| path.join(segment))
    }
}

fn table_document() -> Vec<u8> {
    Docx::new("<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>")
        .bytes()
}

fn text_document(words: &str) -> Vec<u8> {
    Docx::new(&format!("<w:p><w:r><w:t>{words}</w:t></w:r></w:p>")).bytes()
}

#[test]
fn a_corpus_from_its_source_to_its_verification() {
    let corpus = Corpus::new("lifecycle");
    let added = corpus.add_source();
    assert_eq!(added.outcome, Outcome::Success, "{}", added.err);
    assert_eq!(added.out, "source example: added\n");
    // Registering the same source again changes nothing; changing it is refused: sources never change.
    assert_eq!(corpus.add_source().out, "source example: unchanged\n");
    let license = format!("LICENSE={}", text(&corpus.source.join("LICENSE")));
    let changed = corpus.run(&[
        "source",
        "add",
        "example",
        "--url",
        "https://example.invalid/other",
        "--revision",
        "1",
        "--license",
        "MIT",
        "--copyright",
        COPYRIGHT,
        "--license-file",
        &license,
    ]);
    assert_eq!(changed.outcome, Outcome::Error);
    assert!(
        changed.err.contains("sources never change"),
        "{}",
        changed.err
    );

    let table = corpus.write("table.docx", &table_document());
    let words = corpus.write("sub/words.docx", &text_document("Words"));
    let excluded = corpus.write("excluded.docx", &text_document("Excluded"));
    corpus.write("broken.docx", b"not a package");
    let list = corpus.folder.join("excluded.tsv");
    fs::write(
        &list,
        format!("sha256\tsource\tpath\treason\n{excluded}\texample\texcluded.docx\tthird-party content\n"),
    )
    .unwrap();
    let root = text(&corpus.source).to_owned();
    let added = corpus.run(&[
        "add",
        "--source",
        "example",
        "--root",
        &root,
        "--exclude",
        text(&list),
        "--",
        "table.docx",
        "sub/words.docx",
        "excluded.docx",
        "broken.docx",
        "table.docx",
    ]);
    assert_eq!(
        added.outcome,
        Outcome::Failed,
        "one document is refused: {}",
        added.err
    );
    assert!(
        added
            .out
            .ends_with("corpus add: 2 added, 1 already in the corpus, 1 excluded, 1 refused\n"),
        "{}",
        added.out
    );
    assert!(added.out.contains(&format!(
        "excluded {} excluded.docx: third-party content",
        excluded.short()
    )));
    assert!(
        added.err.contains("refused broken.docx (") && added.err.contains("invalid ZIP container"),
        "{}",
        added.err
    );

    let manifest = corpus.manifest();
    assert_eq!(manifest.documents.len(), 2);
    let document = manifest.document(&words).unwrap();
    assert_eq!(document.tier, Tier::T1);
    assert_eq!(document.license, "MIT");
    assert_eq!(
        document.provenance.first().unwrap().path.as_deref(),
        Some("sub/words.docx")
    );
    assert!(document.scan.is_some());
    assert!(corpus.object(table).is_file());

    let verified = corpus.run(&["verify", "--exclude", text(&list)]);
    assert_eq!(
        verified.outcome,
        Outcome::Success,
        "{}{}",
        verified.out,
        verified.err
    );
    assert!(
        verified
            .out
            .contains("manifest: 2 documents from 1 sources, consistent")
    );
    assert!(
        verified
            .out
            .contains("exclusions: 0 of the 1 excluded documents in the manifest")
    );
    assert!(
        verified
            .out
            .contains("2 of 2 documents and 1 license texts present")
    );
    assert!(verified.out.ends_with("corpus verify: OK\n"));

    // Listing, filtered by feature, source and format.
    let listed = corpus.run(&["list", "--feature", "Grid, widths, fixed layout"]);
    assert_eq!(listed.outcome, Outcome::Success);
    assert_eq!(listed.out.lines().count(), 1);
    assert!(listed.out.contains(&table.to_string()));
    assert!(listed.out.trim_end().ends_with("example:table.docx"));
    assert_eq!(
        corpus
            .run(&["list", "--source", "example"])
            .out
            .lines()
            .count(),
        2
    );
    assert_eq!(corpus.run(&["list", "--source", "other"]).out, "");
    let json = corpus.run(&["list", "--format", "json"]).out;
    for line in json.lines() {
        serde_json::from_str::<serde_json::Value>(line).unwrap();
    }
    let unknown = corpus.run(&["list", "--feature", "Teleportation"]);
    assert_eq!(unknown.outcome, Outcome::Error);

    let stats = corpus.run(&["stats", "--title", "Test corpus"]);
    assert!(stats.out.starts_with("# Test corpus\n"));
    assert!(stats.out.contains("| Documents | 2 |"));
    let json = corpus.run(&["stats", "--format", "json"]).out;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["documents"],
        2
    );

    // Tagging again: nothing is out of date, unless everything is asked for.
    assert!(corpus.run(&["tag"]).out.contains("0 tagged"));
    let retagged = corpus.run(&["tag", "--all"]);
    assert_eq!(retagged.outcome, Outcome::Success);
    assert!(retagged.out.contains("2 tagged"));
    assert_eq!(
        corpus.manifest(),
        manifest,
        "tagging again changed the manifest"
    );
}

#[test]
fn verify_finds_damaged_missing_and_unexpected_objects() {
    let corpus = Corpus::new("damage");
    corpus.add_source();
    let first = corpus.write("first.docx", &text_document("First"));
    let second = corpus.write("second.docx", &text_document("Second"));
    let root = text(&corpus.source).to_owned();
    let added = corpus.run(&[
        "add",
        "--source",
        "example",
        "--root",
        &root,
        "first.docx",
        "second.docx",
    ]);
    assert_eq!(added.outcome, Outcome::Success, "{}", added.err);

    fs::write(corpus.object(first), b"tampered").unwrap();
    fs::remove_file(corpus.object(second)).unwrap();
    fs::write(corpus.store.join("objects").join("stray.docx"), b"stray").unwrap();
    let verified = corpus.run(&["verify"]);
    assert_eq!(verified.outcome, Outcome::Failed);
    assert!(verified.err.contains(&format!(
        "{}: the stored object does not match its SHA-256",
        first.short()
    )));
    assert!(
        verified
            .err
            .contains(&format!("{}: not in the store", second.short()))
    );
    assert!(
        verified
            .err
            .contains("unexpected object in the store: objects/stray.docx")
    );
    assert!(
        verified.out.ends_with("corpus verify: 3 problems\n"),
        "{}",
        verified.out
    );

    // Adding the files again repairs the store: documents already in the manifest are stored again if missing.
    fs::remove_file(corpus.object(first)).unwrap();
    fs::remove_file(corpus.store.join("objects").join("stray.docx")).unwrap();
    let readded = corpus.run(&[
        "add",
        "--source",
        "example",
        "--root",
        &root,
        "first.docx",
        "second.docx",
    ]);
    assert!(readded.out.contains("0 added, 2 already in the corpus"));
    assert_eq!(corpus.run(&["verify"]).outcome, Outcome::Success);

    // A document the exclusion list names fails verification.
    let list = corpus.folder.join("excluded.tsv");
    fs::write(
        &list,
        format!("sha256\tsource\tpath\treason\n{first}\texample\tfirst.docx\tlicense unclear\n"),
    )
    .unwrap();
    let verified = corpus.run(&["verify", "--exclude", text(&list)]);
    assert_eq!(verified.outcome, Outcome::Failed);
    assert!(
        verified
            .err
            .contains("the exclusion list excludes this document")
    );
    // A malformed exclusion list is refused before anything is done.
    fs::write(&list, "sha256,source,path,reason\n").unwrap();
    assert_eq!(
        corpus.run(&["verify", "--exclude", text(&list)]).outcome,
        Outcome::Error
    );
}

#[test]
fn add_never_leaves_the_root() {
    let corpus = Corpus::new("root");
    corpus.add_source();
    let outside = corpus.folder.join("private.docx");
    fs::write(&outside, text_document("Private")).unwrap();
    let root = text(&corpus.source).to_owned();
    for operand in [
        "../private.docx",
        "/etc/passwd",
        "sub/../../private.docx",
        "sub\\x.docx",
    ] {
        let added = corpus.run(&["add", "--source", "example", "--root", &root, operand]);
        assert_eq!(added.outcome, Outcome::Failed, "{operand}");
        assert!(
            added.err.contains("relative paths inside it"),
            "{operand}: {}",
            added.err
        );
    }
    let folder = corpus.run(&["add", "--source", "example", "--root", &root, "sub"]);
    assert!(folder.err.contains("not a regular file"), "{}", folder.err);
    // A symbolic link inside the source that points outside it is not followed. Creating one can fail on Windows without the privilege; then there is nothing to check.
    #[expect(
        deprecated,
        reason = "the one portable way to make a symbolic link; the platform functions need conditions this workspace does not approve"
    )]
    let linked = std::fs::soft_link(&outside, corpus.source.join("link.docx"));
    if linked.is_ok() {
        let added = corpus.run(&["add", "--source", "example", "--root", &root, "link.docx"]);
        assert_eq!(added.outcome, Outcome::Failed);
        assert!(
            added.err.contains("a symbolic link is on its path"),
            "{}",
            added.err
        );
        assert!(!corpus.manifest.exists() || corpus.manifest().documents.is_empty());
    }
}

#[test]
fn private_documents_record_no_names_and_their_messages_name_none() {
    let corpus = Corpus::new("private");
    let registered = corpus.run(&[
        "source",
        "add",
        "private-2026",
        "--url",
        "https://example.invalid/private",
        "--revision",
        "2026-10",
        "--license",
        "NOASSERTION",
        "--copyright",
        "",
    ]);
    assert_eq!(registered.outcome, Outcome::Success, "{}", registered.err);
    let document = corpus.folder.join("Jane Doe - medical report.docx");
    fs::write(&document, text_document("Private")).unwrap();
    let broken = corpus.folder.join("Jane Doe - tax return.docx");
    fs::write(&broken, b"broken").unwrap();
    let added = corpus.run(&[
        "add",
        "--source",
        "private-2026",
        "--tier",
        "T2",
        text(&document),
        text(&broken),
    ]);
    assert_eq!(added.outcome, Outcome::Failed);
    for output in [&added.out, &added.err] {
        assert!(!output.contains("Jane"), "a file name leaked: {output}");
    }
    assert!(added.out.contains("input 1"));
    assert!(added.err.contains("refused input 2"));
    let manifest = corpus.manifest();
    let entry = manifest.documents.first().unwrap();
    assert_eq!(entry.tier, Tier::T2);
    assert_eq!(entry.license, "NOASSERTION");
    assert_eq!(entry.provenance.first().unwrap().path, None);
    assert!(
        !fs::read_to_string(&corpus.manifest)
            .unwrap()
            .contains("Jane")
    );
    // Paths cannot be recorded for private documents, and public tiers need a license.
    let root = text(&corpus.folder).to_owned();
    assert_eq!(
        corpus
            .run(&[
                "add",
                "--source",
                "private-2026",
                "--tier",
                "T2",
                "--root",
                &root,
                "x.docx"
            ])
            .outcome,
        Outcome::Error
    );
    assert_eq!(
        corpus
            .run(&["add", "--source", "private-2026", text(&document)])
            .outcome,
        Outcome::Error
    );
}

#[test]
fn arguments_that_cannot_work() {
    for args in [
        &[][..],
        &["corpus"],
        &["corpus", "teleport"],
        &["corpus", "list"],
        &["corpus", "list", "--manifest"],
        &[
            "corpus",
            "verify",
            "--manifest",
            "a.json",
            "--colour",
            "red",
        ],
        &[
            "corpus",
            "stats",
            "--manifest",
            "/nonexistent/manifest.json",
        ],
    ] {
        let ran = lab(args);
        assert_eq!(ran.outcome, Outcome::Error, "{args:?}");
        assert!(ran.err.starts_with("bayan-lab: "), "{args:?}: {}", ran.err);
    }
    let help = lab(&["--help"]);
    assert_eq!(help.outcome, Outcome::Success);
    assert!(help.out.starts_with("Usage: bayan-lab corpus"));
    let corpus = Corpus::new("arguments");
    assert_eq!(
        corpus
            .run(&["add", "--source", "missing", "x.docx"])
            .outcome,
        Outcome::Error
    );
    corpus.add_source();
    assert_eq!(
        corpus
            .run(&["add", "--source", "example", "--tier", "T9", "x.docx"])
            .outcome,
        Outcome::Error
    );
    assert_eq!(
        corpus.run(&["stats", "--format", "xml"]).outcome,
        Outcome::Error
    );
    assert_eq!(Outcome::Error.code(), 2);
}

#[test]
fn a_document_has_one_tier() {
    let corpus = Corpus::new("tiers");
    corpus.add_source();
    let private = corpus.run(&[
        "source",
        "add",
        "private",
        "--url",
        "https://example.invalid/private",
        "--revision",
        "1",
        "--license",
        "NOASSERTION",
        "--copyright",
        "",
    ]);
    assert_eq!(private.outcome, Outcome::Success, "{}", private.err);
    let first = corpus.write("first.docx", &text_document("First"));
    let second = corpus.write("second.docx", &text_document("Second"));
    let root = text(&corpus.source).to_owned();
    // Private first, then the same bytes from a public source: refused, so the private document records no path.
    let file = text(&corpus.source.join("first.docx")).to_owned();
    assert_eq!(
        corpus
            .run(&["add", "--source", "private", "--tier", "T2", &file])
            .outcome,
        Outcome::Success
    );
    let public = corpus.run(&["add", "--source", "example", "--root", &root, "first.docx"]);
    assert_eq!(public.outcome, Outcome::Failed);
    assert!(
        public
            .err
            .contains("already in the corpus as a T2 document"),
        "{}",
        public.err
    );
    // Public first, then private: refused, so the public document does not gain a private source.
    assert_eq!(
        corpus
            .run(&["add", "--source", "example", "--root", &root, "second.docx"])
            .outcome,
        Outcome::Success
    );
    let file = text(&corpus.source.join("second.docx")).to_owned();
    let private = corpus.run(&["add", "--source", "private", "--tier", "T2", &file]);
    assert_eq!(private.outcome, Outcome::Failed);
    assert!(
        private
            .err
            .contains("already in the corpus as a T1 document"),
        "{}",
        private.err
    );
    let manifest = corpus.manifest();
    manifest.check().unwrap();
    assert_eq!(manifest.document(&first).unwrap().provenance.len(), 1);
    assert_eq!(manifest.document(&second).unwrap().provenance.len(), 1);
}

#[test]
fn a_mistyped_store_address_is_not_a_folder() {
    let corpus = Corpus::new("scheme");
    corpus.add_source();
    corpus.write("one.docx", &text_document("One"));
    let root = text(&corpus.source).to_owned();
    let manifest = text(&corpus.manifest).to_owned();
    for store in [
        "S3://bucket/private?endpoint=https://example.invalid",
        "s3:/bucket",
        "file:///tmp/store",
    ] {
        let ran = lab(&[
            "corpus",
            "add",
            "--manifest",
            &manifest,
            "--store",
            store,
            "--source",
            "example",
            "--root",
            &root,
            "one.docx",
        ]);
        assert_eq!(ran.outcome, Outcome::Error, "{store}");
        assert!(
            ran.err.contains("does not start a store address"),
            "{store}: {}",
            ran.err
        );
    }
    assert!(!std::path::Path::new("S3:").exists() && !std::path::Path::new("s3:").exists());
}

#[test]
fn a_refused_source_leaves_nothing_in_the_store() {
    let corpus = Corpus::new("orphan");
    let license = format!("LICENSE={}", text(&corpus.source.join("LICENSE")));
    let refused = corpus.run(&[
        "source",
        "add",
        "Bad_Name",
        "--url",
        "http://example.invalid/",
        "--revision",
        "1",
        "--license",
        "MIT",
        "--copyright",
        COPYRIGHT,
        "--license-file",
        &license,
    ]);
    assert_eq!(refused.outcome, Outcome::Error);
    assert!(
        refused.err.contains("names use lower-case letters"),
        "{}",
        refused.err
    );
    assert!(!corpus.store.join("licenses").exists());
    assert!(!corpus.manifest.exists());
}

#[test]
fn empty_notes_are_refused_before_anything_is_stored() {
    let corpus = Corpus::new("empty-notes");
    let license = format!("LICENSE={}", text(&corpus.source.join("LICENSE")));
    let source = corpus.run(&[
        "source",
        "add",
        "example",
        "--url",
        "https://example.invalid/repository",
        "--revision",
        "0123456789abcdef0123456789abcdef01234567",
        "--license",
        "MIT",
        "--copyright",
        COPYRIGHT,
        "--license-file",
        &license,
        "--notes",
        "",
    ]);
    assert_eq!(source.outcome, Outcome::Error);
    assert!(
        source.err.contains("--notes cannot be empty"),
        "{}",
        source.err
    );
    assert!(!corpus.store.exists());
    assert!(!corpus.manifest.exists());

    corpus.add_source();
    let sha256 = corpus.write("one.docx", &text_document("One"));
    let before = fs::read(&corpus.manifest).unwrap();
    let root = text(&corpus.source).to_owned();
    let added = corpus.run(&[
        "add", "--source", "example", "--root", &root, "--notes", " ", "one.docx",
    ]);
    assert_eq!(added.outcome, Outcome::Error);
    assert!(
        added.err.contains("--notes cannot be empty"),
        "{}",
        added.err
    );
    assert!(!corpus.object(sha256).exists());
    assert_eq!(fs::read(&corpus.manifest).unwrap(), before);
}

#[test]
fn names_from_outside_are_printed_harmlessly() {
    let corpus = Corpus::new("names");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    corpus.write("one.docx", &text_document("One"));
    assert_eq!(
        corpus
            .run(&["add", "--source", "example", "--root", &root, "one.docx"])
            .outcome,
        Outcome::Success
    );
    // A store file whose name holds terminal escape sequences (some systems refuse such names; then there is nothing to check).
    let hostile = corpus
        .store
        .join("objects")
        .join("x\u{1b}]0;pwned\u{7}\u{202E}y");
    if fs::write(&hostile, b"x").is_ok() {
        let verified = corpus.run(&["verify"]);
        assert!(
            verified
                .err
                .contains("unexpected object in the store: objects/x?]0;pwned??y"),
            "{:?}",
            verified.err
        );
        assert!(!verified.err.contains('\u{1b}') && !verified.err.contains('\u{202E}'));
    }
}

#[test]
fn messages_about_private_documents_name_no_part() {
    let corpus = Corpus::new("parts");
    corpus.run(&[
        "source",
        "add",
        "private",
        "--url",
        "https://example.invalid/private",
        "--revision",
        "1",
        "--license",
        "NOASSERTION",
        "--copyright",
        "",
    ]);
    // A part whose name says something about its author, and which is not well-formed.
    let package = Docx::new("<w:p/>")
        .part("word/Jane-Doe-diagnosis.xml", "styles", "<w:styles")
        .bytes();
    let file = corpus.folder.join("private.docx");
    fs::write(&file, &package).unwrap();
    let added = corpus.run(&["add", "--source", "private", "--tier", "T2", text(&file)]);
    assert_eq!(added.outcome, Outcome::Failed);
    assert!(
        added.err.contains("a part: unexpected end of input"),
        "{}",
        added.err
    );
    assert!(!added.err.to_lowercase().contains("jane"), "{}", added.err);
    // For a public source, where paths are recorded anyway, the part is named.
    corpus.add_source();
    fs::write(corpus.source.join("public.docx"), &package).unwrap();
    let root = text(&corpus.source).to_owned();
    let public = corpus.run(&["add", "--source", "example", "--root", &root, "public.docx"]);
    assert!(
        public.err.contains("part /word/Jane-Doe-diagnosis.xml"),
        "{}",
        public.err
    );
    // `corpus tag` keeps the rule too, for a private document the tagger cannot read: here one in the manifest untagged, as documents are after the tagging rules change.
    let mut manifest = corpus.manifest();
    let sha256 = Sha256::of(&package);
    manifest
        .insert(Document {
            sha256,
            size: u64::try_from(package.len()).unwrap(),
            tier: Tier::T2,
            license: "NOASSERTION".to_owned(),
            provenance: vec![Provenance {
                source: "private".to_owned(),
                path: None,
            }],
            scan: None,
            page_count: None,
            ground_truth: GroundTruth::default(),
            notes: None,
        })
        .unwrap();
    fs::write(&corpus.manifest, manifest.to_json().unwrap()).unwrap();
    let object = corpus.object(sha256);
    fs::create_dir_all(object.parent().unwrap()).unwrap();
    fs::write(&object, &package).unwrap();
    let tagged = corpus.run(&["tag"]);
    assert_eq!(tagged.outcome, Outcome::Failed);
    assert!(
        tagged
            .err
            .contains("cannot be tagged: a part: unexpected end of input"),
        "{}",
        tagged.err
    );
    assert!(
        !tagged.err.to_lowercase().contains("jane"),
        "{}",
        tagged.err
    );
}

#[test]
fn refusals_say_what_is_wrong() {
    let corpus = Corpus::new("refusals");
    corpus.add_source();
    for (command, expected) in [
        (
            &["list", "--source", "example", "--source", "other"][..],
            "--source may be given only once",
        ),
        // An operand where an option was meant would otherwise be ignored: this would verify without the store.
        (&["verify", "store"], "`corpus verify` takes no operand"),
        (&["tag", "everything"], "`corpus tag` takes no operand"),
        (&["list", "Arial"], "`corpus list` takes no operand"),
        (&["stats", "report.md"], "`corpus stats` takes no operand"),
    ] {
        let ran = corpus.run(command);
        assert_eq!(ran.outcome, Outcome::Error, "{command:?}");
        assert!(ran.err.contains(expected), "{command:?}: {}", ran.err);
    }
    // Without the corpus's own options, which would give `--store` twice.
    for (command, expected) in [
        (
            &["corpus", "schema", "extra"][..],
            "`corpus schema` takes no operand",
        ),
        (
            &["corpus", "verify", "--manifest", ""],
            "--manifest cannot be empty",
        ),
        (
            &[
                "corpus",
                "verify",
                "--manifest",
                text(&corpus.manifest),
                "--store",
                "",
            ],
            "--store cannot be empty",
        ),
    ] {
        let ran = lab(command);
        assert_eq!(ran.outcome, Outcome::Error, "{command:?}");
        assert!(ran.err.contains(expected), "{command:?}: {}", ran.err);
    }
}

#[test]
fn verify_checks_sizes_and_the_layout_the_tools_write() {
    let corpus = Corpus::new("sizes");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    let sha256 = corpus.write("one.docx", &text_document("One"));
    corpus.run(&["add", "--source", "example", "--root", &root, "one.docx"]);
    let original = fs::read_to_string(&corpus.manifest).unwrap();
    // A size the stored bytes do not have.
    let mut manifest = corpus.manifest();
    let size = manifest.documents[0].size;
    manifest.documents[0].size = size + 1;
    fs::write(&corpus.manifest, manifest.to_json().unwrap()).unwrap();
    let verified = corpus.run(&["verify"]);
    assert_eq!(verified.outcome, Outcome::Failed);
    assert!(
        verified.err.contains(&format!(
            "{}: size {} in the manifest, {size} in the store",
            sha256.short(),
            size + 1
        )),
        "{}",
        verified.err
    );
    // Bytes the tools would not write: a source given twice, which the reader resolves silently by keeping the second, so only the layout check sees it.
    let start = original.find("    \"example\": {").unwrap();
    let end = start + original[start..].find("\n    }").unwrap() + "\n    }".len();
    let entry = &original[start..end];
    let doubled = original.replacen(entry, &format!("{entry},\n{entry}"), 1);
    fs::write(&corpus.manifest, &doubled).unwrap();
    let verified = corpus.run(&["verify"]);
    assert_eq!(verified.outcome, Outcome::Failed, "{}", verified.err);
    assert!(
        verified
            .err
            .contains("the manifest is not in the layout the tools write"),
        "{}",
        verified.err
    );
    // Line endings do not count: a copy edited on Windows verifies.
    fs::write(&corpus.manifest, original.replace('\n', "\r\n")).unwrap();
    assert_eq!(corpus.run(&["verify"]).outcome, Outcome::Success);
    fs::write(&corpus.manifest, format!("{original}\n")).unwrap();
    let verified = corpus.run(&["verify"]);
    assert_eq!(verified.outcome, Outcome::Failed);
    assert!(
        verified
            .err
            .contains("the manifest is not in the layout the tools write"),
        "{}",
        verified.err
    );
    fs::write(&corpus.manifest, &original).unwrap();
    assert_eq!(corpus.run(&["verify"]).outcome, Outcome::Success);
}

#[test]
fn a_recorded_path_names_one_document() {
    let corpus = Corpus::new("same-path");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    let first = corpus.write("one.docx", &text_document("One"));
    corpus.run(&["add", "--source", "example", "--root", &root, "one.docx"]);
    // The file changed in the source's checkout: the same path cannot name other bytes.
    corpus.write("one.docx", &text_document("Changed"));
    let added = corpus.run(&["add", "--source", "example", "--root", &root, "one.docx"]);
    assert_eq!(added.outcome, Outcome::Failed);
    assert!(
        added.err.contains(&format!(
            "refused one.docx: this source path is already recorded for {}",
            first.short()
        )),
        "{}",
        added.err
    );
    assert_eq!(corpus.manifest().documents.len(), 1);
}

#[test]
fn lists_filter_by_font_and_script() {
    let corpus = Corpus::new("filters");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    let latin = corpus.write("latin.docx", &text_document("Latin"));
    let arabic = corpus.write(
        "arabic.docx",
        &Docx::new(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="Arial"/></w:rPr><w:t>مرحبا</w:t></w:r></w:p>"#,
        )
        .bytes(),
    );
    corpus.run(&[
        "add",
        "--source",
        "example",
        "--root",
        &root,
        "latin.docx",
        "arabic.docx",
    ]);
    let listed = |filter: &[&str]| -> Vec<String> {
        let mut command = vec!["list"];
        command.extend_from_slice(filter);
        corpus
            .run(&command)
            .out
            .lines()
            .map(|line| line.split(' ').next().unwrap_or_default().to_owned())
            .collect()
    };
    assert_eq!(listed(&["--font", "Arial"]), [arabic.to_string()]);
    assert_eq!(listed(&["--script", "Arabic"]), [arabic.to_string()]);
    assert_eq!(listed(&["--script", "Latin"]), [latin.to_string()]);
    assert!(listed(&["--font", "Missing"]).is_empty());
}

#[test]
fn tag_keeps_its_progress_when_the_store_fails() {
    let corpus = Corpus::new("progress");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    corpus.write("one.docx", &text_document("One"));
    corpus.write("two.docx", &text_document("Two"));
    corpus.run(&[
        "add", "--source", "example", "--root", &root, "one.docx", "two.docx",
    ]);
    let mut manifest = corpus.manifest();
    for document in &mut manifest.documents {
        document.scan = None;
    }
    fs::write(&corpus.manifest, manifest.to_json().unwrap()).unwrap();
    // The second document's object cannot be read.
    let unreadable = corpus.object(manifest.documents[1].sha256);
    fs::remove_file(&unreadable).unwrap();
    fs::create_dir(&unreadable).unwrap();
    let tagged = corpus.run(&["tag"]);
    assert_eq!(tagged.outcome, Outcome::Error);
    assert!(
        tagged.err.contains("tagged and saved before it: 1"),
        "{}",
        tagged.err
    );
    let after = corpus.manifest();
    assert!(after.documents[0].scan.is_some());
    assert!(after.documents[1].scan.is_none());
}

#[test]
fn strings_from_a_manifest_reach_the_terminal_escaped() {
    let corpus = Corpus::new("escaped");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    corpus.write("one.docx", &text_document("One"));
    corpus.run(&["add", "--source", "example", "--root", &root, "one.docx"]);
    // A manifest from elsewhere may hold any text: an escape sequence that would recolor the terminal, a right-to-left override.
    let mut manifest = corpus.manifest();
    manifest.documents[0].provenance[0].path = Some("sub/\u{1b}[31mred\u{202E}xcod.docx".into());
    manifest.documents[0].license = "MIT\u{1b}[0m".into();
    fs::write(&corpus.manifest, manifest.to_json().unwrap()).unwrap();
    let listed = corpus.run(&["list"]);
    let verified = corpus.run(&["verify"]);
    for output in [&listed.out, &listed.err, &verified.out, &verified.err] {
        assert!(!output.contains(['\u{1b}', '\u{202E}']), "{output:?}");
    }
    assert!(
        listed.out.contains("example:sub/?[31mred?xcod.docx"),
        "{}",
        listed.out
    );
    assert!(
        verified.err.contains("license `MIT?[0m`"),
        "{}",
        verified.err
    );
}

#[test]
fn the_environment_stands_in_for_missing_options() {
    let corpus = Corpus::new("environment");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    corpus.write("one.docx", &text_document("One"));
    corpus.run(&["add", "--source", "example", "--root", &root, "one.docx"]);
    let run = |environment: &Environment, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = run_in(environment, &args, &mut out, &mut err);
        (outcome, String::from_utf8(err).unwrap())
    };
    let set = Environment {
        manifest: Some(corpus.manifest.clone()),
        store: Some(text(&corpus.store).to_owned()),
    };
    let (outcome, err) = run(&set, &["corpus", "verify"]);
    assert_eq!(outcome, Outcome::Success, "{err}");
    // An option wins over the environment.
    let elsewhere = Environment {
        manifest: Some(corpus.folder.join("missing.json")),
        store: Some(text(&corpus.folder.join("missing-store")).to_owned()),
    };
    let (outcome, err) = run(
        &elsewhere,
        &[
            "corpus",
            "verify",
            "--manifest",
            text(&corpus.manifest),
            "--store",
            text(&corpus.store),
        ],
    );
    assert_eq!(outcome, Outcome::Success, "{err}");
    let (outcome, _) = run(&elsewhere, &["corpus", "verify"]);
    assert_eq!(outcome, Outcome::Error);
}

#[test]
fn vet_writes_both_lists_or_neither() {
    let corpus = Corpus::new("vet");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    let clean = corpus.write("clean.docx", &text_document("Clean"));
    let linked_document = Docx::new("<w:p/>")
        .relationship(
            "word/document.xml",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
            "https://example.invalid/",
            true,
        )
        .bytes();
    let linked = corpus.write("linked.docx", &linked_document);
    let sample = corpus.write("sub/words.docx", &text_document("Sample"));
    let crash = corpus.write("Crash-1.docx", &text_document("Crash"));
    let added = corpus.run(&[
        "add",
        "--source",
        "example",
        "--root",
        &root,
        "--",
        "clean.docx",
        "linked.docx",
        "sub/words.docx",
        "Crash-1.docx",
    ]);
    assert_eq!(added.outcome, Outcome::Success, "{}", added.err);
    let samples = corpus.folder.join("samples.tsv");
    fs::write(
        &samples,
        "source\tpattern\twhy\nexample\tsub/*\tthe test suite's fuzzer samples\n",
    )
    .unwrap();
    let approved = corpus.folder.join("approved.tsv");
    let rejected = corpus.folder.join("rejected.tsv");
    let vet = || {
        corpus.run(&[
            "vet",
            "--samples",
            text(&samples),
            "--approved",
            text(&approved),
            "--rejected",
            text(&rejected),
        ])
    };
    let ran = vet();
    assert_eq!(ran.outcome, Outcome::Success, "{}", ran.err);
    assert!(
        ran.out
            .starts_with("corpus vet: 4 documents, 1 approved, 3 rejected\n"),
        "{}",
        ran.out
    );
    assert_eq!(
        fs::read_to_string(&approved).unwrap(),
        format!("sha256\ttier\n{clean}\tT1\n")
    );
    let mut lines = [
        format!(
            "{linked}\ta relationship to a target outside the package (TargetMode=\"External\")"
        ),
        format!(
            "{sample}\tfound where its source's test suite keeps exploit, crash or fuzzer samples"
        ),
        format!("{crash}\tfound at a path that contains \"crash\" or \"fuzz\""),
    ];
    lines.sort();
    assert_eq!(
        fs::read_to_string(&rejected).unwrap(),
        format!("sha256\treason\n{}\n", lines.join("\n"))
    );
    // The same corpus gives the same bytes.
    let (first_approved, first_report) =
        (fs::read(&approved).unwrap(), fs::read(&rejected).unwrap());
    assert_eq!(vet().outcome, Outcome::Success);
    assert_eq!(fs::read(&approved).unwrap(), first_approved);
    assert_eq!(fs::read(&rejected).unwrap(), first_report);
    // A document that is missing from the store or does not match its SHA-256: neither list is written.
    let object = corpus.object(clean);
    fs::remove_file(&object).unwrap();
    let missing = vet();
    assert_eq!(missing.outcome, Outcome::Failed);
    assert!(
        missing
            .err
            .contains(&format!("{}: not in the store", clean.short())),
        "{}",
        missing.err
    );
    assert!(
        missing.out.contains("no list was written"),
        "{}",
        missing.out
    );
    fs::write(&object, b"other bytes").unwrap();
    let damaged = vet();
    assert_eq!(damaged.outcome, Outcome::Failed);
    assert!(
        damaged.err.contains(&format!(
            "{}: the stored object does not match its SHA-256",
            clean.short()
        )),
        "{}",
        damaged.err
    );
    assert_eq!(fs::read(&approved).unwrap(), first_approved);
    assert_eq!(fs::read(&rejected).unwrap(), first_report);
}

#[test]
fn vet_refuses_a_list_of_samples_it_cannot_trust() {
    let corpus = Corpus::new("vet-samples");
    corpus.add_source();
    let root = text(&corpus.source).to_owned();
    corpus.write("one.docx", &text_document("One"));
    corpus.run(&["add", "--source", "example", "--root", &root, "one.docx"]);
    let samples = corpus.folder.join("samples.tsv");
    let approved = corpus.folder.join("approved.tsv");
    let rejected = corpus.folder.join("rejected.tsv");
    for (list, message) in [
        (
            "source\tpattern\twhy\nother\t*\twhy\n",
            "names the source `other`, which the manifest does not have",
        ),
        ("sha256\tpattern\n", "the list of samples is not valid"),
        (
            "source\tpattern\twhy\nexample\t\twhy\n",
            "the list of samples is not valid",
        ),
    ] {
        fs::write(&samples, list).unwrap();
        let ran = corpus.run(&[
            "vet",
            "--samples",
            text(&samples),
            "--approved",
            text(&approved),
            "--rejected",
            text(&rejected),
        ]);
        assert_eq!(ran.outcome, Outcome::Error, "{list:?}");
        assert!(ran.err.contains(message), "{list:?}: {}", ran.err);
        assert!(!approved.exists() && !rejected.exists());
    }
    fs::write(&samples, "source\tpattern\twhy\n").unwrap();
    let without = corpus.run(&[
        "vet",
        "--samples",
        text(&samples),
        "--approved",
        text(&approved),
    ]);
    assert_eq!(without.outcome, Outcome::Error);
    assert!(
        without.err.contains("--rejected is required"),
        "{}",
        without.err
    );
}
