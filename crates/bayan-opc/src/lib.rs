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
//! The metadata parts are different: what they hold stays in memory. They are read with bayan-xml's streaming reader, which holds no tree and frees everything it held once a part has been read (see "XML" below); but their models keep what they read, and the decoded text of the content types stream and of every relationships part stays in memory too, so that an unchanged part can be written back exactly. A character that takes two bytes in UTF-16 takes three in memory. Beside that text, every name, identifier and other value is kept once ([bayan-core#28]): an entry's name stays in the package's own bytes, and a part, its relationships and the index that finds it by its name share one copy of the name. While a part is read, a value can be in memory up to four times. Most values are there twice at most, in the part's decoded text and in the model, and a value that bayan-xml cannot take from the text as it stands, because it holds a character reference or, in an attribute, a line break or a tab, is there a third time, in the copy that bayan-xml makes of it. The name of a namespace that bayan-xml has to copy is there four times when its element begins: in the text, in the event that reports the element, and twice in bayan-xml's table of the part's namespaces, which keeps both copies until the part has been read.
//!
//! What bounds the memory is therefore [`Limits::max_xml_nodes`], which bounds how many entries and relationships the models keep and how many namespaces a part can declare, and [`Limits::max_metadata_total_size`], which bounds the text they are read from, together with [`Limits::max_entries`] and [`Limits::max_name_length`] for the parts and their names. All of a package's metadata shares the two budgets, the core properties included, which [`Package::core_properties`] reads after opening within what opening left. The memory adds up across a package: the parts and the models of the content types stream and of every relationships part stay in memory while the next part is read, and the part being read comes on top of them.
//!
//! With the default limits, opening a package and reading its core properties take at most about 160 MiB together on top of the package's own bytes, whatever it contains. This bound is the sum of two worst cases that separate limits govern, 137 MiB, and a reserve for other allocators and runs, and for packages heavier than the heaviest that searches have found so far. Each worst case was measured on its own on 64-bit Linux, in a release build, as the peak that opening the package, and reading its core properties, adds to the process's resident memory, the larger of the peaks on the main thread and on a thread of its own (the memory allocator gives such a thread an arena of its own, where the peak can differ); a figure varies by less than 1 MiB from one run to the next. The reserve also has to cover WebAssembly, where the heaviest package found needs 129 MiB, and nothing in this repository measures that yet. Whatever metadata the entries carry only takes away from what the other parts can use, so packages that combine the two worst cases need less than their sum: up to 128 MiB. Opening a package reads no other part. The two worst cases are:
//!
//! - **The worst list of entries, 20 MiB,** fills the entry limit with relationships parts whose source parts do not exist. Their names are as long as the limit allows, and each has one relationship whose identifier, type and target have one character, because even the smallest relationship takes several pieces of memory in its part's model.
//! - **The worst metadata, 117 MiB,** takes far more memory than it ever holds at one time: when it takes the most, more than a third of that memory has been freed already and cannot be used again. It spends the nodes on a relationships part that declares 243,000 namespaces with different names of four characters, each with a line break, so that bayan-xml has to copy it, and that has an ordinary relationship after every 500 of them. Once the part has been read, the copies are freed, but the relationships stay, and memory that is freed between small pieces that stay cannot be used again for a larger piece. So the long values that follow all take new memory. They take the bytes that the names leave: three values in CJK characters in UTF-16, each beginning with a character reference and each longer than the one before, the targets of two relationships and, in the part that is read last, the title in the core properties. An empty comment splits the title in two, so that the model has to move it to a larger place to add the second piece, and both places are in use for a moment.
//!
//! These are the packages that were measured, with what each took, in MiB. The first four are the two worst cases, the heaviest package that combines them, and the heaviest known without unusual namespace names. The next four were the worst cases before searches looked for memory that is freed but cannot be used again: they spend the nodes on a content types stream of overrides with short part names, written in the order that leaves the model's ordered map least full (a node of the map holds up to 11 entries, and when it is full, the order decides how many it keeps; here nearly every node keeps 5, the fewest it can), and the bytes on two long values, the target of a relationship and, in the part that is read last, the title in the core properties, or the target of the package's relationship to them, which [`Package::core_properties`] has to resolve. The next five have part names and relationship identifiers as long as the limits allow, the worst cases while the models kept several copies of each. The last four are the worst cases of the time when each metadata part was parsed into a tree:
//!
//! | Package | MiB |
//! |---|---:|
//! | entries with one relationship each | 20 |
//! | namespace names and long values, core properties last | 117 |
//! | entries + namespace names and long values, core properties last | 128 |
//! | entries + short overrides and growing values, core properties last | 106 |
//! | short overrides and long values, core properties last | 78 |
//! | short overrides and long values, long core target last | 78 |
//! | entries + short overrides and long values, core properties last | 90 |
//! | entries + short overrides and long values, long core target last | 90 |
//! | entries with empty relationships parts | 14 |
//! | longest names and identifiers | 53 |
//! | longest names, core properties last | 68 |
//! | entries + longest names and identifiers | 63 |
//! | entries + longest names, core properties last | 78 |
//! | tree's metadata | 50 |
//! | tree's core properties | 49 |
//! | entries + tree's metadata | 59 |
//! | entries + tree's core properties | 54 |
//!
//! One command measures these figures again, on 64-bit Linux: `cargo test -p bayan-opc --release --test memory_bound -- --ignored --nocapture` (`tests/memory_bound.rs`, [bayan-core#29]). It builds the packages of the table, opens each in processes of its own, in the allocator's main arena and in an arena of its own, prints the table of figures, and fails when a figure exceeds the one given here by more than 2 MiB, when the two worst cases add up to more than the bound, or when a package that combines them needs more than their sum. Run it after every change to the XML reading of the metadata parts, to what the models or the list of entries keep, or to the limits that bound them, and in every monthly dependency session, whatever it updates; if a figure changes for a reason that is understood, update it here and in the test together.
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
//! [bayan-core#28]: https://github.com/BayanDocs/bayan-core/issues/28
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
