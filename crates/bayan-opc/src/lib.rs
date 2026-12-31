//! # bayan-opc
//!
//! Open Packaging Conventions: the hardened package layer under every `.docx` (ECMA-376 Part 2, work package [CORE-005]).
//!
//! A `.docx` file is a **package**: a ZIP archive whose entries are **parts** (the document text, styles, images and so on), with a **content types stream** that gives every part its media type and **relationships parts** that connect the package and its parts to other parts and to external resources. This crate is the first code to touch the bytes of a document someone else made, so it treats them as hostile ([threat model] T1, T3): every structure is checked before it is used, every size is limited before anything is decompressed, nothing in it is ever fetched or run, and it contains no `unsafe` code and no C code ([ADR-0006]).
//!
//! ## What is here
//!
//! - [`Package`] opens a package and checks it: the ZIP container, the part names, the content types stream and every relationships part. [`Package::read_part`] decompresses a part on demand; [`Package::relationships`] and [`Relationship::resolve`] follow relationships; [`Package::core_properties`] reads the title, author and dates.
//! - [`PackageWriter`] writes a package deterministically. Made from an opened package, it copies every untouched part's compressed bytes unchanged, so untouched parts stay byte-identical, the guarantee of lossless round-tripping ([ADR-0018] rule 3, Tier B of [ADR-0004]); changed metadata is rewritten with only its changed entries replaced.
//! - [`zip`]: the hardened ZIP reader and deterministic ZIP writer underneath, for the subset of ZIP that packages may use (stored and DEFLATE entries, data descriptors, ZIP64).
//! - [`PartName`], [`ContentTypes`], [`Relationships`] and [`CoreProperties`]: the pieces of the package model, each usable on its own.
//! - [`CompoundFile`]: read-only access to OLE compound files, for legacy `.doc` files, VBA projects and encrypted documents in later work packages.
//!
//! ```
//! use bayan_opc::{Limits, Package, PackageWriter, PartName, RelationshipSource, Target};
//!
//! # fn main() -> Result<(), bayan_opc::Error> {
//! // A minimal package, written with the writer.
//! let mut writer = PackageWriter::new();
//! let document = PartName::new("/word/document.xml")?;
//! writer.add_part(&document, "application/xml", b"<doc/>".to_vec())?;
//! let relationships = writer.relationships_mut(&RelationshipSource::Package)?;
//! let id = relationships.next_id();
//! relationships.add(bayan_opc::Relationship::new(id, "urn:example:main", "word/document.xml", bayan_opc::TargetMode::Internal))?;
//! let bytes = writer.finish()?;
//!
//! // Read back: open, follow the relationship, read the part.
//! let package = Package::open(&bytes, &Limits::default())?;
//! let main = package.relationships(&RelationshipSource::Package).and_then(|r| r.of_type("urn:example:main").next());
//! let Some(Ok(Target::Part(part))) = main.map(|r| r.resolve(&RelationshipSource::Package)) else {
//!     panic!("the relationship resolves to a part");
//! };
//! assert_eq!(package.read_part(&part)?, b"<doc/>");
//! assert_eq!(package.content_type(&part), Some("application/xml"));
//!
//! // Written again without changes, every part is byte-identical.
//! let again = PackageWriter::from_package(&package).finish()?;
//! assert_eq!(again, bytes);
//! # Ok(())
//! # }
//! ```
//!
//! ## Limits
//!
//! Every limit is a field of [`Limits`], with a default chosen to open ordinary documents comfortably and stop malicious ones; a host can raise one for a document the user trusts. The reader checks them before the work they protect:
//!
//! | Limit | Default | Checked |
//! |---|---|---|
//! | [`Limits::max_entries`] | 10,000 | when the end of the central directory is read, before any entry |
//! | [`Limits::max_name_length`] | 1,024 bytes | for each entry, before its name is read; also for part names and extensions in the content types stream |
//! | [`Limits::max_entry_size`] | 512 MiB | for each entry, from its declared size, before anything is decompressed; also the largest compound file stream |
//! | [`Limits::max_total_size`] | 2 GiB | for all entries together, before anything is decompressed |
//! | [`Limits::max_compression_ratio`] | 100 to 1 | for each entry, and for the archive as a whole, that uncompresses to more than [`Limits::compression_ratio_grace`] (1 MiB) |
//! | [`Limits::max_metadata_size`] | 8 MiB | for the content types stream, relationships parts and the core properties part, before they are decompressed |
//! | [`Limits::max_metadata_total_size`] | 16 MiB | for the content types stream, every relationships part and the core properties part together, before each is decompressed |
//! | [`Limits::max_xml_nodes`] | 250,000 | while metadata XML is read, for all the metadata of a package together, its core properties included |
//! | [`Limits::max_xml_depth`], [`Limits::max_xml_attributes`], [`Limits::max_xml_name_length`] | 64, 64, 256 bytes | while metadata XML is read; the name length also for relationship identifiers |
//! | [`Limits::max_compound_file_entries`] | 65,536 | while a compound file's entries are listed |
//!
//! Decompression never goes beyond a declared size: a part is read into memory set aside once, at exactly its declared size, which the limits have bounded, and decompression stops with an error as soon as the data would go beyond it. A part that is only checked, not kept (when the writer copies it unchanged), passes through a window of 128 KiB instead. Reading a part therefore takes at most [`Limits::max_entry_size`] bytes, plus that window, whatever its headers claim.
//!
//! The metadata parts are different. They are read with bayan-xml's streaming reader, which holds no tree, so a part's XML costs nothing once it is read (see "XML" below); but their models keep what they read, and some values several times (an override's part name, a relationship's identifier), as opening keeps every entry's name several times, and the decoded text of the content types stream and of every relationships part stays in memory, so that an unchanged part can be written back exactly. A character that takes two bytes in UTF-16 takes three in memory. What bounds the memory is therefore [`Limits::max_xml_nodes`], which bounds how many entries and relationships the models keep, together with [`Limits::max_metadata_total_size`] for the text, the limits on the values kept several times (no part name or extension in the content types stream longer than an entry name may be, and no relationship identifier longer than an XML name), and [`Limits::max_entries`] with [`Limits::max_name_length`] for the entries. All of a package's metadata shares the two budgets, the core properties included, which [`Package::core_properties`] reads after opening within what opening left. The memory adds up across a package: the list of entries and the models of the content types stream and of every relationships part stay in memory while the next part is read, and the part being read comes on top of them, decompressed and decoded. The bound is therefore the sum of two worst cases that separate limits govern, each measured on its own on 64-bit Linux, in a release build, as the peak that opening, and reading the core properties, adds to the process's resident memory, the larger of the peaks on the main thread and on a thread of its own (the memory allocator gives a thread an arena of its own, and the two peaks differ by up to about 8 MiB); whatever metadata the entries carry only takes away from what the other parts can use. The worst list of entries fills the entry limit with relationships parts whose source parts do not exist, with the longest names, in CJK characters, because opening keeps several copies of each name and a model of each relationships part: 73 MiB. The worst metadata, with both budgets, is a content types stream of 8 MiB with the longest part names allowed, in CJK characters in UTF-16, then relationships whose identifiers are as long as an XML name may be, in CJK characters in UTF-16, with what is left of both budgets (the most memory that stays in memory per byte of metadata, since the models keep both several times), with a line break after every element, which the models keep as an item of their own, and the names and identifiers in the order that leaves the models' ordered maps least full (every sixth written after the five that follow it, so that each node of a map keeps 5 of its 11 entries when it splits, the fewest a split can leave): 127 MiB; other splits of the two budgets, shorter part names and identifiers, and long targets took less. The worst with the core properties part as the last part is the same content types stream, then the core properties part with what is left, one property whose text is a single long CJK run in UTF-16 with a character reference in it, so that bayan-xml copies the run to resolve the reference while the model builds a copy of its own: 115 MiB with the core properties read. (While bayan-opc parsed each metadata part into a tree, every node of which took a few hundred bytes, the worst metadata was a relationships part full of empty elements from another namespace, which took 149 MiB, and the worst with the core properties part as the last part was a core properties part full of them, which took 144 MiB; they take 98 MiB and 92 MiB now.) With the default limits, opening a package and reading its core properties therefore take at most about 256 MiB together on top of the package's own bytes, whatever it contains: the two worst cases add up to 200 MiB, and the rest is a margin for other allocators and runs. Packages that combine the worst cases needed up to 185 MiB; each figure varies by less than 1 MiB from one run to the next. Opening a package reads no other part.
//!
//! One command measures these figures again, on 64-bit Linux: `cargo test -p bayan-opc --release --test memory_bound -- --ignored --nocapture` (`tests/memory_bound.rs`, [bayan-core#29]). It builds the worst cases above, the packages that combine them and the worst cases of the time when each metadata part was parsed into a tree, opens each in processes of its own, in the allocator's main arena and in an arena of its own, prints the table of figures, and fails when a figure exceeds the one given here by more than 2 MiB, when the two worst cases add up to more than the bound, or when a package that combines them needs more than their sum. Run it after every change to the XML reading of the metadata parts, to what the models or the list of entries keep, or to the limits that bound them, and in every monthly dependency session, whatever it updates; if a figure changes for a reason that is understood, update it here and in the test together.
//!
//! ## What is refused
//!
//! Besides malformed structure, the reader refuses, each with its own error ([`ZipError`], [`PackageError`]): encrypted entries; compression methods other than stored and DEFLATE; symbolic links and other special files; entry names that are absolute, carry a drive letter, contain a backslash, a control character or a `.`, `..` or empty segment, or have characters beyond ASCII without the flag that marks them as UTF-8; entries that carry an Info-ZIP Unicode Path extra field, in either header, a second name that other tools read instead of the name field; duplicate names, including names that are equivalent under the package's rules (ASCII letters compared without case, and every character beyond ASCII equal to its percent-encoding: `%C3%A9` to `é`, and `%EE%80%80` to U+E000, which part names may hold only encoded); entries whose data overlaps another's (several names for one compressed stream, a classic zip bomb); local headers that disagree with the central directory; ambiguous ends of the archive, where an end-of-central-directory signature follows the start of the record whose comment ends the input (inside its comment, where readers that take the last signature they find, such as Python's zipfile and Go's archive/zip, would read another record with another central directory, or as a second record that also ends the input); split archives; part names derivable from one another; interleaved parts; document type declarations and entities other than the predefined ones in metadata XML (so entity expansion is impossible); part names and extensions in the content types stream that are longer than an entry name may be, and relationship identifiers longer than an XML name; and `xml:base` in relationships parts. External relationship targets are recorded as written and never fetched ([ADR-0023]).
//!
//! ## XML
//!
//! The three metadata parts are read with bayan-xml ([CORE-006]), the engine's XML layer, the same reader as every other part of a document: event by event, so that no part is ever held as a tree. bayan-xml decodes UTF-8 and UTF-16, refuses document type declarations and with them every entity but the five predefined ones, checks well-formedness and namespaces, and applies [`Limits::max_xml_depth`], [`Limits::max_xml_attributes`] and [`Limits::max_xml_name_length`]; bayan-opc counts every part's nodes against [`Limits::max_xml_nodes`] as it always has, and checks the rules of each part in the order it always has, after the part has been found to be acceptable XML. Writing is bayan-opc's own: an unchanged part is written back byte for byte, and a changed one is rewritten only where it changed, both in the part's own encoding, UTF-16 included (bayan-xml's writer writes UTF-8 only).
//!
//! ## Layer
//!
//! bayan-opc belongs to the **Foundation** layer.
//!
//! bayan-core's crates are arranged in layers, from lowest to highest: Foundation → Model and formats → Text → Layout → Output → Interaction → Engine → Bindings and tools. **A crate may depend only on crates in its own layer or below; lower layers never know about higher ones.** This keeps the engine testable and lets the server reuse the lower crates it needs without the layout engine ([architecture §4][architecture]). bayan-opc may therefore depend only on other Foundation crates and on external libraries.
//!
//! [CORE-005]: https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-005-bayan-opc.md
//! [CORE-006]: https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-006-bayan-xml.md
//! [bayan-core#29]: https://github.com/BayanDocs/bayan-core/issues/29
//! [architecture]: https://github.com/BayanDocs/docs/blob/HEAD/plan/03-architecture.md#4-inside-bayan-core
//! [threat model]: https://github.com/BayanDocs/docs/blob/HEAD/specs/threat-model.md
//! [ADR-0004]: https://github.com/BayanDocs/docs/blob/HEAD/adr/0004-fidelity-contract-and-determinism.md
//! [ADR-0006]: https://github.com/BayanDocs/docs/blob/HEAD/adr/0006-rust-core-and-memory-safety.md
//! [ADR-0018]: https://github.com/BayanDocs/docs/blob/HEAD/adr/0018-file-formats-and-priorities.md
//! [ADR-0023]: https://github.com/BayanDocs/docs/blob/HEAD/adr/0023-automation-macros-active-content.md

#![forbid(unsafe_code)]

pub mod compound_file;
pub mod content_types;
pub mod core_properties;
mod error;
mod ignore_case;
mod limits;
mod metadata_xml;
mod package;
pub mod part_name;
mod percent;
pub mod relationships;
pub mod zip;

pub use compound_file::{CompoundEntry, CompoundEntryKind, CompoundFile};
pub use content_types::ContentTypes;
pub use core_properties::CoreProperties;
pub use error::{
    CompoundFileError, ContentTypesError, CorePropertiesError, Error, LimitError, PackageError,
    PartNameError, RelationshipsError, TargetError, XmlError, XmlErrorKind, ZipError,
};
pub use limits::Limits;
pub use package::{Package, PackageWriter};
pub use part_name::{PartName, RelationshipSource};
pub use relationships::{Relationship, Relationships, Target, TargetMode};
