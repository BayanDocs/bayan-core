//! `cargo xtask verify`: the verification gate of bayan-core.
//!
//! The gate runs the same steps, in the same order, on a developer's machine and in CI on Linux, Windows and macOS. It stops at the first failing step. Each command is printed before it runs, so a failing step can be re-run by itself.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant, SystemTime};

use crate::dep_info::{self, DataFiles};
use crate::layers::{self, Layer};
use crate::lint_audit::{self, Guarded};
use crate::outside_world::{self, Approved, Exemption, Uses};
use crate::policy::Package;
use crate::process::{self, cargo};
use crate::sources::{self, Condition};
use crate::{canary, flags, policy};

/// The cargo-deny version the gate uses. CI installs exactly this version, checked against SHA-256 checksums in `.github/workflows/verify.yml`; change both together, in the monthly dependency session.
pub const CARGO_DENY_VERSION: &str = "0.22.3";

/// The WebAssembly target of the web app's engine (ADR-0014).
const WASM_TARGET: &str = "wasm32-unknown-unknown";

/// The WebAssembly target the tests run on. The engine's own target, wasm32-unknown-unknown, offers no standard way to run Rust's test harness, so the tests are built for WASI (wasm32-wasip1) and run in Node.js, as ADR-0025 §1 foresees for the determinism checks. Both targets compile the code to the same WebAssembly instructions with the same arithmetic; WASI adds only the operating-system interface the test harness needs to print its results and report how it ended. `rust-toolchain.toml` lists the target, so rustup installs it.
const WASM_TEST_TARGET: &str = "wasm32-wasip1";

/// The Node.js version that runs the tests in WebAssembly. CI installs exactly this version, checked against SHA-256 checksums, in `.github/workflows/verify.yml`, and `scripts/dev-setup.sh` installs it for developers; the Node.js driver in `.github/workflows/artifacts.yml` and the text pipeline spike's runners in `.github/workflows/text-pipeline.yml` use it too, and a test keeps all five equal. It is also the version of bayan-web's `.nvmrc`, bayan-server's `scripts/dev-setup.sh` and the BayanDocs cloud environment (the docs repository's `scripts/cloud-environment-setup.sh`), which change in the same dependency round. Change all five together, in the monthly dependency session.
pub const NODE_VERSION: &str = "24.24.0";

/// Crates that run natively only and are therefore not built for WebAssembly, with the reason. Every other workspace member must build for WebAssembly, so a new crate is covered without anyone having to remember it.
pub const NATIVE_ONLY: [(&str, &str); 4] = [
    ("bayan-cli", "a command-line tool, run natively"),
    (
        "bayan-ffi",
        "the C interface for the desktop app; the web app uses bayan-wasm",
    ),
    (
        "bayan-lab",
        "the Fidelity Lab's command-line tool, run natively on corpus files and storage",
    ),
    ("xtask", "this build automation"),
];

/// Workspace members that may have a build script, with the reason. A build script runs code during the build and can change how its crate is compiled (for example, setting `CLIPPY_CONF_DIR` through `cargo::rustc-env` would switch off the bans of the root `clippy.toml` for that crate), so the preflight rejects every build script that is not listed here (ADR-0017 asks to keep them to a minimum). Reviewers read every listed script, and a build script must never set Clippy or compiler variables. The unit that Cargo builds to run a build script, an executable, has no `.rmeta` file, so the Clippy step would fail on it until `dep_info::units` learns where its dependency file is (`dep_info.rs`).
pub const BUILD_SCRIPTS: [(&str, &str); 0] = [];

/// Workspace members that may be procedural-macro crates (`proc-macro = true` in `[lib]`), with the reason. A procedural macro runs code during the build and can produce any code, hidden conditions included, without that code appearing in a source file, so the source check cannot see what it writes; the preflight therefore rejects every procedural-macro crate of the workspace that is not listed here. Reviewers read every listed macro in full. Procedural macros from dependencies, such as serde's derive, are not affected. The unit that Cargo builds to run a procedural macro, a shared library, has no `.rmeta` file, so the Clippy step would fail on it until `dep_info::units` learns where its dependency file is (`dep_info.rs`).
pub const PROC_MACROS: [(&str, &str); 0] = [];

/// Files that workspace members read as data, with `include_str!` or `include_bytes!`, although the source check does not read them, with the members that read them and the reason. After each Clippy run, the Clippy step compares the files that the compiler read for every unit of a workspace member, as the dependency file it wrote for the unit lists them, with the files that the source check read (`dep_info.rs`). Any other file fails the step, unless it is one of Clippy's own two (the root clippy.toml and Cargo.toml, named as Clippy names them) or listed here for the unit's member. A dependency file does not say whether a file was read as data or compiled as code, so reviewers check that every file listed here is data, never Rust code. A file that a member it is listed for read in none of the runs, a file that the source check reads anyway, and a member that does not exist fail the step too, so the list cannot go stale.
pub const DATA_FILES: [DataFiles; 11] = [
    DataFiles {
        files: &[
            "crates/bayan-engine/protocol/conformance/a11y-limits.json",
            "crates/bayan-engine/protocol/conformance/conformance.schema.json",
            "crates/bayan-engine/protocol/conformance/keys.json",
            "crates/bayan-engine/protocol/conformance/text-input.json",
            "crates/bayan-engine/protocol/conformance/tile-grid.json",
        ],
        members: &["bayan-engine"],
        reason: "the conformance vectors of engine protocol §15 and their JSON Schema (CORE-013, CORE-014), test cases with their expected results that both shells read too, which bayan-engine's tests validate against the schema and check, every engine case against the code and every shell case against reference implementations of their own; compiled in, so that those tests read no files and also run in WebAssembly",
    },
    DataFiles {
        files: &["crates/bayan-engine/protocol/conformance/restart.json"],
        members: &["bayan-engine", "bayan-wasm"],
        reason: "the restart cases of the conformance vectors (engine protocol §15, CORE-013), which bayan-engine's tests check against the native binding and a reference shell, and bayan-wasm's tests against the web binding's restart allowance; compiled in, so that those tests read no files and also run in WebAssembly",
    },
    DataFiles {
        files: &[
            "crates/bayan-opc/tests/fixtures/python-docx/default.docx",
            "crates/bayan-opc/tests/fixtures/python-docx/doc-coreprops.docx",
            "crates/bayan-opc/tests/fixtures/python-docx/doc-word-default-blank.docx",
            "crates/bayan-opc/tests/fixtures/python-docx/hdr-header-footer.docx",
            "crates/bayan-opc/tests/fixtures/python-docx/par-hyperlinks.docx",
        ],
        members: &["bayan-opc", "bayan-xml"],
        reason: "real .docx files from python-docx's tests (MIT; their source and checksums are in the README.md next to them), compiled into bayan-opc's round-trip tests and bayan-xml's document tests, so that those tests read no files and also run in WebAssembly",
    },
    DataFiles {
        files: &[
            "crates/bayan-xml/tests/fixtures/strict-document.xml",
            "crates/bayan-xml/tests/fixtures/word-shapes.xml",
        ],
        members: &["bayan-xml"],
        reason: "synthetic document parts written for bayan-xml's tests, a document in the Strict conformance class and shapes in nested Markup Compatibility alternate content, compiled in like the .docx files",
    },
    DataFiles {
        files: &[
            "lab/bayan-lab-layout/tests/fixtures/chromium.pdf",
            "lab/bayan-lab-layout/tests/fixtures/chromium.words",
            "lab/bayan-lab-layout/tests/fixtures/libreoffice.pdf",
            "lab/bayan-lab-layout/tests/fixtures/libreoffice.words",
        ],
        members: &["bayan-lab-layout"],
        reason: "PDFs that LibreOffice and Chromium made from documents written for LAB-003's tests, with the word boxes that poppler's pdftotext found in them (how they were made is in the README.md next to them), compiled into the extractor's tests so that those tests read no files and also run in WebAssembly",
    },
    DataFiles {
        files: &[
            "lab/schema/samples/engine.json",
            "lab/schema/samples/pdf-chromium.json",
            "lab/schema/samples/pdf-libreoffice.json",
            "lab/schema/samples/word.json",
        ],
        members: &["bayan-lab-layout"],
        reason: "the sample layout JSON files of both sides of a comparison (two that the extractor wrote from the fixture PDFs, one of the engine and one of Word's object model, written by hand), which the schema tests validate and the extraction tests compare with (LAB-003 AC-3)",
    },
    DataFiles {
        files: &[
            "spikes/text-pipeline/fonts/NotoSansHebrew-Regular.ttf",
            "spikes/text-pipeline/fonts/NotoSansThai-Regular.ttf",
            "spikes/text-pipeline/fonts/manifest.txt",
        ],
        members: &["text-pipeline"],
        reason: "the CORE-003 spike's font manifest, compiled in so that every build checks fonts against the same pins, and the two committed fonts that its tests and the gate's determinism step lay out",
    },
    DataFiles {
        files: &["spikes/text-pipeline/results/expected.json"],
        members: &["text-pipeline"],
        reason: "the layout and raster hashes that the spike's determinism test, which the gate's determinism step runs, compares the probes with",
    },
    DataFiles {
        files: &[
            ".cargo/config.toml",
            "Cargo.toml",
            "clippy.toml",
            "crates/bayan-ffi/Cargo.toml",
            "crates/bayan-opc/Cargo.toml",
            "crates/bayan-wasm/Cargo.toml",
            "crates/bayan-xml/Cargo.toml",
            "deny.toml",
            "fuzz/deny.toml",
        ],
        members: &["xtask"],
        reason: "the configuration that the gate enforces, which xtask's tests check as it is committed: the compiler flags of .cargo/config.toml, the lint tables of the root manifest and their copies in the binding crates and the parser crates, the bans of clippy.toml, and the license policies of the two deny.toml files (Clippy's own reading of the root Cargo.toml and clippy.toml is allowed separately)",
    },
    DataFiles {
        files: &[
            ".github/workflows/artifacts.yml",
            ".github/workflows/fuzz.yml",
            ".github/workflows/text-pipeline.yml",
            ".github/workflows/verify.yml",
            "scripts/dev-setup.sh",
        ],
        members: &["xtask"],
        reason: "the workflows and the setup script, whose tool pins and order of steps xtask's tests compare with xtask's own",
    },
    DataFiles {
        files: &[
            "xtask/src/supply_chain/fixtures/crates.io/api/v1/crates/serde/1.0.228",
            "xtask/src/supply_chain/fixtures/index.crates.io/hy/pe/hyper",
            "xtask/src/supply_chain/fixtures/index.crates.io/se/rd/serde",
            "xtask/src/supply_chain/fixtures/index.crates.io/ze/ro/zerocopy",
        ],
        members: &["xtask"],
        reason: "recorded answers of crates.io that the tests of `cargo xtask check-lockfile-age` replay, so that they never use the network (see the README.md next to them)",
    },
];

