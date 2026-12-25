# bayan-core

The engine of [BayanDocs](https://github.com/BayanDocs/docs): a free, open-source word processor built to match Microsoft Word's document fidelity, with identical layout on every platform, local-first editing, and zero-knowledge end-to-end-encrypted collaboration.

bayan-core contains everything that understands documents: the document model, `.docx` (and later RTF, DOC, ODT) import and export, text shaping, layout, rendering, PDF output, editing logic, proofing, collaboration data structures (CRDT) and end-to-end encryption (MLS). It is written in Rust and compiles to native libraries for the [desktop app](https://github.com/BayanDocs/bayan-desktop) and to WebAssembly for the [web app](https://github.com/BayanDocs/bayan-web). It also hosts the Fidelity Lab, which measures BayanDocs against Microsoft Word.

> **Status: Phase 0 (Foundations).** The Cargo workspace, the crate skeletons and the verification gate, `cargo xtask verify`, are in place ([CORE-001](https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-001-workspace-and-gate.md)). bayan-units, the integer layout units, rounding, geometry and deterministic math, is implemented ([CORE-002](https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-002-bayan-units.md)). The engine skeleton speaks engine protocol v1 around a mock document, through a C SDK for the desktop app and a WebAssembly package with a Web Worker host for the web app, which both ship the protocol's conformance vectors ([CORE-007](https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-007-engine-skeleton.md), [CORE-013](https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-013-protocol-v1-session-keys-and-vectors.md); see "Engine artifacts" in [AGENTS.md](AGENTS.md)). bayan-opc, the hardened package layer that reads and writes the ZIP container, part names, content types and relationships of every `.docx` and gives read-only access to OLE compound files, is implemented, with fuzz targets in `fuzz/` ([CORE-005](https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-005-bayan-opc.md)). bayan-xml, the XML layer under every part, which reads XML strictly, applies Markup Compatibility, keeps what it does not understand for lossless round trips and writes XML deterministically, is implemented, with fuzz targets ([CORE-006](https://github.com/BayanDocs/docs/blob/HEAD/workpackages/phase-0/CORE-006-bayan-xml.md)). The other crates are still empty and are filled in by the next work packages.

## Where things are decided

- Master plan: [docs/plan](https://github.com/BayanDocs/docs/tree/HEAD/plan)
- Architecture of this repository: [docs/plan/03-architecture.md §4](https://github.com/BayanDocs/docs/blob/HEAD/plan/03-architecture.md#4-inside-bayan-core)
- Decisions: [docs/adr](https://github.com/BayanDocs/docs/tree/HEAD/adr)
- Specifications: [document model](https://github.com/BayanDocs/docs/blob/HEAD/specs/document-model.md), [engine protocol](https://github.com/BayanDocs/docs/blob/HEAD/specs/engine-protocol.md), [Fidelity Lab](https://github.com/BayanDocs/docs/blob/HEAD/specs/fidelity-lab.md)
- Work packages: [docs/workpackages](https://github.com/BayanDocs/docs/tree/HEAD/workpackages)

Contributors and agents: start with [AGENTS.md](AGENTS.md). The developer guide's page [Developing bayan-core](https://github.com/BayanDocs/docs/blob/HEAD/developer/bayan-core.md) shows how to set up a development machine and run the verification gate, and how this repository fits with the others.

## License

Licensed under the GNU General Public License v3.0 or later ([LICENSE](LICENSE)) with the [BayanDocs App Store Permission](LICENSES/LicenseRef-BayanDocs-App-Store-Permission.txt), an additional permission under GPLv3 section 7 that allows distribution through app stores as long as the source code stays freely available to everyone. SPDX: `GPL-3.0-or-later WITH LicenseRef-BayanDocs-App-Store-Permission`. Exception: the protocol definitions crate `crates/bayan-protocol/` is licensed Apache-2.0, so anyone can build clients and integrations under any license. [REUSE.toml](REUSE.toml) records which license applies to which files, and [LICENSES/](LICENSES) holds the full texts. See the [licensing FAQ](https://github.com/BayanDocs/docs/blob/HEAD/LICENSING.md) and [ADR-0003](https://github.com/BayanDocs/docs/blob/HEAD/adr/0003-licensing-and-contribution-model.md).

This line is a test of CORE-015 (acceptance criterion AC-3), which changes only a file outside the fuzzed paths; it is never to be merged.
