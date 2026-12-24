//! # bayan-lab
//!
//! The Fidelity Lab's corpus tooling (work package [LAB-001]): the corpus manifest, content-addressed storage, verification, and feature tagging of `.docx` documents.
//!
//! Every fidelity number the lab produces depends on the corpus it was measured on ([Fidelity Lab specification][spec] §3). This crate keeps that corpus honest:
//!
//! - [`manifest`]: the corpus manifest, a JSON file committed to Git that identifies every document by its SHA-256 and records its provenance, license, tier and detected features. The documents themselves live outside Git. [`schema`] generates the manifest's JSON Schema from the same Rust types.
//! - [`store`]: content-addressed storage for the documents (`objects/ab/cdef….docx`) and for the license texts of their sources, with a local-directory backend and an S3-compatible backend behind one interface.
//! - [`scan`]: a hardened scanner that opens a package with bayan-opc and reads its parts with bayan-xml, the engine's own readers, within limits, and tags the document with the features it uses, by the names of the [coverage matrix][matrix].
//! - [`exclusions`]: lists of documents a curator reviewed and kept out of a corpus, by SHA-256, each with its reason.
//! - [`stats`]: frequencies by feature, font, script, language and compatibility mode, as text, Markdown or JSON.
//! - [`vet`]: the document safety check of LAB-002, which decides which documents Microsoft Word may open on the Fidelity Lab's reference machine, and writes the approved list and the rejection report.
//! - [`cli`]: the `bayan-lab corpus …` commands that tie them together.
//!
//! **Status:** LAB-001; since CORE-011 the scanner reads packages with bayan-opc and XML with bayan-xml instead of readers of its own, and is fuzzed (`lab_scan` in `fuzz/`).
//!
//! ## Rules this crate keeps
//!
//! - **Hostile input:** every document is treated as hostile. The scanner enforces limits on sizes, counts, depth and names, refuses document type declarations, never follows external references, and never runs anything a document contains ([`scan::Limits`]).
//! - **Privacy:** the tool records what it derives from a document, not the document's text: feature names, compatibility options from the standard's list, language tags of the simple shape (`en-US`; tags with private-use or other extra parts are refused) and character counts per script. Two kinds of names come from the document itself and can carry any short text its author chose: font names (at most 64 characters each and 200 per document) and the name of the program that saved it (at most 128 bytes, without a GUID). Control and invisible characters are refused in all of them, and since a rare name can identify a document, reports are made for public manifests only until LAB-101 folds rare names. Messages name documents by their SHA-256 and by the provenance path the operator chose to record (never for private documents, whose part names are left out too) (LAB-001, T2 corpus rules).
//! - **Determinism:** the same documents always give the same manifest, byte for byte, on every platform: ordered maps only, integer arithmetic only, no clock, no locale.
//!
//! ## Layer
//!
//! bayan-lab belongs to the **Bindings and tools** layer.
//!
//! bayan-core's crates are arranged in layers, from lowest to highest: Foundation → Model and formats → Text → Layout → Output → Interaction → Engine → Bindings and tools. **A crate may depend only on crates in its own layer or below; lower layers never know about higher ones.** This keeps the engine testable and lets the server reuse the lower crates it needs without the layout engine ([architecture §4][architecture]). bayan-lab may therefore depend on crates of every layer and on external libraries, and no crate under `crates/` may depend on it.
//!
//! [LAB-001]: https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/LAB-001-corpus-infrastructure.md
//! [spec]: https://github.com/BayanDocs/docs/blob/HEAD/specs/fidelity-lab.md
//! [matrix]: https://github.com/BayanDocs/docs/blob/HEAD/specs/coverage-matrix.md
//! [architecture]: https://github.com/BayanDocs/docs/blob/HEAD/plan/03-architecture.md#4-inside-bayan-core

#![forbid(unsafe_code)]

pub mod cli;
pub mod exclusions;
pub mod fidelity;
pub mod hash;
pub mod manifest;
pub mod scan;
pub mod schema;
pub mod stats;
pub mod store;
pub mod vet;