/// Every workspace member in its layer, the lowest layer first (the architecture review of 2026-11-20, finding M16). A crate may depend only on crates of its own layer or of a layer before it: the engine's crates stand in the eight layers of architecture §4, from Foundation to Bindings and tools, and the Fidelity Lab, the spikes and the build tools stand above all of them, in that order, so that they may use every crate of the engine and no crate of the engine may depend on them (lab/README.md, spikes/README.md), the lab may not depend on a spike, which is an experiment that will be deleted, and nothing may depend on xtask or its lint canary. The preflight checks the members' normal and build dependencies against the table, before anything is built, and also that no member but bayan-crdt depends on Loro (ADR-0008 decision 1) and that no member whose license is not under the GPL, such as the Apache-2.0 protocol crate to come, depends on one whose license is (ADR-0003; `layers.rs`). A new member fails the preflight until it is given its layer here, the one that architecture §4 names for it, and the table cannot go stale: an entry that names no member, or names one twice, fails too. The layers that hold no crate yet are the architecture's, kept so that the order is the architecture's from the start.
pub const LAYERS: [Layer; 11] = [
    ("Foundation", &["bayan-opc", "bayan-units", "bayan-xml"]),
    ("Model and formats", &["bayan-crdt", "bayan-model"]),
    ("Text", &[]),
    ("Layout", &[]),
    ("Output", &[]),
    ("Interaction", &[]),
    ("Engine", &["bayan-engine"]),
    (
        "Bindings and tools",
        &["bayan-cli", "bayan-ffi", "bayan-wasm"],
    ),
    (
        "Fidelity Lab",
        &["bayan-lab", "bayan-lab-compare", "bayan-lab-layout"],
    ),
    ("Spikes", &["crdt-model", "crdt-workload", "text-pipeline"]),
    ("Build tools", &["lint-canary", "xtask"]),
];

/// Workspace members whose code that ships may reach the outside world, each with what it may use and the reason: whole modules of Rust's standard library that exist for the outside world, or exactly some items of them. The engine never touches the outside world itself (ADR-0012 §5). After its runs, the Clippy step checks that the code that ships of every other member names none of `std::env`, `std::fs`, `std::net`, `std::process` and `std::time` and uses none of the items of `ITEMS` in `outside_world.rs`, through which std reaches the outside world outside those modules (the file-system methods of `std::path::Path`, `RandomState`, threads without a stack size, sleeping and timeouts, backtraces, `available_parallelism`, the operating system's errors of `std::io::Error` and the standard streams), except the uses of an item in a file that [`APPROVED_ITEMS`] approves, counted; this includes the strings of attributes. It reads every line of the Rust files that the compiler compiled into each member's units that are not tests, as their dependency files list them, so tests may use these modules and items in integration tests and in modules declared with `#[cfg(test)] mod name;`, never in a test module written in place (`outside_world.rs`). xtask reads the source text itself, so no attribute can switch the check off. An entry that lists whole modules is a tool that reaches the outside world anyway: its code is not checked for `ITEMS`, and with `std::env` its units that ship may read any environment variable while they are compiled, where the Clippy step allows the others only Cargo's `CARGO_PKG_*` and Clippy's own (`dep_info.rs`). An entry that lists items allows exactly those, named right after their module, and none of `ITEMS`. It covers the standard library in the workspace's own code, as far as its model of the source text reaches: its rules cover the forms of naming these modules and items found so far, and `outside_world.rs` lists what it does not see, such as a dependency's re-export of std. A member that the list does not name may not depend on one that it names, except for its tests, and the list cannot go stale: an entry for a member that does not exist, or a module or item that the member's code that ships no longer uses, fails too.
pub const OUTSIDE_WORLD: [Exemption; 7] = [
    Exemption {
        member: "bayan-cli",
        uses: Uses::Modules(&["std::env", "std::process"]),
        reason: "the command-line tool, which developers run and the shells never do, reads its command line (`std::env::args`) and reports how it ended through its exit status (`std::process::ExitCode`); listed with whole modules, as a tool that reaches the outside world anyway, so that what else it uses of the outside world, such as `std::io::stdout` for its output, needs no list of its own",
    },
    Exemption {
        member: "bayan-ffi",
        uses: Uses::Items(&["std::process::abort", "std::time::Instant"]),
        reason: "the C interface is the desktop host's side of the boundary: it stamps every message and tile request with the milliseconds since the engine was created (`std::time::Instant`), the clock of recordings that the host provides (engine protocol §10), as bayan-wasm takes it from the worker host, and it stops the process (`std::process::abort`) when the shell's callback unwinds, which the C interface forbids and nothing could recover from; listed with exactly these two items, not their modules, because it ships in the desktop app, so that the rest of them (other processes through `std::process::Command`, the wall clock through `std::time::SystemTime`) and every item of ITEMS stay out of it",
    },
    Exemption {
        member: "bayan-lab",
        uses: Uses::Modules(&["std::env", "std::fs", "std::process", "std::time"]),
        reason: "the Fidelity Lab's command-line tool, which works on corpus files and their storage on a developer's machine or in CI: it reads its command line, settings and credentials (`std::env`), reads and writes files (`std::fs`), runs curl for its S3 and HTTPS stores (`std::process`) and waits between retries (`std::time`); listed with whole modules, as a tool that reaches the outside world anyway, so that what else it uses of the outside world, such as `Path::exists` and the standard streams, needs no list of its own",
    },
    Exemption {
        member: "crdt-model",
        uses: Uses::Modules(&["std::env", "std::fs", "std::process", "std::time"]),
        reason: "the CORE-004 spike's command-line tool, which never ships: it reads its command line (`std::env`), times its benchmarks and runs (`std::time`), writes its results and fuzzing corpora (`std::fs`) and runs its fuzzer in child processes that it restarts after an abort (`std::process`); listed with whole modules, as a spike, so that what else it uses of the outside world, such as its scoped threads and their stack size, needs no list of its own",
    },
    Exemption {
        member: "crdt-workload",
        uses: Uses::Modules(&["std::fs", "std::time"]),
        reason: "the workloads and measurements that the CORE-004 spikes shared, which never ship: they measure durations (`std::time`) and read the process's memory use from /proc/self/status on Linux (`std::fs`); listed with whole modules, as a spike",
    },
    Exemption {
        member: "text-pipeline",
        uses: Uses::Modules(&["std::env", "std::fs", "std::process", "std::time"]),
        reason: "the CORE-003 spike's native runner, which never ships: it reads its command line (`std::env`), reads fonts and writes results (`std::fs`), times the work with the host's clock, as its JavaScript runners do with `performance.now()` (`std::time`), and reports how it ended through its exit status (`std::process`); listed with whole modules, as a spike, so that what else it uses of the outside world, such as its printed results, needs no list of its own",
    },
    Exemption {
        member: "xtask",
        uses: Uses::Modules(&["std::env", "std::fs", "std::process", "std::time"]),
        reason: "this build automation: it runs Cargo, Git, curl and the gate's other tools (`std::process`), reads and writes the workspace's files (`std::fs`), reads its command line and the variables it checks, such as the compiler flags and `GITHUB_BASE_REF` (`std::env`), and times the gate's steps and its requests to crates.io (`std::time`); listed with whole modules, as a tool that reaches the outside world on purpose, so that what else it uses of the outside world, such as `Path::exists` and the standard streams, needs no list of its own",
    },
];

/// Uses of the items of `ITEMS` in `outside_world.rs` that one file of a member's code that ships may make, because they cannot reach the outside world, each entry with the item, the exact number of uses that the file makes of it, and the reason. The Clippy step accepts an item of `ITEMS` in the code that ships of a member that [`OUTSIDE_WORLD`] does not list with whole modules only in a file that this list approves it for, and only as many times as the entry says, where every identifier in the file equal to the item's own name (`Builder`) counts as one use, whatever path, `use` declaration, group or glob brings the item in, the `use` declaration itself included (`thread.rs` writes `Builder` once): one more use fails until the entry is reviewed again. A member listed with whole modules is not checked for `ITEMS` at all, so it cannot appear here. Within its counted uses, an approval relies on review: the check cannot tell what a use does, such as a loop or a closure around the one approved call, so reviewers read the whole approved file whenever it changes, and check each use in full, together with its reason. The list cannot go stale: an entry for a member that does not exist, an item that `ITEMS` does not list, and an entry that approves more uses than the file makes fail.
pub const APPROVED_ITEMS: [Approved; 1] = [Approved {
    member: "bayan-engine",
    file: "crates/bayan-engine/src/thread.rs",
    item: "std::thread::Builder",
    uses: 1,
    reason: "the engine's own thread for native hosts (`EngineThread::spawn`), the only thread the engine starts, whose builder always sets the stack size to `ENGINE_THREAD_STACK_BYTES` (2 MiB), so that `RUST_MIN_STACK` does not decide how deeply an input may nest (FU-4); the test `the_environment_does_not_choose_the_engine_thread_s_stack` checks that the environment does not change it",
}];

/// The conditions that code may use in `cfg(…)`, `cfg!(…)` and the first argument of `cfg_attr(…)`, combined with `all`, `any`, `not`, `true` and `false`, each with the reason it is approved. The Clippy step compiles the code under every combination of their values ([`CLIPPY_RUNS`]), so no code can choose a configuration that Clippy does not check (ADR-0005 §4 and §5, ADR-0025); the preflight rejects every other condition (`sources.rs`). A condition is added only in a reviewed pull request, together with the Clippy runs that check the code with it both on and off: the test `the_clippy_runs_check_every_combination_of_the_approved_conditions` fails otherwise.
pub const APPROVED_CONDITIONS: [Condition; 3] = [
    Condition {
        name: "test",
        value: None,
        reason: "unit tests and the code only they use; every Clippy run compiles each crate both with and without it (`--all-targets`)",
    },
    Condition {
        name: "debug_assertions",
        value: None,
        reason: "checks that only debug builds make, such as checked arithmetic in bayan-units (ADR-0005 §6, CORE-002); on in the dev profile, off in the release profile",
    },
    Condition {
        name: "target_arch",
        value: Some("wasm32"),
        reason: "code for the web app's WebAssembly engine only (ADR-0014), such as the binding in bayan-wasm (CORE-007) and tests that run in WebAssembly (CORE-002); on in the wasm32 runs, off in the host runs",
    },
];

/// The lint canary's switch, `bayan_lint_canary = "<case>"`, which only the canary's own crate ([`CANARY_PACKAGE`]) may use, with any value. No Clippy run sets it: the guardrails step compiles each case on its own (`canary.rs`).
pub const CANARY_SWITCH: &str = "bayan_lint_canary";

/// The crate that may use the lint canary's switch.
pub const CANARY_PACKAGE: &str = "lint-canary";

/// One run of Clippy in the Clippy step.
pub struct ClippyRun {
    /// The platform: `None` for the host that the gate runs on, otherwise a target such as `wasm32-unknown-unknown`.
    pub target: Option<&'static str>,
    /// Whether it uses the release profile instead of the dev profile.
    pub release: bool,
}

/// The runs of the Clippy step: the host and WebAssembly, each in the dev and the release profile, all with `--all-targets --all-features --locked -- -D warnings`. Together they compile the code under every combination of the [`APPROVED_CONDITIONS`]: `--all-targets` compiles each crate with and without `test`, the dev profile switches `debug_assertions` on and the release profile off, and only the WebAssembly runs have `target_arch = "wasm32"`. The WebAssembly runs leave out the `NATIVE_ONLY` crates, as the wasm32 step does, and like the other runs they read the compiler flags of `.cargo/config.toml` (the wasm32 step sets `RUSTFLAGS` instead).
pub const CLIPPY_RUNS: [ClippyRun; 4] = [
    ClippyRun {
        target: None,
        release: false,
    },
    ClippyRun {
        target: None,
        release: true,
    },
    ClippyRun {
        target: Some(WASM_TARGET),
        release: false,
    },
    ClippyRun {
        target: Some(WASM_TARGET),
        release: true,
    },
];

/// A check that plugs into one of the hook steps.
type Check = (&'static str, fn(&Path) -> Result<(), String>);

/// The supply-chain checks of ADR-0017 that Cargo and cargo-deny do not make (work package X-003, `supply_chain/`), also available as `cargo xtask` commands: every dependency is pinned exactly, and every package version that the change adds to a `Cargo.lock` is at least 24 hours old. Both read every Cargo workspace of the repository: the main one, and every folder below it where Git tracks a `Cargo.lock`, today the fuzz workspace (`fuzz/`, bayan-core#22), which may depend by path on members of the main workspace. The second compares each `Cargo.lock` with its own version at the merge base of the branch the change goes into (`origin/<GITHUB_BASE_REF>` in a pull request on GitHub Actions, otherwise `origin/main`), so it needs the full Git history; it uses the network only when a `Cargo.lock` changed.
const SUPPLY_CHAIN_CHECKS: &[Check] = &[
    (
        "check-exact-pins: every dependency of every workspace (the main one and fuzz/) is pinned exactly (ADR-0017 rule 5)",
        exact_pins,
    ),
    (
        "check-lockfile-age: Cargo builds exactly what each Cargo.lock lists (the main workspace's and fuzz/Cargo.lock), and every package version added to one was published at least 24 hours before it was added (ADR-0017 rule 4), with the checksum crates.io published",
        lockfile_age,
    ),
];

/// Hook for determinism checks (ADR-0004, ADR-0025 §1): checks that the same input produces identical layout and pixel hashes on every platform plug in here, from CORE-002 and CORE-003 onward.
const DETERMINISM_CHECKS: &[Check] = &[
    (
        "bayan-units: the fixed test vector of the deterministic math (CORE-002) gives the committed fingerprints on the host and in WebAssembly",
        math_fingerprints,
    ),
    (
        "text-pipeline spike: the probes whose fonts are committed (CORE-003) give the expected layout and reference raster hashes on the host and in WebAssembly",
        text_pipeline_hashes,
    ),
];

/// What the steps work with: the workspace root, and what the preflight found there.
struct Gate {
    /// The root of the workspace.
    root: PathBuf,
    /// The workspace members and their targets, from `cargo metadata`.
    packages: Vec<Package>,
    /// Every Rust file that the source check read (`sources.rs`), which the Clippy step compares with the files that the compiler read (`dep_info.rs`).
    sources: BTreeSet<PathBuf>,
    /// The lints that the lint audit force-warns (`lint_audit/`).
    guarded: Guarded,
}

/// One step of the gate.
pub struct Step {
    /// A short, stable name.
    pub name: &'static str,
    /// What the step checks.
    pub title: &'static str,
    run: fn(&Gate) -> Result<(), String>,
}

/// The steps, in order. The supply-chain checks come first, so that no code of a dependency they reject is compiled or run (build scripts, procedural macros, tests) before they fail; they build nothing themselves. The next six are the ones work package CORE-001 lists, in its order.
pub const STEPS: [Step; 9] = [
    Step {
        name: "supply-chain",
        title: "Supply-chain checks (exact pins, what Cargo builds, age and checksum of new package versions)",
        run: supply_chain,
    },
    Step {
        name: "fmt",
        title: "Formatting (rustfmt)",
        run: fmt,
    },
    Step {
        name: "clippy",
        title: "Lints (Clippy for the host and WebAssembly, each in the dev and the release profile; warnings are errors)",
        run: clippy_step,
    },
    Step {
        name: "test",
        title: "Tests (on the host, then in WebAssembly with Node.js)",
        run: test,
    },
    Step {
        name: "wasm32",
        title: "WebAssembly build",
        run: wasm32,
    },
    Step {
        name: "doc",
        title: "Documentation (warnings are errors)",
        run: doc,
    },
    Step {
        name: "deny",
        title: "Dependency policy (cargo-deny: advisories, licenses, bans, sources)",
        run: deny,
    },
    Step {
        name: "guardrails",
        title: "Guardrails: lint configuration and lint canaries",
        run: guardrails,
    },
    Step {
        name: "determinism",
        title: "Determinism checks (ADR-0025)",
        run: determinism,
    },
];

/// Runs the whole gate.
pub fn run() -> ExitCode {
    let root = crate::workspace_root();
    let started = Instant::now();
    println!("cargo xtask verify: the bayan-core verification gate");
    let gate = match preflight(&root) {
        Ok(gate) => gate,
        Err(problem) => return fail("preflight", &problem),
    };
    for (index, step) in STEPS.iter().enumerate() {
        let heading = format!(
            "[{}/{}] {}: {}",
            index + 1,
            STEPS.len(),
            step.name,
            step.title
        );
        group_start(&heading);
        let step_started = Instant::now();
        let result = (step.run)(&gate);
        group_end();
        match result {
            Ok(()) => println!("    ok ({})", duration(step_started.elapsed())),
            Err(problem) => return fail(&heading, &problem),
        }
    }
    println!(
        "\ncargo xtask verify: all {} steps passed in {}",
        STEPS.len(),
        duration(started.elapsed())
    );
    ExitCode::SUCCESS
}

/// Checks that the gate runs with the pinned tools, with the root Clippy configuration only, with no compiler flag that lowers lint levels and no unlisted build script or procedural-macro crate, and that the Rust sources use only the approved conditions, written out in full, and do not make the compiler read a file that the source check does not (`sources.rs`), so that a pass means the same thing everywhere. Everything here is checked before anything is built. Returns what the steps work with, among them the files that the source check read.
fn preflight(root: &Path) -> Result<Gate, String> {
    let toolchain_toml = std::fs::read_to_string(root.join("rust-toolchain.toml"))
        .map_err(|error| format!("cannot read rust-toolchain.toml: {error}"))?;
    let channel = policy::toolchain_channel(&toolchain_toml)?;
    let mut rustc = Command::new("rustc");
    rustc.arg("--version").current_dir(root);
    let rustc_version = first_line(&mut rustc)?;
    if !rustc_version.starts_with(&format!("rustc {channel} ")) {
        return Err(format!(
            "the gate runs on the toolchain pinned in rust-toolchain.toml ({channel}), but `rustc --version` reports `{rustc_version}`. Run plain `cargo xtask verify` (without `+toolchain`), and rustup installs the pinned version."
        ));
    }
    println!("    toolchain: {rustc_version} (pinned in rust-toolchain.toml)");

    let mut deny = cargo(root);
    deny.args(["deny", "--version"]);
    let found = first_line(&mut deny).map_err(|_| {
        format!(
            "cargo-deny is not installed. Install version {CARGO_DENY_VERSION}: `cargo install --locked cargo-deny@{CARGO_DENY_VERSION}` (CI downloads the release binary and checks its SHA-256)."
        )
    })?;
    match tool_version(&found, "cargo-deny") {
        Some(version) if version == CARGO_DENY_VERSION => {
            println!("    cargo-deny: {version} (pinned in xtask/src/verify.rs)");
        }
        _ => {
            return Err(format!(
                "the gate is pinned to cargo-deny {CARGO_DENY_VERSION}, but found `{found}`. Install it with `cargo install --locked cargo-deny@{CARGO_DENY_VERSION}`."
            ));
        }
    }

    let mut node = Command::new("node");
    node.arg("--version").current_dir(root);
    let found = first_line(&mut node).map_err(|_| {
        format!(
            "Node.js is not installed, or not on PATH. The gate runs the tests in WebAssembly with Node.js {NODE_VERSION}: run scripts/dev-setup.sh, which installs it with a verified checksum (on Linux and macOS) and prints how to put it on PATH."
        )
    })?;
    println!("    {}", check_node(&found)?);

    // Checked before Clippy first runs, because another configuration file would quietly change what every later step checks.
    let clippy_conf_dir = std::env::var_os("CLIPPY_CONF_DIR");
    let line = policy::check_clippy_configuration(root, clippy_conf_dir.as_deref())?;
    println!("    {line}");

    // Cargo passes the [env] table of .cargo/config.toml to `cargo run`, so xtask's environment includes it.
    let env: Vec<(String, String)> = std::env::vars_os()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect();
    let line = flags::check(&env, &flags::read_configs(root)?)?;
    println!("    {line}");

    // Checked before anything is built, because Cargo runs a build script before it compiles the script's crate, and a procedural macro while it compiles the crates that use it.
    let metadata = policy::metadata(root)?;
    let packages = policy::packages(&metadata)?;
    let members: Vec<String> = packages
        .iter()
        .map(|package| package.name.clone())
        .collect();
    for (code, list) in [
        (&policy::BUILD_SCRIPT, &BUILD_SCRIPTS[..]),
        (&policy::PROC_MACRO, &PROC_MACROS[..]),
    ] {
        let allowed: Vec<&str> = list.iter().map(|(name, _)| *name).collect();
        let found = policy::targets_of_kind(&packages, code.kind);
        let line = policy::check_listed(code, &members, &found, &allowed)?;
        println!("    {line}");
    }

    // The members that may reach the outside world, who depends on them, and the files that may use an item of `ITEMS`; their code is checked after the Clippy runs, from the compiler's record.
    let member_names: Vec<&str> = members.iter().map(String::as_str).collect();
    let dependencies = policy::member_dependencies(&metadata, &packages)?;
    let line = outside_world::check_list(
        &member_names,
        &dependencies,
        &OUTSIDE_WORLD,
        &APPROVED_ITEMS,
    )?;
    println!("    {line}");

    // The layers of the members, Loro's one user and the licenses of dependencies between members, read from the manifests before anything is built.
    let line = layers::check(&metadata, &LAYERS)?;
    println!("    {line}");

    // Checked before Clippy first runs, because code under a condition that no Clippy run sets, or that a macro builds, would pass the Clippy step unseen.
    let allowed = sources::Allowed {
        conditions: &APPROVED_CONDITIONS,
        canary_switch: CANARY_SWITCH,
        canary_package: CANARY_PACKAGE,
    };
    let checked = sources::check(root, &packages, &allowed)?;
    println!("    {}", checked.summary);

    // Read from the manifests and the pinned compiler, so that a lint added to a lint table, or a default lint that a new toolchain brings, is guarded from the same commit.
    let guarded = Guarded::load(root, &packages)?;
    println!("    {}", guarded.summary());
    Ok(Gate {
        root: root.to_path_buf(),
        packages,
        sources: checked.files,
        guarded,
    })
}

fn fmt(gate: &Gate) -> Result<(), String> {
    let [main, fuzz] = FMT;
    process::run(cargo(&gate.root).args(main))?;
    println!(
        "    The fuzz workspace (fuzz/), a Cargo workspace of its own, which the command above does not reach:"
    );
    process::run(cargo(&gate.root).args(fuzz))
}

/// The arguments after `cargo` of the formatting step: the main workspace, then the fuzz workspace, a separate Cargo workspace for cargo-fuzz (CORE-005) that `cargo fmt --all` of the main one does not reach (CORE-015). With `--all`, `cargo fmt` also checks a workspace's local path dependencies, with the workspaces they belong to: for the fuzz workspace, whose path dependencies are members of the main workspace, that is the whole main workspace again (`-v` lists every file), which the first command has just checked and which costs only seconds. Formatting builds nothing and fetches no dependency (`cargo fmt` reads only manifests, with `cargo metadata --no-deps --offline` for the workspace and for each path dependency, and works with an empty Cargo home and no network), so the gate checks both on every system it runs on, although the fuzz targets are built on Linux only; `.github/workflows/fuzz.yml` lints the fuzz workspace with Clippy where it builds it.
const FMT: [&[&str]; 2] = [
    &["fmt", "--all", "--check"],
    &[
        "fmt",
        "--manifest-path",
        "fuzz/Cargo.toml",
        "--all",
        "--check",
    ],
];

/// Runs Clippy once for every entry of [`CLIPPY_RUNS`], printing which run it is, and stops at the first that fails. After each run, compares the files that the compiler read for every unit of a workspace member, as its dependency files list them, with the files that the source check read, Clippy's own two and [`DATA_FILES`], and checks the environment variables that the compiler read for the units that ship of the members that [`OUTSIDE_WORLD`] does not list with the whole of `std::env`: only Cargo's `CARGO_PKG_*` and Clippy's own `CLIPPY_ARGS` and `CLIPPY_CONF_DIR` (`dep_info.rs`). After the last, it checks that every member named in [`DATA_FILES`] read its files, and that the code that ships, as the compiler's record shows it, uses the modules of the standard library that exist for the outside world, and the items of `ITEMS` that reach it outside them, only as [`OUTSIDE_WORLD`] and [`APPROVED_ITEMS`] allow (`outside_world.rs`).
///
/// Then the lint audit (`lint_audit/`): for every entry of [`CLIPPY_RUNS`] again, with the same platform and profile, Clippy compiles the workspace with every lint that the lint tables or the compiler turn on force-warned ([`audit_args`]), so that the compiler reports each occurrence also where an attribute silences it, and the step fails on every occurrence that no `#[expect(lint, reason = "…")]` written out in full in the source covers, whatever wrote the attribute that silences it: a macro of the workspace that assembles it from its arguments, a macro of another crate or a procedural macro. The audit runs judge nothing by their exit status; the Clippy runs before them stay the first line of enforcement.
fn clippy_step(gate: &Gate) -> Result<(), String> {
    let members: Vec<&str> = gate
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    let mut comparison = dep_info::Comparison::new(
        &gate.root,
        &gate.sources,
        &DATA_FILES,
        &members,
        &outside_world::environment_exempt(&OUTSIDE_WORLD),
    )?;
    for (index, run) in CLIPPY_RUNS.iter().enumerate() {
        let heading = format!(
            "Clippy run {} of {}: {}",
            index + 1,
            CLIPPY_RUNS.len(),
            describe(run)
        );
        println!("    {heading}");
        if run.target.is_some() {
            for (name, reason) in NATIVE_ONLY {
                println!("    not checked for WebAssembly: {name} ({reason})");
            }
        }
        // A unit that Cargo compiles in the run must have a dependency file written since this moment.
        let run_started = SystemTime::now();
        let messages = process::run_and_read_output(cargo(&gate.root).args(clippy_args(run)))
            .map_err(|problem| format!("{heading}: {problem}"))?;
        // The members that the run checks, each of which must have a unit; units of the others count too, should Cargo compile them as dependencies.
        let checked: Vec<&str> = members
            .iter()
            .copied()
            .filter(|member| {
                run.target.is_none() || !NATIVE_ONLY.iter().any(|(name, _)| name == member)
            })
            .collect();
        let line = dep_info::units(&messages, &gate.packages, &checked)
            .and_then(|units| comparison.check(&units, run_started))
            .map_err(|problem| format!("{heading}: {problem}"))?;
        println!("    {line}");
    }
    let line = comparison.check_stale()?;
    println!("    {line}");
    let line = outside_world::check_code(
        &gate.root,
        comparison.shipped(),
        &OUTSIDE_WORLD,
        &APPROVED_ITEMS,
    )?;
    println!("    {line}");
    lint_audit_runs(gate, &members)
}

/// The lint audit of the Clippy step: checks the skip list against the pinned compiler, then runs Clippy for every entry of [`CLIPPY_RUNS`] with the guarded lints force-warned, first for the units that are not tests and then for all targets, and fails on every silenced occurrence that no exception written out in full covers (`lint_audit/`).
fn lint_audit_runs(gate: &Gate, members: &[&str]) -> Result<(), String> {
    let started = Instant::now();
    let line = lint_audit::check_refusals(&gate.root, &gate.guarded)?;
    println!("    {line}");
    let mut audit =
        lint_audit::Audit::new(&gate.root, &gate.packages, &gate.sources, &gate.guarded)?;
    for (index, run) in CLIPPY_RUNS.iter().enumerate() {
        let heading = format!(
            "Audit run {} of {}: {}",
            index + 1,
            CLIPPY_RUNS.len(),
            describe(run)
        );
        println!("    {heading}");
        let checked: Vec<&str> = members
            .iter()
            .copied()
            .filter(|member| {
                run.target.is_none() || !NATIVE_ONLY.iter().any(|(name, _)| name == member)
            })
            .collect();
        // The first audit run compiles the units that are not tests, so it must report a unit for every member with a library, binary or example; the second compiles every unit of every member.
        let with_non_tests: Vec<&str> = checked
            .iter()
            .copied()
            .filter(|member| {
                gate.packages.iter().any(|package| {
                    package.name == *member
                        && package.targets.iter().any(|target| {
                            !target.kinds.iter().any(|kind| {
                                matches!(kind.as_str(), "test" | "bench" | "custom-build")
                            })
                        })
                })
            })
            .collect();
        let mut outputs = Vec::new();
        for (units, required) in [
            (AuditUnits::NonTests, &with_non_tests),
            (AuditUnits::All, &checked),
        ] {
            let output = process::run_and_read_output(cargo(&gate.root).args(audit_args(
                run,
                units,
                &gate.guarded,
            )))
            .and_then(|output| dep_info::units(&output, &gate.packages, required).map(|_| output))
            .map_err(|problem| format!("{heading}: {problem}"))?;
            outputs.push(output);
        }
        let config = lint_audit::Config {
            test: false,
            debug_assertions: !run.release,
            wasm32: run
                .target
                .is_some_and(|target| target.split('-').next() == Some("wasm32")),
            canary_case: None,
        };
        let label = format!("audit run {}", index + 1);
        let line = audit.add_run(&label, &config, &outputs[0], &outputs[1])?;
        println!("    {line}");
    }
    let line = audit.finish()?;
    println!("    {line}");
    println!(
        "    the lint audit took {} of this step",
        duration(started.elapsed())
    );
    Ok(())
}

/// The platform and profile of a Clippy run, for a person.
fn describe(run: &ClippyRun) -> String {
    format!(
        "{}, {}",
        run.target.unwrap_or("the host"),
        if run.release {
            "release profile (debug assertions off)"
        } else {
            "dev profile (debug assertions on)"
        }
    )
}

/// The arguments after `cargo` for one Clippy run. With `--message-format=json-render-diagnostics`, Cargo prints the diagnostics for people on standard error as usual, and on standard output one JSON message per line, which name every unit it compiled (`dep_info.rs`).
fn clippy_args(run: &ClippyRun) -> Vec<String> {
    let mut args = vec!["clippy".to_owned(), "--workspace".to_owned()];
    if run.target.is_some() {
        for (name, _) in NATIVE_ONLY {
            args.extend(["--exclude".to_owned(), name.to_owned()]);
        }
    }
    args.extend(["--all-targets", "--all-features", "--locked"].map(str::to_owned));
    if run.release {
        args.push("--release".to_owned());
    }
    if let Some(target) = run.target {
        args.extend(["--target".to_owned(), target.to_owned()]);
    }
    args.extend(
        [
            "--message-format=json-render-diagnostics",
            "--",
            "-D",
            "warnings",
        ]
        .map(str::to_owned),
    );
    args
}

/// Which units an audit run compiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuditUnits {
    /// The units that are not tests: the libraries, binaries and examples.
    NonTests,
    /// The units of all targets, as the Clippy runs compile them.
    All,
}

/// The arguments after `cargo` for one audit run of the lint audit: those of the Clippy run `run` ([`clippy_args`], unchanged up to the message format), compiling `units`, with `--message-format=json`, so that the diagnostics arrive as JSON messages instead of text, and with every lint of `guarded` force-warned after `--` in place of `-D warnings`. A force-warned lint is reported even where an attribute silences it, as a warning that ignores `-D warnings`, so the audit judges the messages, never the exit status.
fn audit_args(run: &ClippyRun, units: AuditUnits, guarded: &Guarded) -> Vec<String> {
    let mut args = Vec::new();
    for arg in clippy_args(run) {
        match arg.as_str() {
            "--all-targets" if units == AuditUnits::NonTests => {
                args.extend(["--lib", "--bins", "--examples"].map(str::to_owned));
            }
            "--message-format=json-render-diagnostics" => {
                args.push("--message-format=json".to_owned());
                break;
            }
            _ => args.push(arg),
        }
    }
    args.push("--".to_owned());
    args.extend(guarded.force_warn_args());
    args
}

/// Runs the tests on the host, then the same tests in WebAssembly (CORE-002, acceptance criterion 2), where they run as WASI programs in Node.js.
fn test(gate: &Gate) -> Result<(), String> {
    let root = &gate.root;
    process::run(cargo(root).args(["test", "--workspace", "--locked"]))?;
    println!(
        "    The same tests in WebAssembly ({WASM_TEST_TARGET}), run by Node.js {NODE_VERSION} through xtask/wasi-runner.mjs:"
    );
    for (name, reason) in NATIVE_ONLY {
        println!("    not tested in WebAssembly: {name} ({reason})");
    }
    process::run(cargo(root).args(wasm_test_args(root, &workspace_without_native_only(), &[])?))
}

/// Runs the fixed test vector of bayan-units' deterministic math on the host and in WebAssembly, showing the fingerprints each run prints. The tests compare them with the fingerprints committed in `crates/bayan-units/tests/determinism.rs`, so both passing means both produced exactly those bits. CI runs the gate on Linux x86-64, Windows x86-64 and macOS arm64, which makes four platforms (CORE-002, acceptance criterion 4).
fn math_fingerprints(root: &Path) -> Result<(), String> {
    host_and_wasm_test(root, &["--package", "bayan-units", "--test", "determinism"])
}

/// Lays out and rasterizes, in reference mode, the probes of the CORE-003 text pipeline spike whose fonts are committed, on the host and in WebAssembly, showing the hashes each run prints. The test compares them with `spikes/text-pipeline/results/expected.json`, which `.github/workflows/text-pipeline.yml` compares every probe with in eleven environments (CORE-003, acceptance criteria 1 and 2).
fn text_pipeline_hashes(root: &Path) -> Result<(), String> {
    host_and_wasm_test(
        root,
        &["--package", "text-pipeline", "--test", "determinism"],
    )
}

/// Runs the test target `test` (`--package <name> --test <name>`) on the host and in WebAssembly, showing what it prints.
fn host_and_wasm_test(root: &Path, test: &[&str]) -> Result<(), String> {
    process::run(
        cargo(root)
            .arg("test")
            .args(test)
            .args(["--locked", "--", "--show-output"]),
    )?;
    process::run(cargo(root).args(wasm_test_args(root, test, &[])?))
}

fn wasm32(gate: &Gate) -> Result<(), String> {
    for (name, reason) in NATIVE_ONLY {
        println!("    not built for WebAssembly: {name} ({reason})");
    }
    let mut command = cargo(&gate.root);
    command.args(["build", "--workspace"]);
    for (name, _) in NATIVE_ONLY {
        command.args(["--exclude", name]);
    }
    // Warnings are errors here too. Setting RUSTFLAGS makes Cargo ignore the compiler flags of .cargo/config.toml in this step (CORE-001 follow-up 4); the Clippy step's WebAssembly runs read them.
    command
        .args(["--target", WASM_TARGET, "--locked"])
        .env("RUSTFLAGS", "-D warnings")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
    process::run(&mut command)
}

fn doc(gate: &Gate) -> Result<(), String> {
    process::run(
        cargo(&gate.root)
            .args(["doc", "--workspace", "--no-deps", "--locked"])
            .env("RUSTDOCFLAGS", "-D warnings")
            .env_remove("CARGO_ENCODED_RUSTDOCFLAGS"),
    )
}

fn deny(gate: &Gate) -> Result<(), String> {
    let root = &gate.root;
    process::run(cargo(root).args(["deny", "--locked", "check"]))?;
    println!(
        "    The fuzz workspace (fuzz/), with its own deny.toml: the main policy plus the NCSA license of libFuzzer, which ADR-0017's amendment of 2026-10-08 allows for fuzzing dependencies only:"
    );
    process::run(cargo(root).args(FUZZ_DENY))
}

/// The arguments after `cargo` that check the dependencies of the fuzz workspace, a separate Cargo workspace for cargo-fuzz (CORE-005), against its own `fuzz/deny.toml`.
const FUZZ_DENY: [&str; 7] = [
    "deny",
    "--locked",
    "--manifest-path",
    "fuzz/Cargo.toml",
    "--config",
    "fuzz/deny.toml",
    "check",
];

fn guardrails(gate: &Gate) -> Result<(), String> {
    let workspace = policy::Workspace::load(&gate.root)?;
    let native_only: Vec<&str> = NATIVE_ONLY.iter().map(|(name, _)| *name).collect();
    for line in policy::check(&workspace, &native_only)? {
        println!("    ok: {line}");
    }
    let audit = canary::AuditInputs {
        packages: &gate.packages,
        sources: &gate.sources,
        guarded: &gate.guarded,
    };
    canary::check_all(&gate.root, &workspace.clippy_config, &audit)
}

fn supply_chain(gate: &Gate) -> Result<(), String> {
    run_hook(SUPPLY_CHAIN_CHECKS, &gate.root, "none are configured")
}

fn exact_pins(root: &Path) -> Result<(), String> {
    crate::supply_chain::exact_pins::check(root, &mut |line| println!("      {line}"))
}

fn lockfile_age(root: &Path) -> Result<(), String> {
    crate::supply_chain::lockfile_age::check(root, None, &mut |line| println!("      {line}"))
}

fn determinism(gate: &Gate) -> Result<(), String> {
    run_hook(
        DETERMINISM_CHECKS,
        &gate.root,
        "they arrive with the first layout and rendering code",
    )
}

fn run_hook(checks: &[Check], root: &Path, when_empty: &str) -> Result<(), String> {
    if checks.is_empty() {
        println!("    no checks yet: {when_empty}");
    }
    for (name, check) in checks {
        println!("    {name}");
        check(root)?;
    }
    Ok(())
}

/// The arguments that select the workspace members to test in WebAssembly: all but the `NATIVE_ONLY` crates.
fn workspace_without_native_only() -> Vec<&'static str> {
    let mut selection = vec!["--workspace"];
    for (name, _) in NATIVE_ONLY {
        selection.extend(["--exclude", name]);
    }
    selection
}

/// The arguments after `cargo` that run the tests of `selection` (such as `--workspace`) in WebAssembly, with Node.js and the runner script as Cargo's runner for the target, followed by `--no-capture` and `harness` for the test harness itself.
///
/// The runner is passed as a TOML array through `--config`, not as an environment variable, because Cargo splits the variable's value at spaces and the repository's path may contain some.
fn wasm_test_args(
    root: &Path,
    selection: &[&str],
    harness: &[&str],
) -> Result<Vec<String>, String> {
    let script = root.join("xtask").join("wasi-runner.mjs");
    let script = script.to_str().ok_or_else(|| {
        format!(
            "the path of the WebAssembly test runner, {}, is not valid Unicode, so it cannot be handed to Cargo",
            script.display()
        )
    })?;
    let runner = format!(
        "target.{WASM_TEST_TARGET}.runner = [\"node\", \"--disable-warning=ExperimentalWarning\", {}]",
        toml_string(script)
    );
    let mut args = vec!["test".to_owned()];
    args.extend(selection.iter().map(|&arg| arg.to_owned()));
    args.extend(["--locked", "--target", WASM_TEST_TARGET, "--config"].map(str::to_owned));
    args.push(runner);
    // In WebAssembly a panic aborts the whole test program, before the test harness could print the output it captured, and with it the failure's message (or proptest's smallest failing input). So nothing is captured: everything is printed as it happens. The tests run one after the other there, so their output does not interleave.
    args.extend(["--", "--no-capture"].map(str::to_owned));
    args.extend(harness.iter().map(|&arg| arg.to_owned()));
    Ok(args)
}

/// `text` as a TOML basic string: in double quotes, with backslashes, double quotes and control characters escaped.
fn toml_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '\\' => quoted.push_str("\\\\"),
            '"' => quoted.push_str("\\\""),
            control if control.is_control() => {
                quoted.push_str(&format!("\\u{:04X}", u32::from(control)));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

/// Checks the first line that `node --version` printed against the pinned version, and returns how to report it.
fn check_node(found: &str) -> Result<String, String> {
    if found == format!("v{NODE_VERSION}") {
        Ok(format!(
            "Node.js: {NODE_VERSION} (pinned in xtask/src/verify.rs), which runs the tests in WebAssembly"
        ))
    } else {
        Err(format!(
            "the gate runs the tests in WebAssembly with Node.js {NODE_VERSION}, but `node --version` reports `{found}`. Run scripts/dev-setup.sh, which installs it with a verified checksum (on Linux and macOS) and prints how to put it on PATH; in BayanDocs cloud sessions it is already installed, so run `. /etc/profile.d/zz-bayandocs.sh` first (see AGENTS.md)."
        ))
    }
}

/// Runs a command and returns the first line it printed, or an error if it failed.
fn first_line(command: &mut Command) -> Result<String, String> {
    let output = process::capture(command)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    match stdout.lines().next() {
        Some(line) if output.status.success() => Ok(line.trim().to_owned()),
        _ => Err(format!("`{}` failed", process::display(command))),
    }
}

/// Reads the version from a line such as `cargo-deny 0.20.2`.
fn tool_version<'a>(line: &'a str, tool: &str) -> Option<&'a str> {
    let mut words = line.split_whitespace();
    (words.next() == Some(tool)).then(|| words.next()).flatten()
}

fn fail(step: &str, problem: &str) -> ExitCode {
    eprintln!("\ncargo xtask verify FAILED at {step}:\n{problem}");
    if in_github_actions() {
        // An annotation that GitHub shows on the run's summary page.
        let message = format!("cargo xtask verify failed at {step}: {problem}");
        println!(
            "::error title=cargo xtask verify::{}",
            message
                .replace('%', "%25")
                .replace('\r', "%0D")
                .replace('\n', "%0A")
        );
    }
    ExitCode::FAILURE
}

/// In GitHub Actions, each step's output becomes a collapsible group in the log.
fn group_start(heading: &str) {
    if in_github_actions() {
        println!("::group::{heading}");
    } else {
        println!("\n==> {heading}");
    }
}

fn group_end() {
    if in_github_actions() {
        println!("::endgroup::");
    }
}

fn in_github_actions() -> bool {
    std::env::var_os("GITHUB_ACTIONS").is_some_and(|value| value == "true")
}

fn duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds >= 60 {
        format!("{} min {} s", seconds / 60, seconds % 60)
    } else {
        format!("{}.{} s", seconds, elapsed.subsec_millis() / 100)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The supply-chain checks run before anything is compiled, so that a dependency they reject never runs its build script, procedural macros or tests; then the steps that work package CORE-001 lists, in its order.
    #[test]
    fn runs_the_supply_chain_checks_first_then_the_briefs_steps_in_its_order() {
        let names: Vec<&str> = STEPS.iter().map(|step| step.name).collect();
        assert_eq!(
            names,
            [
                "supply-chain",
                "fmt",
                "clippy",
                "test",
                "wasm32",
                "doc",
                "deny",
                "guardrails",
                "determinism"
            ]
        );
    }

    /// The formatting step checks the fuzz workspace too, which `cargo fmt --all` of the main workspace does not reach, so that a formatting slip in `fuzz/` fails the gate on every system before a push (CORE-015, AC-10).
    #[test]
    fn formats_the_main_workspace_and_the_fuzz_workspace() {
        let commands: Vec<String> = FMT.iter().map(|args| args.join(" ")).collect();
        assert_eq!(
            commands,
            [
                "fmt --all --check",
                "fmt --manifest-path fuzz/Cargo.toml --all --check"
            ]
        );
    }

    /// The audit runs check each Clippy run's platform and profile, as its arguments set them, with the guarded lints force-warned and the diagnostics as JSON, first for the units that are not tests and then for all targets. The Clippy runs themselves keep their arguments, so `--force-warn` never reaches them (acceptance criterion AC-5 of CORE-009).
    #[test]
    fn audits_each_clippy_run_with_the_guarded_lints_force_warned() {
        let guarded = Guarded::new(
            &[],
            &["unknown_lints".to_owned(), "unused_must_use".to_owned()],
            "2024".to_owned(),
            std::collections::BTreeMap::new(),
            std::collections::BTreeMap::new(),
        )
        .unwrap();
        for run in &CLIPPY_RUNS {
            let normal = clippy_args(run).join(" ");
            assert!(!normal.contains("--force-warn"), "{normal}");
            let tail = "--message-format=json-render-diagnostics -- -D warnings";
            let common = normal.strip_suffix(tail).unwrap();
            let force_warned =
                "--message-format=json -- --force-warn unknown_lints --force-warn unused_must_use";
            assert_eq!(
                audit_args(run, AuditUnits::All, &guarded).join(" "),
                format!("{common}{force_warned}")
            );
            assert_eq!(
                audit_args(run, AuditUnits::NonTests, &guarded).join(" "),
                format!("{common}{force_warned}")
                    .replace("--all-targets", "--lib --bins --examples")
            );
        }
    }

    #[test]
    fn runs_clippy_for_the_host_and_webassembly_in_both_profiles() {
        let commands: Vec<String> = CLIPPY_RUNS
            .iter()
            .map(|run| clippy_args(run).join(" "))
            .collect();
        assert_eq!(
            commands,
            [
                "clippy --workspace --all-targets --all-features --locked --message-format=json-render-diagnostics -- -D warnings",
                "clippy --workspace --all-targets --all-features --locked --release --message-format=json-render-diagnostics -- -D warnings",
                "clippy --workspace --exclude bayan-cli --exclude bayan-ffi --exclude bayan-lab --exclude xtask --all-targets --all-features --locked --target wasm32-unknown-unknown --message-format=json-render-diagnostics -- -D warnings",
                "clippy --workspace --exclude bayan-cli --exclude bayan-ffi --exclude bayan-lab --exclude xtask --all-targets --all-features --locked --release --target wasm32-unknown-unknown --message-format=json-render-diagnostics -- -D warnings",
            ]
        );
        let described: Vec<String> = CLIPPY_RUNS.iter().map(describe).collect();
        assert_eq!(
            described,
            [
                "the host, dev profile (debug assertions on)",
                "the host, release profile (debug assertions off)",
                "wasm32-unknown-unknown, dev profile (debug assertions on)",
                "wasm32-unknown-unknown, release profile (debug assertions off)",
            ]
        );
    }

    /// The values that `condition` takes in a Clippy run with `args` (the arguments after `cargo`): both, when the run compiles code with and without it; one; or none, when this function does not know how a run sets the condition. They are read from the arguments themselves, so that the tests below check the commands that the Clippy step really runs. Approving a condition means teaching this function how the runs set it, and adding runs that set it both ways.
    fn values(condition: &Condition, args: &[String]) -> Vec<bool> {
        let flag = |name: &str| args.iter().any(|arg| arg == name);
        let target = args
            .iter()
            .position(|arg| arg == "--target")
            .and_then(|at| args.get(at + 1));
        match (condition.name, condition.value) {
            // `--all-targets` compiles every library and binary both on its own and as unit tests.
            ("test", None) => {
                if flag("--all-targets") {
                    vec![false, true]
                } else {
                    vec![false]
                }
            }
            // Cargo's dev profile switches debug assertions on, and its release profile off; another profile could do either.
            ("debug_assertions", None) if !flag("--profile") => vec![!flag("--release")],
            // The host is never WebAssembly, and a target names its architecture first.
            ("target_arch", Some(arch)) => {
                vec![target.is_some_and(|target| target.split('-').next() == Some(arch))]
            }
            _ => Vec::new(),
        }
    }

    /// The combinations of values of `conditions` under which none of the runs (`runs`, each as its arguments) compiles code, described for a person.
    fn unchecked(conditions: &[Condition], runs: &[Vec<String>]) -> Vec<String> {
        let mut missing = Vec::new();
        for combination in 0..1_usize << conditions.len() {
            let wanted = |index: usize| combination >> index & 1 == 1;
            let checked = runs.iter().any(|args| {
                conditions
                    .iter()
                    .enumerate()
                    .all(|(index, condition)| values(condition, args).contains(&wanted(index)))
            });
            if !checked {
                let described: Vec<String> = conditions
                    .iter()
                    .enumerate()
                    .map(|(index, condition)| {
                        format!(
                            "{} {}",
                            condition.written(),
                            if wanted(index) { "on" } else { "off" }
                        )
                    })
                    .collect();
                missing.push(described.join(", "));
            }
        }
        missing
    }

    /// The arguments of the real Clippy runs.
    fn real_runs() -> Vec<Vec<String>> {
        CLIPPY_RUNS.iter().map(clippy_args).collect()
    }

    #[test]
    fn every_approved_condition_is_on_and_off_in_some_clippy_run() {
        let runs = real_runs();
        for condition in &APPROVED_CONDITIONS {
            for value in [false, true] {
                assert!(
                    runs.iter()
                        .any(|args| values(condition, args).contains(&value)),
                    "no Clippy run compiles code with `{}` {}. A condition can be approved only together with the Clippy runs that check the code with it both on and off: add them to CLIPPY_RUNS, and teach `values` how they set the condition.",
                    condition.written(),
                    if value { "on" } else { "off" }
                );
            }
        }
    }

    #[test]
    fn the_clippy_runs_check_every_combination_of_the_approved_conditions() {
        let missing = unchecked(&APPROVED_CONDITIONS, &real_runs());
        assert!(
            missing.is_empty(),
            "no Clippy run compiles the code under these combinations of the approved conditions: {missing:?}. Code under such a combination (written with `all`, `any` and `not`) would be compiled by the tests or in a release but never checked by Clippy. Add the Clippy runs to CLIPPY_RUNS, or approve fewer conditions."
        );
    }

    #[test]
    fn notices_conditions_and_combinations_that_no_clippy_run_checks() {
        let runs = real_runs();
        // A feature approved without Clippy runs that switch it on and off: every combination with it is missing.
        let feature = Condition {
            name: "feature",
            value: Some("serde"),
            reason: "",
        };
        let missing = unchecked(&[APPROVED_CONDITIONS[1], feature], &runs);
        assert_eq!(missing.len(), 4, "{missing:?}");
        // Runs that set every condition both on and off, but not in every combination: here nothing checks debug builds for the host or release builds for WebAssembly.
        let partial = [clippy_args(&CLIPPY_RUNS[1]), clippy_args(&CLIPPY_RUNS[2])];
        for condition in &APPROVED_CONDITIONS {
            for value in [false, true] {
                assert!(
                    partial
                        .iter()
                        .any(|args| values(condition, args).contains(&value))
                );
            }
        }
        assert_eq!(
            unchecked(&APPROVED_CONDITIONS, &partial),
            [
                "test off, debug_assertions on, target_arch = \"wasm32\" off",
                "test on, debug_assertions on, target_arch = \"wasm32\" off",
                "test off, debug_assertions off, target_arch = \"wasm32\" on",
                "test on, debug_assertions off, target_arch = \"wasm32\" on",
            ]
        );
    }

    /// ADR-0017's amendment of 2026-10-08 accepts libFuzzer's NCSA license for the fuzz workspace's dependencies only, recorded in that workspace's own license check and never in the main workspace's.
    #[test]
    fn allows_the_ncsa_license_for_libfuzzer_in_the_fuzz_workspace_only() {
        let main = include_str!("../../deny.toml");
        let fuzz = include_str!("../../fuzz/deny.toml");
        fn mentions(text: &str) -> Vec<&str> {
            text.lines()
                .filter(|line| !line.trim_start().starts_with('#') && line.contains("NCSA"))
                .map(str::trim)
                .collect()
        }
        assert!(
            mentions(main).is_empty(),
            "the main deny.toml must not allow NCSA"
        );
        assert_eq!(
            mentions(fuzz),
            ["{ crate = \"libfuzzer-sys\", allow = [\"NCSA\"] },"]
        );
        assert_eq!(
            FUZZ_DENY.join(" "),
            "deny --locked --manifest-path fuzz/Cargo.toml --config fuzz/deny.toml check"
        );
    }

    /// The fuzz workspace builds bayan-crdt, and with it Loro, so it needs the advisory exceptions of Loro's dependencies (the six that ADR-0008's amendment of 2026-10-08 accepts, CORE-010, and the nine for heapless of SEC-HEAPLESS), and no other: its `deny.toml` copies the main policy's, with the same reasons, so that the two policies differ only by libFuzzer's NCSA license.
    #[test]
    fn the_fuzz_workspace_ignores_the_same_advisories() {
        fn ignored(text: &str) -> Vec<&str> {
            let start = text
                .find("\nignore = [\n")
                .expect("a deny.toml without advisory exceptions; update this test");
            let rest = &text[start + "\nignore = [\n".len()..];
            let end = rest
                .find("\n]\n")
                .expect("an advisory list that does not end; update this test");
            rest[..end].lines().map(str::trim).collect()
        }
        let main = include_str!("../../deny.toml").replace("\r\n", "\n");
        let fuzz = include_str!("../../fuzz/deny.toml").replace("\r\n", "\n");
        assert!(!ignored(&main).is_empty());
        assert_eq!(ignored(&fuzz), ignored(&main));
    }

    /// The fuzz workspace's policy bans what the main one bans, with the same settings: today the two bans that keep the nine heapless exceptions of SEC-HEAPLESS no broader than their reasons, which go together with those exceptions (bayan-core#58), so that the two policies still differ only by libFuzzer's NCSA license. Comments may differ.
    #[test]
    fn the_fuzz_workspace_bans_the_same_crates() {
        fn bans(text: &str) -> Vec<&str> {
            let start = text
                .find("\n[bans]\n")
                .expect("a deny.toml without [bans]; update this test")
                + 1;
            let rest = &text[start..];
            let end = rest.find("\n[").map_or(rest.len(), |next| next + 1);
            rest[..end]
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .collect()
        }
        let main = include_str!("../../deny.toml").replace("\r\n", "\n");
        let fuzz = include_str!("../../fuzz/deny.toml").replace("\r\n", "\n");
        assert!(bans(&main).contains(&"deny = ["), "{:?}", bans(&main));
        assert_eq!(bans(&fuzz), bans(&main));
    }

    #[test]
    fn reads_tool_versions() {
        assert_eq!(
            tool_version("cargo-deny 0.20.2", "cargo-deny"),
            Some("0.20.2")
        );
        assert_eq!(
            tool_version("cargo-deny 0.20.2\n", "cargo-deny"),
            Some("0.20.2")
        );
        assert_eq!(tool_version("cargo-audit 0.20.2", "cargo-deny"), None);
        assert_eq!(tool_version("cargo-deny", "cargo-deny"), None);
        assert_eq!(tool_version("", "cargo-deny"), None);
    }

    #[test]
    fn pins_the_same_cargo_deny_as_ci() {
        let workflow = include_str!("../../.github/workflows/verify.yml");
        assert!(
            workflow.contains(&format!("CARGO_DENY_VERSION: {CARGO_DENY_VERSION}\n"))
                || workflow.contains(&format!("CARGO_DENY_VERSION: {CARGO_DENY_VERSION}\r\n")),
            "the CI workflow must install cargo-deny {CARGO_DENY_VERSION}"
        );
    }

    /// Every workflow of the repository, as its file name and its text, read when the test runs, so that a workflow added later is checked too.
    fn workflows() -> Vec<(String, String)> {
        let folder = crate::workspace_root().join(".github").join("workflows");
        let mut found: Vec<(String, String)> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            // GitHub runs the files named *.yml and *.yaml; any letter case counts here, so that no workflow escapes the tests by its name.
            .filter(|path| {
                path.extension().is_some_and(|extension| {
                    extension.eq_ignore_ascii_case("yml") || extension.eq_ignore_ascii_case("yaml")
                })
            })
            .map(|path| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let text = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("\r\n", "\n");
                (name, text)
            })
            .collect();
        found.sort();
        assert!(
            found.iter().any(|(name, _)| name == "verify.yml"),
            "no verify.yml in {folder:?}"
        );
        found
    }

    /// Building runs code of the dependencies (build scripts and procedural macros), so every job of every workflow that builds runs the gate's supply-chain checks as its first steps, before it builds anything, after a checkout of the full history that the age check needs: as the gate does in its first step, and the CodeQL, fuzzing and fidelity jobs did first (bayan-core#22). Inside each job, not in a job of their own that the others wait for, because GitHub counts a required check that it skipped as passed (the architecture review of 2026-11-20, finding L12). Each check is a step of its own, without a condition and not allowed to fail, and no step that builds runs after a failed step. `crate::workflows` reads the workflows, at any indentation, and fails on what it cannot read; its documentation says what it still cannot see (the review of bayan-core#61).
    #[test]
    fn every_job_that_builds_runs_the_supply_chain_checks_first() {
        let mut building = Vec::new();
        let mut problems = Vec::new();
        for (file, workflow) in workflows() {
            let (jobs, found) = crate::workflows::supply_chain_order(&file, &workflow)
                .unwrap_or_else(|problem| panic!("{problem}"));
            building.extend(jobs);
            problems.extend(found);
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        // The jobs that build today, so that this test notices when it stops recognizing them.
        assert_eq!(
            building,
            [
                "artifacts.yml sdk",
                "artifacts.yml wasm",
                "artifacts.yml miri",
                "codeql.yml rust-analysis",
                "fidelity.yml report",
                "fidelity.yml vet",
                "fuzz.yml fuzz",
                "text-pipeline.yml native",
                "text-pipeline.yml wasm",
            ]
        );
    }

    /// A fuzzing run in which a target failed saves no corpus, because the workflows of pull requests can read the cache and the corpus of a target that ran out of memory can hold the input that used the memory: libFuzzer checks the peak memory once a second and blames the input that is running then (FU-6). So the corpora are minimized only when fuzzing passed, and saved only when minimizing passed too.
    #[test]
    fn the_fuzz_workflow_saves_no_corpus_from_a_failed_run() {
        let workflow = include_str!("../../.github/workflows/fuzz.yml").replace("\r\n", "\n");
        let condition = |step: &str| {
            let start = workflow
                .find(&format!("- name: {step}\n"))
                .unwrap_or_else(|| panic!("fuzz.yml has no step `{step}`; update this test"));
            let rest = &workflow[start..];
            let end = rest[1..]
                .find("- name: ")
                .map_or(rest.len(), |next| next + 1);
            rest[..end]
                .lines()
                .find_map(|line| line.trim().strip_prefix("if: "))
                .unwrap_or_else(|| panic!("the step `{step}` of fuzz.yml has no condition"))
                .to_owned()
        };
        let scheduled =
            "(github.event_name == 'schedule' || github.event_name == 'workflow_dispatch')";
        assert_eq!(
            condition("Minimize the corpora"),
            format!("${{{{ {scheduled} && steps.fuzz.outcome == 'success' }}}}")
        );
        assert_eq!(
            condition("Save the corpora for the next run"),
            format!(
                "${{{{ {scheduled} && steps.fuzz.outcome == 'success' && steps.minimize.outcome == 'success' }}}}"
            )
        );
    }

    /// Every artifact that one job hands to another job of the same run is downloaded by the ID that its upload reported, never by its name or a pattern, after a first step that stops the job unless the ID is a positive whole number and that nothing can skip or change; no other line names download-artifact; in a workflow that downloads, every other step that runs a script names its shell; and every step's `uses:` is an action of a GitHub repository in the one form in which the checks recognise one, not a local action or a Docker image, and no job calls another workflow (FU-36; threat T16, residual risk 16). `crate::workflows::downloads` explains each rule and tests it on broken examples; it reads every workflow through a strict reader that refuses what YAML parsers read otherwise (`crate::workflows::strict`).
    #[test]
    fn every_artifact_is_downloaded_by_the_id_of_its_upload_after_a_guard() {
        let mut found = Vec::new();
        let mut problems = Vec::new();
        for (file, workflow) in workflows() {
            let report = crate::workflows::downloads::check(&file, &workflow)
                .unwrap_or_else(|problem| panic!("{problem}"));
            for (step, step_problems) in report.downloads {
                problems.extend(
                    step_problems
                        .iter()
                        .map(|problem| format!("{file}: {step}: {problem}")),
                );
                found.push(format!("{file}: {step}"));
            }
            problems.extend(report.unchecked.iter().map(|line| {
                format!(
                    "{file}: names download-artifact outside a step that the checks check, {line}"
                )
            }));
            problems.extend(report.shells.iter().map(|step| format!("{file}: {step}")));
            problems.extend(
                report
                    .uses
                    .iter()
                    .map(|problem| format!("{file}: {problem}")),
            );
        }
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        // The downloads that FU-36 moved to IDs; if the reader stopped finding them, the check above would pass without checking anything.
        assert_eq!(
            found,
            [
                "artifacts.yml: node-driver, step 4",
                "artifacts.yml: same-tile, step 2",
                "artifacts.yml: same-tile, step 3",
                "artifacts.yml: same-tile, step 4",
                "artifacts.yml: same-tile, step 5",
                "artifacts.yml: same-tile, step 6",
                "artifacts.yml: same-tile, step 7",
                "codeql.yml: analyze, step 3",
                "codeql.yml: rust, step 3",
                "scorecard.yml: upload, step 3",
                "text-pipeline.yml: node, step 5",
                "text-pipeline.yml: chromium, step 6",
                "text-pipeline.yml: compare, step 4",
                "text-pipeline.yml: compare, step 5",
                "text-pipeline.yml: compare, step 6",
                "text-pipeline.yml: compare, step 7",
                "text-pipeline.yml: compare, step 8",
                "text-pipeline.yml: compare, step 9",
                "text-pipeline.yml: compare, step 10",
                "text-pipeline.yml: compare, step 11",
            ]
        );
    }

    /// A workflow that runs on every pull request, without a path filter, can hold a required check of `main`'s ruleset (docs/scripts/github-settings.py requires only such jobs: verify.yml's, artifacts.yml's, codeql.yml's upload jobs and the jobs of the workflows that every BayanDocs repository shares, and, once the owner applies it after CORE-015, fuzz.yml's, which decides inside its job whether to fuzz), and the merge queue waits for every required check on the commit it is about to merge, so it must run there too (AGENTS.md, "Workflow conventions"; the review of 2026-10-27, finding H1, and of 2026-11-20, findings L12 and L13).
    #[test]
    fn the_workflows_with_required_checks_run_in_the_merge_queue() {
        let mut every_pull_request = Vec::new();
        for (file, workflow) in workflows() {
            let found = crate::workflows::on_every_pull_request(&file, &workflow)
                .unwrap_or_else(|problem| panic!("{problem}"));
            let Some(merge_queue) = found else {
                continue;
            };
            assert!(
                merge_queue,
                "{file} runs on every pull request, so it must also run on merge_group with `types: [checks_requested]`"
            );
            every_pull_request.push(file);
        }
        assert_eq!(
            every_pull_request,
            [
                "artifacts.yml",
                "codeql.yml",
                "dco.yml",
                "fuzz.yml",
                "reuse.yml",
                "supply-chain.yml",
                "verify.yml",
                "workflow-lint.yml",
            ]
        );
    }

    /// The real table of layers is right, and the real workspace keeps its rules (`layers.rs`).
    #[test]
    fn the_real_layer_table_is_right() {
        let metadata = policy::metadata(&crate::workspace_root()).unwrap();
        layers::check(&metadata, &LAYERS).unwrap_or_else(|problem| panic!("{problem}"));
    }

    #[test]
    fn the_real_outside_world_list_is_right() {
        let root = crate::workspace_root();
        let metadata = policy::metadata(&root).unwrap();
        let packages = policy::packages(&metadata).unwrap();
        let members: Vec<&str> = packages
            .iter()
            .map(|package| package.name.as_str())
            .collect();
        let dependencies = policy::member_dependencies(&metadata, &packages).unwrap();
        outside_world::check_list(&members, &dependencies, &OUTSIDE_WORLD, &APPROVED_ITEMS)
            .unwrap_or_else(|problem| panic!("{problem}"));
        // The engine's crates, its WebAssembly binding among them, are not on the list.
        for engine in [
            "bayan-crdt",
            "bayan-engine",
            "bayan-model",
            "bayan-opc",
            "bayan-units",
            "bayan-wasm",
            "bayan-xml",
        ] {
            assert!(members.contains(&engine), "{engine} is not a member");
            assert!(
                !OUTSIDE_WORLD
                    .iter()
                    .any(|exemption| exemption.member == engine),
                "{engine} may not reach the outside world"
            );
        }
    }

    #[test]
    fn formats_durations() {
        assert_eq!(duration(Duration::from_millis(4_250)), "4.2 s");
        assert_eq!(duration(Duration::from_secs(83)), "1 min 23 s");
    }

    #[test]
    fn runs_the_tests_in_webassembly_with_node_and_the_runner_script() {
        let root = Path::new("/repo");
        let args = wasm_test_args(root, &workspace_without_native_only(), &[]).unwrap();
        let config = args.iter().position(|arg| arg == "--config").unwrap();
        assert_eq!(
            args[..=config],
            [
                "test",
                "--workspace",
                "--exclude",
                "bayan-cli",
                "--exclude",
                "bayan-ffi",
                "--exclude",
                "bayan-lab",
                "--exclude",
                "xtask",
                "--locked",
                "--target",
                "wasm32-wasip1",
                "--config",
            ]
        );
        let runner = &args[config + 1];
        assert!(
            runner.starts_with(r#"target.wasm32-wasip1.runner = ["node", "--disable-warning=ExperimentalWarning", "/repo"#),
            "{runner}"
        );
        assert!(runner.ends_with(r#"wasi-runner.mjs"]"#), "{runner}");
        // Nothing is captured: in WebAssembly a failing test aborts the program before the harness could print what it captured.
        assert_eq!(args[config + 2..], ["--", "--no-capture"]);
        // The runner script is the file in this repository.
        assert!(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("wasi-runner.mjs")
                .is_file()
        );
    }

    #[test]
    fn passes_arguments_to_the_test_harness_after_a_double_dash() {
        let args = wasm_test_args(
            Path::new("/repo"),
            &["--package", "bayan-units", "--test", "determinism"],
            &["--exact", "a_test"],
        )
        .unwrap();
        assert_eq!(
            &args[..5],
            ["test", "--package", "bayan-units", "--test", "determinism"]
        );
        assert_eq!(
            &args[args.len() - 4..],
            ["--", "--no-capture", "--exact", "a_test"]
        );
    }

    #[test]
    fn writes_text_as_toml_strings() {
        assert_eq!(
            toml_string("/repo/xtask/wasi-runner.mjs"),
            r#""/repo/xtask/wasi-runner.mjs""#
        );
        assert_eq!(
            toml_string(r"C:\Users\Ana\bayan-core"),
            r#""C:\\Users\\Ana\\bayan-core""#
        );
        assert_eq!(toml_string(r#"a "quoted" name"#), r#""a \"quoted\" name""#);
        assert_eq!(
            toml_string("tab\tand\u{7f}delete"),
            r#""tab\u0009and\u007Fdelete""#
        );
        assert_eq!(toml_string("Zoë/Ω"), "\"Zoë/Ω\"");
    }

    #[test]
    fn accepts_only_the_pinned_node() {
        assert!(check_node(&format!("v{NODE_VERSION}")).is_ok());
        let problem = check_node("v22.22.0").unwrap_err();
        assert!(
            problem.contains("v22.22.0") && problem.contains(NODE_VERSION),
            "{problem}"
        );
        assert!(check_node("").is_err());
    }

    #[test]
    fn pins_the_same_node_as_ci_and_the_setup_script() {
        let workflow = include_str!("../../.github/workflows/verify.yml");
        assert!(
            workflow
                .lines()
                .any(|line| line.trim() == format!("NODE_VERSION: {NODE_VERSION}")),
            "the CI workflow must install Node.js {NODE_VERSION}"
        );
        let artifacts = include_str!("../../.github/workflows/artifacts.yml");
        assert!(
            artifacts
                .lines()
                .any(|line| line.trim() == format!("NODE_VERSION: {NODE_VERSION}")),
            "the artifacts workflow's Node.js driver must use Node.js {NODE_VERSION}"
        );
        let text_pipeline = include_str!("../../.github/workflows/text-pipeline.yml");
        assert!(
            text_pipeline
                .lines()
                .any(|line| line.trim() == format!("NODE_VERSION: {NODE_VERSION}")),
            "the text pipeline spike's workflow must use Node.js {NODE_VERSION}"
        );
        let script = include_str!("../../scripts/dev-setup.sh");
        assert!(
            script
                .lines()
                .any(|line| line.starts_with(&format!("NODE_VERSION={NODE_VERSION} "))),
            "scripts/dev-setup.sh must install Node.js {NODE_VERSION}"
        );
    }

    #[test]
    fn the_setup_script_never_lets_rustup_update_itself() {
        // `rustup toolchain install` and `rustup update` also update rustup itself, by default to its newest release, which can be less than 24 hours old (ADR-0017: no silent upgrades).
        let script = include_str!("../../scripts/dev-setup.sh");
        let installs: Vec<&str> = script
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
            .filter(|line| {
                line.contains("rustup toolchain install") || line.contains("rustup update")
            })
            .collect();
        assert!(
            !installs.is_empty(),
            "scripts/dev-setup.sh no longer installs the toolchain with rustup; update this test"
        );
        for line in installs {
            assert!(
                line.contains("--no-self-update"),
                "scripts/dev-setup.sh must pass --no-self-update to rustup: {line}"
            );
        }
    }
}
