//! bayan-opc's memory bound, measured again on request (CORE-005's follow-up 9, [bayan-core#29]).
//!
//! The crate documentation ("Limits" in `src/lib.rs`) bounds what opening a package and reading its core properties take with the default limits, at most about 160 MiB on top of the package's own bytes, and derives the bound from measurements: the sum of two worst cases that separate limits govern, the worst list of entries and the worst metadata, each measured on its own. A change to the XML reading, to what the models or the list of entries keep, or to the limits can change those figures, and nothing in `cargo xtask verify` measures memory, so this test measures them again with one command, on 64-bit Linux, in a release build:
//!
//! ```text
//! cargo test -p bayan-opc --release --test memory_bound -- --ignored --nocapture
//! ```
//!
//! It builds the packages of [`PACKAGES`], writes each to a file, and opens each in processes of its own, because peak memory is counted per process: it runs this test program again, as a child process that opens one package and reads its core properties, and reports what that added to the process's peak resident memory (`VmHWM` after, less `VmRSS` before, from Linux's `/proc/self/status`). Each package is opened in the main arena of glibc's memory allocator, which the main thread uses, and in an arena of its own, which the allocator gives every other thread, because the peaks can differ (by up to about 8 MiB before bayan-core#28, by up to about 4 MiB now); its figure is the larger, as the documentation's are. Every test runs on a thread of its own here (the test harness starts one for each), so the child imitates the main thread by limiting the allocator to its main arena (`MALLOC_ARENA_MAX=1`), and runs with no other environment variable, so that none can change the allocator. Then it prints the table of figures and fails when a figure exceeds the one the documentation gives by more than [`MARGIN_MIB`], when the worst list of entries and the worst metadata add up to more than the bound, when a package that combines them needs more than their sum, which would mean that the bound's derivation no longer holds, or when reading a package's core properties ends otherwise than [`PACKAGES`] says, because its figure would then measure something else. A figure far below its documented one is no failure, but the table shows it, so that the documentation can be lowered.
//!
//! [`PACKAGES`] holds four generations of heavy packages, each found when the code before it kept other things in memory, or by a search that looked at something new. The first come from the review of [bayan-core#79], which looked for memory that has been freed but cannot be used again: the worst metadata ([`namespace_names_with_core_properties`], 117 MiB, although it never holds more than about 77 MiB at one time), the heaviest package ([`entries_and_namespace_names_with_core_properties`], 128 MiB, never more than about 88 MiB at one time), and the heaviest without unusual namespace names ([`entries_and_growing_values`], 106 MiB). The second come from the search of [bayan-core#28], which made bayan-opc keep every name, identifier and text once: the worst list of entries ([`entries_with_one_relationship`], 20 MiB), from which, with the worst metadata, the documentation derives the bound; metadata whose budget of nodes goes to many short values and whose budget of bytes goes to two long ones ([`short_overrides_and_long_values`], 78 MiB); and both together (90 MiB). The third are the worst cases of CORE-011's review, whose names and identifiers are as long as the limits allow, because the models kept several copies of each (73 MiB for the entries, 127 MiB for the metadata and up to 185 MiB together then; 14, up to 68 and up to 78 MiB now). The fourth are the worst cases of the time when bayan-opc parsed each metadata part into a tree, which CORE-005's last review measured at 149, 144, 207 and 202 MiB and which take 50, 49, 59 and 54 MiB now. The older ones stay because a change can make them the heaviest again. The generators of CORE-005 (posted on bayan-core#17) are ported here as they were; the shapes of CORE-011's review, whose generator was never published, are rebuilt from bayan-core#49's description of them, and made heavier: written in increasing order and without line breaks, their names and identifiers reproduced that review's figures within 1 MiB on the code it measured, while here they are written in an order that leaves the models' ordered maps less full and with a line break after every element (see [`Values`] and [`Values::fill`]). Every package is within every default limit and opens; the generators draw their characters from a fixed seed, so every run builds the same bytes.
//!
//! Run it after every change to the XML reading of the metadata parts, to what the models or the list of entries keep, or to the limits that bound them (`keeps_the_defaults_the_memory_bound_was_measured_with` in `src/limits.rs` fails when one of those defaults changes), and in every monthly dependency session, whatever it updates. It is not part of the gate: it needs Linux and a release build, takes about half a minute once built, and measures what the memory allocator and the machine also decide, within about 1 MiB from one run to the next. If its figures change for a reason that is understood, update the documentation and [`PACKAGES`] together; the test `compares_with_the_figures_of_the_crate_documentation` fails until they agree.
//!
//! [bayan-core#28]: https://github.com/BayanDocs/bayan-core/issues/28
//! [bayan-core#29]: https://github.com/BayanDocs/bayan-core/issues/29
//! [bayan-core#79]: https://github.com/BayanDocs/bayan-core/pull/79

#![cfg(test)]
// Host only: the measurement reads Linux's `/proc/self/status`, writes files and starts processes, none of which a test in WebAssembly can do.
#![cfg(not(target_arch = "wasm32"))]

use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use bayan_opc::zip::ZipWriter;
use bayan_opc::{CorePropertiesError, Error, Limits, Package, PackageError};

/// The command that measures the bound, as the crate documentation gives it.
const COMMAND: &str =
    "cargo test -p bayan-opc --release --test memory_bound -- --ignored --nocapture";

/// The name of the test that measures, which every child process runs again.
const TEST: &str = "opening_a_package_stays_within_the_memory_bound";

/// The environment variable that gives a child process the file of the package to open.
const PACKAGE: &str = "BAYAN_OPC_MEMORY_PACKAGE";

/// What a child process prints before its two figures, in KiB: what opening the package added to its peak resident memory, and what opening and reading the core properties added. The name of the [`Outcome`] follows them.
const RESULT: &str = "bayan-opc memory, in KiB:";

/// Where Linux describes the process that reads it, its peak resident memory (`VmHWM`) and its resident memory now (`VmRSS`) among the rest.
const STATUS: &str = "/proc/self/status";

/// The bound the crate documentation states, in MiB: what opening a package and reading its core properties take at most.
const BOUND_MIB: u64 = 160;

/// What the two worst cases add up to, in MiB, as the crate documentation gives it: the worst list of entries and the larger of the worst metadata and the worst core properties path. The constant assertion below keeps it equal to the sum of their figures in [`PACKAGES`].
const WORST_SUM_MIB: u64 = 137;

const _: () = assert!(
    WORST_SUM_MIB
        == documented(Role::WorstEntries)
            + larger(
                documented(Role::WorstMetadata),
                documented(Role::WorstCoreProperties)
            ),
    "WORST_SUM_MIB must be the worst entries' documented figure plus the larger of the worst metadata's and the worst core properties'"
);

/// The largest documented figure of the packages of `role` in [`PACKAGES`], in MiB, at compile time.
const fn documented(role: Role) -> u64 {
    let mut figure = 0;
    let mut index = 0;
    while index < PACKAGES.len() {
        if PACKAGES[index].role.is(role) {
            figure = larger(figure, PACKAGES[index].documented);
        }
        index += 1;
    }
    figure
}

/// The larger of `a` and `b`, at compile time.
const fn larger(a: u64, b: u64) -> u64 {
    if a > b { a } else { b }
}

/// How far a figure may lie above the documented one, in MiB, before the test fails: a figure varies by about 1 MiB from one run, build or machine to the next (`src/lib.rs`), and the acceptance criterion of bayan-core#29 asks for the documented figures within 2 MiB.
const MARGIN_MIB: u64 = 2;

/// How many times each package is opened in each arena; its figure is the largest.
const RUNS: usize = 2;

/// The two places where the child process opens a package, whose peaks can differ.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Arena {
    /// The main arena of glibc's allocator, which the main thread uses: the child runs with `MALLOC_ARENA_MAX=1`, so that its test thread uses it too.
    Main,
    /// An arena of its own, which the allocator gives every thread but the main one: the child's test thread, with the allocator's defaults.
    Own,
}

/// Which share of the bound a package's figure is part of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The worst list of entries, one of the two worst cases whose sum is the bound's derivation.
    WorstEntries,
    /// Metadata alone. The heaviest package of this role and of [`Role::WorstCoreProperties`] is the worst metadata, the other worst case.
    WorstMetadata,
    /// Metadata alone, with the core properties part as the last part.
    WorstCoreProperties,
    /// A package that combines the worst list of entries with metadata: it may need at most the two worst cases together.
    Combination,
    /// Another shape, with a figure of its own.
    Shape,
}

impl Role {
    /// Whether `self` is `other`, at compile time, where `==` cannot be used.
    const fn is(self, other: Role) -> bool {
        matches!(
            (self, other),
            (Role::WorstEntries, Role::WorstEntries)
                | (Role::WorstMetadata, Role::WorstMetadata)
                | (Role::WorstCoreProperties, Role::WorstCoreProperties)
                | (Role::Combination, Role::Combination)
                | (Role::Shape, Role::Shape)
        )
    }
}

/// What reading a package's core properties gives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Outcome {
    /// Nothing: the package has no relationship to a core properties part.
    Absent,
    /// The core properties.
    Read,
    /// An error: the relationship to them names no part of the package, which shows only when its target is resolved.
    Missing,
}

/// A package that the test builds and measures.
struct Measured {
    /// Its name in the test's table and in the crate documentation's.
    name: &'static str,
    /// Where its shape was found, and its name there.
    origin: &'static str,
    /// The figure the crate documentation gives for it, in MiB, with its core properties read.
    documented: u64,
    /// Which share of the bound its figure is part of.
    role: Role,
    /// What reading its core properties gives.
    outcome: Outcome,
    /// Builds its bytes.
    build: fn() -> Vec<u8>,
}

/// The packages the test measures, with the figures of the crate documentation.
const PACKAGES: [Measured; 17] = [
    Measured {
        name: "entries with one relationship each",
        origin: "bayan-core#28",
        documented: 20,
        role: Role::WorstEntries,
        outcome: Outcome::Absent,
        build: entries_with_one_relationship,
    },
    Measured {
        name: "namespace names and long values, core properties last",
        origin: "bayan-core#79",
        documented: 117,
        role: Role::WorstCoreProperties,
        outcome: Outcome::Read,
        build: namespace_names_with_core_properties,
    },
    Measured {
        name: "entries + namespace names and long values, core properties last",
        origin: "bayan-core#79",
        documented: 128,
        role: Role::Combination,
        outcome: Outcome::Read,
        build: entries_and_namespace_names_with_core_properties,
    },
    Measured {
        name: "entries + short overrides and growing values, core properties last",
        origin: "bayan-core#79",
        documented: 106,
        role: Role::Combination,
        outcome: Outcome::Read,
        build: entries_and_growing_values,
    },
    Measured {
        name: "short overrides and long values, core properties last",
        origin: "bayan-core#28",
        documented: 78,
        role: Role::WorstCoreProperties,
        outcome: Outcome::Read,
        build: short_overrides_with_core_properties,
    },
    Measured {
        name: "short overrides and long values, long core target last",
        origin: "bayan-core#28",
        documented: 78,
        role: Role::WorstMetadata,
        outcome: Outcome::Missing,
        build: short_overrides_with_core_target,
    },
    Measured {
        name: "entries + short overrides and long values, core properties last",
        origin: "bayan-core#28",
        documented: 90,
        role: Role::Combination,
        outcome: Outcome::Read,
        build: entries_and_short_overrides_with_core_properties,
    },
    Measured {
        name: "entries + short overrides and long values, long core target last",
        origin: "bayan-core#28",
        documented: 90,
        role: Role::Combination,
        outcome: Outcome::Missing,
        build: entries_and_short_overrides_with_core_target,
    },
    Measured {
        name: "entries with empty relationships parts",
        origin: "bayan-core#17, orphans",
        documented: 14,
        role: Role::Shape,
        outcome: Outcome::Absent,
        build: entries_with_empty_parts,
    },
    Measured {
        name: "longest names and identifiers",
        origin: "bayan-core#49, v1",
        documented: 53,
        role: Role::Shape,
        outcome: Outcome::Absent,
        build: longest_names_and_identifiers,
    },
    Measured {
        name: "longest names, core properties last",
        origin: "bayan-core#49, v4",
        documented: 68,
        role: Role::Shape,
        outcome: Outcome::Read,
        build: longest_names_with_core_properties,
    },
    Measured {
        name: "entries + longest names and identifiers",
        origin: "bayan-core#49, x-v1",
        documented: 63,
        role: Role::Combination,
        outcome: Outcome::Absent,
        build: entries_and_longest_names_and_identifiers,
    },
    Measured {
        name: "entries + longest names, core properties last",
        origin: "bayan-core#49, x-v4",
        documented: 78,
        role: Role::Combination,
        outcome: Outcome::Read,
        build: entries_and_longest_names_with_core_properties,
    },
    Measured {
        name: "tree's metadata",
        origin: "bayan-core#17, m2",
        documented: 50,
        role: Role::Shape,
        outcome: Outcome::Absent,
        build: tree_metadata,
    },
    Measured {
        name: "tree's core properties",
        origin: "bayan-core#17, c2",
        documented: 49,
        role: Role::Shape,
        outcome: Outcome::Read,
        build: tree_core_properties,
    },
    Measured {
        name: "entries + tree's metadata",
        origin: "bayan-core#17, w5",
        documented: 59,
        role: Role::Combination,
        outcome: Outcome::Absent,
        build: entries_and_tree_metadata,
    },
    Measured {
        name: "entries + tree's core properties",
        origin: "bayan-core#17, c5",
        documented: 54,
        role: Role::Combination,
        outcome: Outcome::Read,
        build: entries_and_tree_core_properties,
    },
];

/// Measures every package of [`PACKAGES`] and compares its figure with the documented one; run as a child process, with [`PACKAGE`] set, opens that one package and reports.
#[test]
#[ignore = "measures the memory bound on request, on 64-bit Linux in a release build: cargo test -p bayan-opc --release --test memory_bound -- --ignored --nocapture"]
fn opening_a_package_stays_within_the_memory_bound() {
    if let Some(package) = std::env::var_os(PACKAGE) {
        open_and_report(Path::new(&package));
        return;
    }
    check_the_system();
    let mut rows = Vec::new();
    for package in &PACKAGES {
        println!("measuring {} ({})", package.name, package.origin);
        rows.push(Row::measure(package));
    }
    let worst_entries = largest(&rows, |role| role == Role::WorstEntries);
    let worst_metadata = largest(&rows, |role| {
        matches!(role, Role::WorstMetadata | Role::WorstCoreProperties)
    });
    let worst_sum = worst_entries + worst_metadata;
    println!("\n{}", table(&rows, worst_sum));
    let mut failures = Vec::new();
    for row in &rows {
        if row.figure() > mib(row.package.documented + MARGIN_MIB) {
            failures.push(format!(
                "{} took {} MiB, more than the documented {} MiB and the margin of {MARGIN_MIB} MiB",
                row.package.name,
                tenths(row.figure()),
                row.package.documented
            ));
        }
        if row.package.role == Role::Combination && row.figure() > worst_sum {
            failures.push(format!(
                "{} took {} MiB, more than the two worst cases together ({} MiB): the bound's derivation no longer holds",
                row.package.name,
                tenths(row.figure()),
                tenths(worst_sum)
            ));
        }
    }
    if worst_sum > mib(WORST_SUM_MIB + MARGIN_MIB) {
        failures.push(format!(
            "the two worst cases add up to {} MiB, more than the documented {WORST_SUM_MIB} MiB and the margin of {MARGIN_MIB} MiB",
            tenths(worst_sum)
        ));
    }
    if worst_sum > mib(BOUND_MIB) {
        failures.push(format!(
            "the two worst cases add up to {} MiB, more than the bound of {BOUND_MIB} MiB",
            tenths(worst_sum)
        ));
    }
    assert!(
        failures.is_empty(),
        "the memory bound no longer holds as documented in src/lib.rs (\"Limits\"):\n{}",
        failures.join("\n")
    );
}

/// The figures that the measurement compares with are the crate documentation's, and the documentation names the command that runs it.
#[test]
fn compares_with_the_figures_of_the_crate_documentation() {
    let documentation = include_str!("../src/lib.rs");
    assert!(
        documentation.contains(COMMAND),
        "src/lib.rs names the command `{COMMAND}`"
    );
    for package in &PACKAGES {
        let row = format!("//! | {} | {} |\n", package.name, package.documented);
        assert!(
            documentation.contains(&row),
            "the table of figures in src/lib.rs (\"Limits\") has no row {row:?}, which tests/memory_bound.rs compares with"
        );
    }
    for figure in [WORST_SUM_MIB, BOUND_MIB] {
        assert!(
            documentation.contains(&format!(" {figure} MiB")),
            "src/lib.rs gives no figure of {figure} MiB, which tests/memory_bound.rs compares with"
        );
    }
}

/// Fails, saying why, unless the measurement can run here and give figures comparable with the documented ones: in a release build, on a 64-bit system that has `/proc/self/status`, which is Linux.
fn check_the_system() {
    if cfg!(debug_assertions) {
        panic!("the documented figures were measured in a release build; run `{COMMAND}`");
    }
    assert_eq!(
        usize::BITS,
        64,
        "the documented figures were measured on 64-bit Linux"
    );
    let status = std::fs::read_to_string(STATUS).unwrap_or_default();
    assert!(
        field(&status, "VmHWM:").is_some() && field(&status, "VmRSS:").is_some(),
        "this measurement needs Linux: it reads each process's peak memory from {STATUS}, which this system does not have"
    );
}

/// A field of `/proc/self/status`, in KiB.
fn field(status: &str, name: &str) -> Option<u64> {
    let line = status.lines().find(|line| line.starts_with(name))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// A field of this process's `/proc/self/status`, in KiB.
fn status(name: &str) -> u64 {
    let status = std::fs::read_to_string(STATUS).unwrap();
    field(&status, name).unwrap()
}

/// In a child process: opens the package in `file` with the default limits, reads its core properties, and prints what each added to the process's peak resident memory, and what reading them gave.
fn open_and_report(file: &Path) {
    let bytes = std::fs::read(file).unwrap();
    let before = status("VmRSS:");
    let opened = Package::open(&bytes, &Limits::default());
    let after_opening = status("VmHWM:");
    let package = opened.unwrap_or_else(|error| panic!("the package was refused: {error}"));
    let properties = package.core_properties();
    let after_reading = status("VmHWM:");
    std::hint::black_box((&package, &properties));
    let outcome = match properties {
        Ok(None) => Outcome::Absent,
        Ok(Some(_)) => Outcome::Read,
        Err(Error::Package(PackageError::CoreProperties(CorePropertiesError::MissingPart))) => {
            Outcome::Missing
        }
        Err(error) => panic!("the core properties were refused: {error}"),
    };
    println!(
        "\n{RESULT} {} {} {outcome:?}",
        after_opening - before,
        after_reading - before
    );
}

/// A package's file, removed when it is dropped.
struct PackageFile(PathBuf);

impl PackageFile {
    /// Writes `bytes` to a new file of their own in the folder that Cargo gives integration tests for such files, inside the build folder.
    fn write(name: &str, bytes: &[u8]) -> Self {
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "bayan-opc-memory-{}-{}.zip",
            std::process::id(),
            name.replace(|character: char| !character.is_ascii_alphanumeric(), "-")
        ));
        // A new file only: an existing file or symbolic link of that name is refused, never written through.
        let mut created = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .unwrap_or_else(|error| {
                panic!(
                    "could not create {} ({error}); if an earlier run left it there, remove it",
                    file.display()
                )
            });
        created.write_all(bytes).unwrap();
        Self(file)
    }
}

impl Drop for PackageFile {
    fn drop(&mut self) {
        let _ignored = std::fs::remove_file(&self.0);
    }
}

/// What a package took, in KiB.
#[derive(Clone, Copy, Default)]
struct Figures {
    /// What opening it added to the peak.
    opening: u64,
    /// What opening it and reading its core properties added.
    reading: u64,
}

impl Figures {
    /// The larger of each figure.
    fn max(self, other: Self) -> Self {
        Self {
            opening: self.opening.max(other.opening),
            reading: self.reading.max(other.reading),
        }
    }
}

/// A package and its figures.
struct Row {
    /// The package.
    package: &'static Measured,
    /// The largest figures in the main arena.
    main: Figures,
    /// The largest figures in an arena of its own.
    own: Figures,
}

impl Row {
    /// Builds `package`, and opens it [`RUNS`] times in each arena, each time in a child process.
    fn measure(package: &'static Measured) -> Self {
        let file = PackageFile::write(package.name, &(package.build)());
        let mut row = Self {
            package,
            main: Figures::default(),
            own: Figures::default(),
        };
        for _ in 0..RUNS {
            let main = open_in_a_child(&file.0, Arena::Main, package.outcome);
            let own = open_in_a_child(&file.0, Arena::Own, package.outcome);
            row.main = row.main.max(main);
            row.own = row.own.max(own);
        }
        row
    }

    /// Its figure, in KiB: the most that opening it and reading its core properties added, in either arena.
    fn figure(&self) -> u64 {
        self.main.reading.max(self.own.reading)
    }
}

/// Runs this test program again, as a child process that opens the package in `file` in `arena`, and returns the figures it reported; fails unless reading the core properties gave `outcome`.
fn open_in_a_child(file: &Path, arena: Arena, outcome: Outcome) -> Figures {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            TEST,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env_clear()
        .env(PACKAGE, file);
    if arena == Arena::Main {
        command.env("MALLOC_ARENA_MAX", "1");
    }
    let output = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let reported = stdout.lines().find_map(|line| {
        let (_, reported) = line.split_once(RESULT)?;
        let mut reported = reported.split_whitespace();
        let figures = Figures {
            opening: reported.next()?.parse().ok()?,
            reading: reported.next()?.parse().ok()?,
        };
        Some((figures, reported.next()?.to_owned()))
    });
    match reported {
        Some((figures, reached)) if output.status.success() => {
            assert_eq!(
                reached,
                format!("{outcome:?}"),
                "reading the package's core properties ended otherwise than PACKAGES says"
            );
            figures
        }
        _ => panic!(
            "the child process that opened the package failed ({}):\n{stdout}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ),
    }
}

/// The largest figure, in KiB, of the rows whose role `pick` chooses.
fn largest(rows: &[Row], pick: impl Fn(Role) -> bool) -> u64 {
    rows.iter()
        .filter(|row| pick(row.package.role))
        .map(Row::figure)
        .max()
        .unwrap_or_default()
}

/// `value` MiB in KiB.
fn mib(value: u64) -> u64 {
    value * 1024
}

/// `kib` in MiB, rounded to a tenth, as text.
fn tenths(kib: u64) -> String {
    let tenths = (kib * 10 + 512) / 1024;
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// The difference of `kib` from `documented` MiB, in MiB, as text with its sign.
fn difference(kib: u64, documented: u64) -> String {
    let documented = mib(documented);
    if kib >= documented {
        format!("+{}", tenths(kib - documented))
    } else {
        format!("-{}", tenths(documented - kib))
    }
}

/// The table of figures, in MiB.
fn table(rows: &[Row], worst_sum: u64) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "What opening each package added to the peak resident memory, and opening it and reading its core properties, in MiB: the most of {RUNS} runs in the main arena and {RUNS} in an arena of its own, each in a process of its own. Its figure is the larger, compared with the one documented in src/lib.rs (\"Limits\")."
    );
    let _ = writeln!(
        text,
        "\n| Package | Found in | Main arena | Own arena | Figure | Documented | Difference |"
    );
    let _ = writeln!(text, "|---|---|---:|---:|---:|---:|---:|");
    for row in rows {
        let _ = writeln!(
            text,
            "| {} | {} | {} ({}) | {} ({}) | {} | {} | {} |",
            row.package.name,
            row.package.origin,
            tenths(row.main.opening),
            tenths(row.main.reading),
            tenths(row.own.opening),
            tenths(row.own.reading),
            tenths(row.figure()),
            row.package.documented,
            difference(row.figure(), row.package.documented)
        );
    }
    let _ = write!(
        text,
        "\nThe worst list of entries and the worst metadata add up to {} MiB (documented: {WORST_SUM_MIB} MiB); the bound is about {BOUND_MIB} MiB.",
        tenths(worst_sum)
    );
    text
}

// The packages. The shapes of CORE-005 are ported from the scratch generators posted on bayan-core#17 (`zz_combo_mem.rs` and the reviewer's `zz_orphans.rs`); the shapes of CORE-011's review are rebuilt from bayan-core#49's description; those with short overrides and with one relationship in each part come from the search of bayan-core#28, and those with namespace names and with growing values from the review of bayan-core#79. Each comment says which.

/// The namespace of the content types stream.
const CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// The namespace of relationships parts.
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// The namespace of the core properties part.
const CORE_PROPERTIES: &str =
    "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";

/// The namespace of the Dublin Core properties, the title among them.
const DUBLIN_CORE: &str = "http://purl.org/dc/elements/1.1/";

/// The relationship from the package to its core properties part, `/core.xml`.
const CORE_RELATIONSHIP: &str = "<Relationship Id=\"c\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"core.xml\"/>";

/// The declaration that a part is in UTF-16, where a CJK character takes two bytes, one less than in memory.
const UTF16: &str = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>";

/// The extension namespace of the empty elements that CORE-005's search filled parts with, one node each.
const EXTENSION: &str = "urn:x";

/// A small generator of pseudo-random numbers (xorshift), from the scratch generators' seed, so that every run builds the same packages.
struct Random(u64);

impl Random {
    /// The scratch generators' seed.
    fn new() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }

    /// The next number.
    fn advance(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A CJK character, U+4E00 to U+9E1F: three bytes in UTF-8, and so in memory, two in UTF-16. Random, so that the compression ratio limit refuses nothing.
    fn cjk(&mut self) -> char {
        let offset = u32::try_from(self.advance() % 20_000).unwrap();
        char::from_u32(0x4E00 + offset).unwrap()
    }

    /// `count` CJK characters.
    fn cjk_text(&mut self, count: usize) -> String {
        (0..count).map(|_| self.cjk()).collect()
    }
}

/// `text` in UTF-16, little-endian, after a byte order mark.
fn utf16(text: &str) -> Vec<u8> {
    [0xFF, 0xFE]
        .into_iter()
        .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
        .collect()
}

/// The bytes that `text` takes in UTF-16, without the byte order mark.
fn utf16_size(text: &str) -> usize {
    2 * text.encode_utf16().count()
}

/// What is left of the two budgets that all of a package's metadata shares, [`Limits::max_metadata_total_size`] and [`Limits::max_xml_nodes`].
struct Budgets {
    /// Bytes of metadata, uncompressed.
    bytes: usize,
    /// XML nodes.
    nodes: usize,
}

impl Budgets {
    /// The default limits' budgets, untouched.
    fn full() -> Self {
        let limits = Limits::default();
        Self {
            bytes: limits.max_metadata_total_size,
            nodes: limits.max_xml_nodes,
        }
    }

    /// Takes a part of `bytes` bytes and `nodes` nodes from the budgets.
    fn take(&mut self, bytes: usize, nodes: usize) {
        self.bytes = self.bytes.checked_sub(bytes).unwrap();
        self.nodes = self.nodes.checked_sub(nodes).unwrap();
    }

    /// The most bytes the next metadata part may take: what is left, but no more than [`Limits::max_metadata_size`].
    fn part(&self) -> usize {
        self.bytes.min(Limits::default().max_metadata_size)
    }
}

/// The longest name of an entry, [`Limits::max_name_length`] bytes.
fn longest_name() -> usize {
    Limits::default().max_name_length
}

/// A name of at most `bytes` bytes and at least two fewer: `counter`, then CJK characters (CORE-005's `cjk_name`).
fn cjk_name(random: &mut Random, counter: usize, bytes: usize) -> String {
    let mut name = counter.to_string();
    while name.len() + 3 <= bytes {
        name.push(random.cjk());
    }
    name
}

/// A small relationships part, copies of which fill the entry limit.
struct Small {
    /// The part, in UTF-8.
    text: &'static str,
    /// The nodes it takes.
    nodes: usize,
}

/// An empty relationships part: the root element and its namespace declaration.
const EMPTY: Small = Small {
    text: "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"/>",
    nodes: 2,
};

/// A relationships part with one relationship whose values have one character each, the shortest values that take memory of their own.
const ONE_RELATIONSHIP: Small = Small {
    text: "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"i\" Type=\"t\" Target=\"x\"/></Relationships>",
    nodes: 6,
};

/// Adds `count` copies of a small relationships part, whose source parts do not exist, deflated, with the longest names, CJK characters between `_rels/` and `.rels` (1,022 to 1,024 bytes) (CORE-005's `add_orphan_rels`); [`take_orphans`] takes them from the budgets.
fn add_orphans(zip: &mut ZipWriter, random: &mut Random, count: usize, part: &Small) {
    for counter in 0..count {
        let name = cjk_name(
            random,
            counter,
            longest_name() - "_rels/".len() - ".rels".len(),
        );
        zip.add(&format!("_rels/{name}.rels"), part.text.as_bytes())
            .unwrap();
    }
}

/// Takes `count` copies of a small relationships part from the budgets.
fn take_orphans(budgets: &mut Budgets, count: usize, part: &Small) {
    budgets.take(count * part.text.len(), count * part.nodes);
}

/// A package that fills the entry limit with copies of a small relationships part, whose source parts do not exist, after an empty content types stream.
fn entries(part: &Small) -> Vec<u8> {
    let mut random = Random::new();
    let mut zip = ZipWriter::new();
    zip.add(
        "[Content_Types].xml",
        format!("<Types xmlns=\"{CONTENT_TYPES}\"/>").as_bytes(),
    )
    .unwrap();
    let orphans = Limits::default().max_entries - 1;
    add_orphans(&mut zip, &mut random, orphans, part);
    zip.finish().unwrap()
}

/// The worst list of entries: the longest names, in CJK characters, of which opening keeps one copy each, and [`ONE_RELATIONSHIP`] in every part, whose model takes a map, a list and the strings of its relationship, each a piece of memory of its own. A second relationship in each part would add no more for its nodes than [`short_overrides`] take for theirs, and the worst metadata, whose figure the bound counts already, takes more for its nodes than those.
fn entries_with_one_relationship() -> Vec<u8> {
    entries(&ONE_RELATIONSHIP)
}

/// The worst list of entries before bayan-core#28 (CORE-005's `orphans`), when opening kept several copies of every name and a model of its own size for every relationships part, however empty: 73 MiB then.
fn entries_with_empty_parts() -> Vec<u8> {
    entries(&EMPTY)
}

/// What the last part of a package of [`short_overrides_and_long_values`] is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Last {
    /// The package's relationships part: its one relationship is the one to the core properties, and has the second long target, which names no part of the package. So opening the package peaks while this part is read, and reading the core properties has to resolve that target.
    CoreTarget,
    /// The core properties part, with a long title.
    CoreProperties,
}

/// A character reference: bayan-xml's reader makes a copy of a value that holds one, to resolve it, while the model makes a copy of its own.
const REFERENCE: &str = "&#x4E2D;";

/// The order that leaves a `BTreeMap` with the most nodes it can have: the numbers `0..count`, the ranks of its keys, in the order in which they are written, when the map holds `greater` keys already that come after all of these. A node holds up to 11 entries, and all but the root hold at least 5; when a twelfth arrives in a full node, the node splits around its centre, and keeps 5 of the old ones where the new one lands just right of the centre. So the five largest keys are written first, and all the others in increasing order, every one of them landing just before those five. The nodes above the leaves split in the same way, so the largest 41 keys, written before the rest, leave the nodes above the leaves with five entries each too, and the largest 251, written before those, the nodes above these; the keys that the map holds already count among them. With the 83,327 overrides of [`short_overrides_with_core_properties`], this gives 13,885 leaves and 2,762 nodes above them, where five entries in every node would give 13,888 and 2,778: no order can take noticeably more.
fn emptiest(count: usize, greater: usize) -> Vec<usize> {
    fn write(from: usize, to: usize, first: &[usize], order: &mut Vec<usize>) {
        match first.split_first() {
            Some((&largest, first)) if to - from > largest => {
                write(to - largest, to, first, order);
                order.extend(from..to - largest);
            }
            _ => order.extend(from..to),
        }
    }
    let mut order = Vec::with_capacity(count);
    let first = [251 - greater, 41 - greater, 5 - greater];
    write(0, count, &first, &mut order);
    order
}

/// A content types stream in UTF-8 of as many overrides as the node budget allows when `reserved` nodes stay for other parts. What takes the most memory for a node of the budget is an entry of the map, so the values are short: names of nine bytes, the slash included, which are the shortest that need glibc's allocator's next larger piece of memory, and the shortest media type. They are written in the [`emptiest`] order. Three nodes each.
fn short_overrides(budgets: &mut Budgets, reserved: usize) -> Vec<u8> {
    let count = (budgets.nodes - reserved - 2) / 3;
    let mut text = format!("<Types xmlns=\"{CONTENT_TYPES}\">");
    for rank in emptiest(count, 0) {
        let _ = write!(
            text,
            "<Override PartName=\"/{rank:08}\" ContentType=\"a/b\"/>"
        );
    }
    text.push_str("</Types>");
    budgets.take(text.len(), 2 + 3 * count);
    text.into_bytes()
}

/// A part in UTF-16 of `size` bytes, or one byte less, that takes `nodes` nodes: `head`, one long value, and `tail`. The value begins with a [`REFERENCE`], and CJK characters fill it, which take three bytes in memory for two in the file; while the part is read, its text, the reader's copy of the value and the model's copy are in memory at the same time, 4.5 bytes for each byte of the part.
fn long_value(
    random: &mut Random,
    budgets: &mut Budgets,
    size: usize,
    (head, tail, nodes): (&str, &str, usize),
) -> Vec<u8> {
    let head = format!("{UTF16}{head}{REFERENCE}");
    let characters = (size - 2 - utf16_size(&head) - utf16_size(tail)) / 2;
    let bytes = utf16(&format!("{head}{}{tail}", random.cjk_text(characters)));
    budgets.take(bytes.len(), nodes);
    bytes
}

/// The start of a core properties part, up to the text of its title: four nodes.
fn before_the_title() -> String {
    format!(
        "<cp:coreProperties xmlns:cp=\"{CORE_PROPERTIES}\" xmlns:dc=\"{DUBLIN_CORE}\"><dc:title>"
    )
}

/// The heaviest metadata that the search of bayan-core#28 found, and with `orphans` the heaviest packages: each of the two budgets goes to what takes the most memory for it, the nodes to entries of a map with short values, and the bytes that these leave to two long values. In this order: a content types stream of [`short_overrides`], a relationships part with a long target, `orphans` copies of [`ONE_RELATIONSHIP`] with the longest names, and the `last` part, stored but for the copies.
///
/// The last part takes three fifths of the bytes that are left, not as many as the limit for one part allows. The reader's copy of the first long value is then just larger than the bytes of the last part, and freeing it teaches glibc's allocator to take pieces of that size from its heap, where it keeps them when they are freed, instead of giving them back to the system: so the last part's bytes, which bayan-opc frees before it reads the text, stay resident at the peak. This takes about 5 MiB more than a last part of 8 MiB does.
fn short_overrides_and_long_values(orphans: usize, last: Last) -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let relationships = format!("<Relationships xmlns=\"{RELATIONSHIPS}\">");
    let core_type =
        "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";
    let ordinary = "<Relationship Id=\"l\" Type=\"t\" Target=\"";
    let end = "\"/></Relationships>";

    // The other parts: their nodes, and room for their markup.
    take_orphans(&mut budgets, orphans, &ONE_RELATIONSHIP);
    let content_types = short_overrides(&mut budgets, 16);
    let last_size = budgets.bytes / 5 * 3 - 512;
    let first_size = budgets.bytes - last_size;
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    let (first_name, first_head, first_nodes) = match last {
        Last::CoreTarget => ("_rels/l.rels", format!("{relationships}{ordinary}"), 6),
        Last::CoreProperties => (
            "_rels/.rels",
            format!("{relationships}{CORE_RELATIONSHIP}{ordinary}"),
            10,
        ),
    };
    let first = long_value(
        &mut random,
        &mut budgets,
        first_size,
        (&first_head, end, first_nodes),
    );
    zip.add_stored(first_name, &first).unwrap();
    add_orphans(&mut zip, &mut random, orphans, &ONE_RELATIONSHIP);
    let (last_name, last_head, last_tail, last_nodes) = match last {
        Last::CoreTarget => (
            "_rels/.rels",
            format!("{relationships}<Relationship Id=\"c\" Type=\"{core_type}\" Target=\""),
            end,
            6,
        ),
        Last::CoreProperties => (
            "core.xml",
            before_the_title(),
            "</dc:title></cp:coreProperties>",
            5,
        ),
    };
    let last = long_value(
        &mut random,
        &mut budgets,
        last_size,
        (&last_head, last_tail, last_nodes),
    );
    zip.add_stored(last_name, &last).unwrap();
    zip.finish().unwrap()
}

/// [`short_overrides_and_long_values`] alone, with the core properties part as the last part: three entries.
fn short_overrides_with_core_properties() -> Vec<u8> {
    short_overrides_and_long_values(0, Last::CoreProperties)
}

/// [`short_overrides_and_long_values`] alone, with the relationship to the core properties as the last part: three entries.
fn short_overrides_with_core_target() -> Vec<u8> {
    short_overrides_and_long_values(0, Last::CoreTarget)
}

/// The worst list of entries with [`short_overrides_and_long_values`], the core properties part as the last part: as many entries as the limit allows.
fn entries_and_short_overrides_with_core_properties() -> Vec<u8> {
    short_overrides_and_long_values(Limits::default().max_entries - 3, Last::CoreProperties)
}

/// The worst list of entries with [`short_overrides_and_long_values`], the relationship to the core properties as the last part: as many entries as the limit allows.
fn entries_and_short_overrides_with_core_target() -> Vec<u8> {
    short_overrides_and_long_values(Limits::default().max_entries - 3, Last::CoreTarget)
}

/// The digits of the names of [`many_namespace_names`]: 64 characters in the order of their codes, so that the names sort as their numbers do.
const DIGITS: &[u8; 64] = b"-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ_abcdefghijklmnopqrstuvwxyz";

/// A relationships part in UTF-8 that declares as many different namespace names as the node budget allows when `reserved` nodes stay for other parts. Each name is a line feed and three [`DIGITS`]. XML turns the line feed into a space, so bayan-xml's reader cannot point at such a name in the part's text but has to copy it: once for the start tag that declares it, and twice for its table of the part's namespaces, which it keeps until the part has been read. Fifty names stand on each empty element, which is in a namespace that bayan-opc does not know, so that the model keeps none of them. After every tenth element stands an ordinary relationship with values of one character, which the model does keep.
///
/// Those relationships are what makes the part heavy. When the reader gives its table back, hundreds of thousands of small pieces of memory are free again, but in stretches that end where a relationship's values lie, and no stretch is long enough for a long value. So the long values of the next parts take new memory, while most of this lies unused; without the relationships, the package takes about 30 MiB less. The names come in the [`emptiest`] order of the table's ordered map, which holds three names that come after all of these: the two that every document has, for the prefixes `xml` and `xmlns`, and the part's own.
fn many_namespace_names(budgets: &mut Budgets, reserved: usize) -> Vec<u8> {
    const NAMES: usize = 50;
    const ELEMENTS: usize = 10;
    const NODES: usize = ELEMENTS * (1 + NAMES) + 4;
    let groups = (budgets.nodes - reserved - 2) / NODES;
    let ranks = emptiest(groups * ELEMENTS * NAMES, 3);
    assert!(
        ranks.len() <= DIGITS.len().pow(3),
        "three digits are too few for {} names",
        ranks.len()
    );
    let digit = |number: usize| char::from(DIGITS[number % DIGITS.len()]);
    let mut text = format!("<Relationships xmlns=\"{RELATIONSHIPS}\">");
    for (group, ranks) in ranks.chunks(ELEMENTS * NAMES).enumerate() {
        for ranks in ranks.chunks(NAMES) {
            text.push_str("<a:a");
            for (prefix, rank) in ('a'..='z').chain('A'..='Z').zip(ranks) {
                let _ = write!(
                    text,
                    " xmlns:{prefix}=\"\n{}{}{}\"",
                    digit(rank / DIGITS.len().pow(2)),
                    digit(rank / DIGITS.len()),
                    digit(*rank)
                );
            }
            text.push_str("/>");
        }
        let _ = write!(
            text,
            "<Relationship Id=\"r{group}\" Type=\"t\" Target=\"x\"/>"
        );
    }
    text.push_str("</Relationships>");
    budgets.take(text.len(), 2 + groups * NODES);
    text.into_bytes()
}

/// A relationships part of `size` bytes, or one byte less, whose one relationship has a [`long_value`] as its target: six nodes.
fn long_target(random: &mut Random, budgets: &mut Budgets, size: usize) -> Vec<u8> {
    let head = format!(
        "<Relationships xmlns=\"{RELATIONSHIPS}\"><Relationship Id=\"l\" Type=\"t\" Target=\""
    );
    long_value(random, budgets, size, (&head, "\"/></Relationships>", 6))
}

/// The worst metadata, and with `parts` the heaviest package (the review of bayan-core#79). In this order, all stored: an empty content types stream; the relationship to the core properties; [`many_namespace_names`]; two relationships parts with a [`long_target`] each, the first of 400,000 bytes, the second of all the bytes that the core properties leave; `parts` parts without content, whose names are as long as the limit allows; and the core properties part, as large as the limit for one part allows, whose title comes in two runs, with an empty comment between them.
///
/// The title is the longest value and comes last, when everything else is in memory. The model puts its two runs together: to add the second, of one character, it moves the first to a place twice as large, so that for a moment both places are in use beside the part's text.
fn namespace_names_and_long_values(parts: usize) -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let content_types = format!("<Types xmlns=\"{CONTENT_TYPES}\"/>");
    budgets.take(content_types.len(), 2);
    zip.add_stored("[Content_Types].xml", content_types.as_bytes())
        .unwrap();
    let relationships = core_relationship(&mut budgets);
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    let names = many_namespace_names(&mut budgets, 2 * 6 + 7);
    zip.add_stored("_rels/names.rels", &names).unwrap();
    let core_size = budgets.part();
    let rest = budgets.bytes - core_size - 400_000;
    for (name, size) in [("_rels/a.rels", 400_000), ("_rels/b.rels", rest)] {
        let part = long_target(&mut random, &mut budgets, size);
        zip.add_stored(name, &part).unwrap();
    }
    for counter in 0..parts {
        let name = cjk_name(&mut random, counter, longest_name());
        zip.add_stored(&name, b"").unwrap();
    }
    let core = long_value(
        &mut random,
        &mut budgets,
        core_size,
        (
            &before_the_title(),
            "<!---->x</dc:title></cp:coreProperties>",
            7,
        ),
    );
    zip.add_stored("core.xml", &core).unwrap();
    zip.finish().unwrap()
}

/// The worst metadata: six entries.
fn namespace_names_with_core_properties() -> Vec<u8> {
    namespace_names_and_long_values(0)
}

/// The heaviest package: the worst metadata with as many entries as the limit allows.
fn entries_and_namespace_names_with_core_properties() -> Vec<u8> {
    namespace_names_and_long_values(Limits::default().max_entries - 6)
}

/// The heaviest package known that declares no unusual namespace names (the review of bayan-core#79), a guard for the time when a limit of their own stops [`many_namespace_names`]. In this order, all stored but for the copies: a content types stream of [`short_overrides`]; the relationship to the core properties; copies of [`ONE_RELATIONSHIP`] with the longest names, up to the limit for entries; relationships parts with a [`long_target`] each, of 400,000, 1,300,000 and about 2,100,000 bytes; and the core properties part, as large as the limit for one part allows, with a title and a subject in two runs each.
///
/// Every long value is longer than the one before, so that none fits where an earlier one was. The subject's length lies just between two bounds. It is longer than twice the title's first run, so it does not fit where the reader's copy of that run and the model's first place for it lay, side by side; with a shorter subject, the package takes about 4 MiB less. And it is a little shorter in memory than the part is in the file, 8 MiB: freeing the bytes of a part teaches glibc's allocator to take pieces up to that size from its heap (see [`short_overrides_and_long_values`]), so the subject moves inside the heap when its second run is added, and both places are in use for a moment; a longer one, which the system can move without a copy, takes about 8 MiB less.
fn entries_and_growing_values() -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let orphans = Limits::default().max_entries - 6;
    take_orphans(&mut budgets, orphans, &ONE_RELATIONSHIP);
    let content_types = short_overrides(&mut budgets, 6 + 3 * 6 + 11);
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    let relationships = core_relationship(&mut budgets);
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    add_orphans(&mut zip, &mut random, orphans, &ONE_RELATIONSHIP);
    let core_size = budgets.part();
    let rest = budgets.bytes - core_size - 1_700_000;
    for (name, size) in [
        ("_rels/a.rels", 400_000),
        ("_rels/b.rels", 1_300_000),
        ("_rels/c.rels", rest),
    ] {
        let part = long_target(&mut random, &mut budgets, size);
        zip.add_stored(name, &part).unwrap();
    }
    let head = format!(
        "{}{REFERENCE}{}<!---->{REFERENCE}{}</dc:title><dc:subject>",
        before_the_title(),
        random.cjk_text(1_360_000),
        random.cjk_text(75_000)
    );
    let core = long_value(
        &mut random,
        &mut budgets,
        core_size,
        (&head, "<!---->x</dc:subject></cp:coreProperties>", 11),
    );
    zip.add_stored("core.xml", &core).unwrap();
    zip.finish().unwrap()
}

/// `counter` as two CJK characters, the higher digit first in base 20,000, so that values that begin with it grow in the order they are written.
fn cjk_counter(counter: usize) -> String {
    [counter / 20_000, counter % 20_000]
        .into_iter()
        .map(|digit| char::from_u32(0x4E00 + u32::try_from(digit).unwrap()).unwrap())
        .collect()
}

/// The rank, among the values of a part, of the `counter`th value written: every sixth value is written after the five that follow it (ranks 1, 2, 3, 4, 5, 0, then 7, 8, 9, 10, 11, 6, and so on), so that the ranks stay distinct. See [`Values::fill`] for why.
fn rank(counter: usize) -> usize {
    let offset = match counter % 6 {
        5 => 0,
        position => position + 1,
    };
    counter / 6 * 6 + offset
}

/// A metadata part whose values are as long as a limit of their own allows: the content types stream with the longest part names, or a relationships part with the longest identifiers (CORE-011's review: the shapes of `v1`, rebuilt from bayan-core#49's description, and heavier). They were the heaviest metadata while the models kept several copies of these values, before bayan-core#28. Every element is followed by a line break, a run of white space that the model keeps as an item of its own between its entries: two bytes of the part and one node, for more memory than any other two bytes of these parts take (bayan-core#29 measured 1.6 MiB less without them).
struct Values {
    /// The part's start: the declaration of UTF-16 and the root's start tag.
    head: String,
    /// The root's end tag.
    tail: &'static str,
    /// An element, from its value and the spaces before its end.
    element: fn(&str, &str) -> String,
    /// How many CJK characters a value has.
    characters: usize,
    /// How many nodes an element takes.
    nodes: usize,
}

impl Values {
    /// Overrides that name parts with the longest names allowed, a slash and 341 CJK characters: 1,024 bytes in memory, three a character where the file takes two; the model kept four or five copies of each before bayan-core#28, and keeps one now. Four nodes each, with the line break after it.
    fn part_names() -> Self {
        Self {
            head: format!("{UTF16}<Types xmlns=\"{CONTENT_TYPES}\">"),
            tail: "</Types>",
            element: |name, spaces| {
                format!("<Override PartName=\"/{name}\" ContentType=\"a/b\"{spaces}/>\n")
            },
            characters: (longest_name() - 1) / 3,
            nodes: 4,
        }
    }

    /// Relationships whose identifiers are as long as an XML name may be, 85 CJK characters: 255 bytes in memory; the model kept three copies of each before bayan-core#28, and keeps one now. Five nodes each, with the line break after it.
    fn identifiers() -> Self {
        Self {
            head: format!("{UTF16}<Relationships xmlns=\"{RELATIONSHIPS}\">"),
            tail: "</Relationships>",
            element: |id, spaces| {
                format!("<Relationship Id=\"{id}\" Type=\"t\" Target=\"x\"{spaces}/>\n")
            },
            characters: Limits::default().max_xml_name_length / 3,
            nodes: 5,
        }
    }

    /// The part in UTF-16, which fills `size` bytes, or one byte less if `size` is odd, within the nodes left: as many elements as fit, the last one with the spaces that fill the rest before its end. Every value begins with a counter, [`cjk_counter`] of [`rank`], so that the values are distinct and the order in which the model's ordered map receives them is chosen. The map is the standard library's `BTreeMap`, whose nodes hold 11 entries: when a twelfth arrives in a full node, the node splits around its centre, one entry moves up to its parent, and the node keeps 5 or 6 entries, depending on where the new value lands, while a new node takes the others. In increasing order every new value lands at the end of the last node, so every node keeps 6; [`rank`] writes every sixth value after the five that follow it, so that every split of a leaf happens with the new value just right of the centre and the leaf keeps 5, the fewest a split can leave ([`emptiest`] does the same for the nodes above the leaves too). While the models kept several copies of the values, [`longest_names_and_identifiers`] took about 1.9 MiB less written in increasing order, which without the line breaks reproduced the figures of CORE-011's review, and about 4 MiB less in a random order (bayan-core#29).
    fn fill(&self, random: &mut Random, size: usize, budgets: &mut Budgets) -> Vec<u8> {
        let full = utf16_size(&(self.element)(&"中".repeat(self.characters), ""));
        let mut room = size - 2 - utf16_size(&self.head) - utf16_size(self.tail);
        let mut nodes = 2;
        let mut counter = 0;
        let mut text = self.head.clone();
        while room >= full && nodes + self.nodes <= budgets.nodes {
            room -= full;
            let last = room < full || nodes + 2 * self.nodes > budgets.nodes;
            let spaces = if last {
                " ".repeat(room / 2)
            } else {
                String::new()
            };
            room -= utf16_size(&spaces);
            let value = cjk_counter(rank(counter)) + &random.cjk_text(self.characters - 2);
            text.push_str(&(self.element)(&value, &spaces));
            nodes += self.nodes;
            counter += 1;
        }
        text.push_str(self.tail);
        let bytes = utf16(&text);
        budgets.take(bytes.len(), nodes);
        bytes
    }
}

/// A core properties part in UTF-16 that fills what is left of the size budget, or one byte less: a title that is one run of CJK characters beginning with a character reference, so that bayan-xml copies the run to resolve the reference while the model builds a copy of its own (CORE-011's review: the core properties of `v4`, rebuilt).
fn long_title(random: &mut Random, budgets: &mut Budgets) -> Vec<u8> {
    let head = format!(
        "{UTF16}<cp:coreProperties xmlns:cp=\"{CORE_PROPERTIES}\" xmlns:dc=\"{DUBLIN_CORE}\"><dc:title>&#x4E2D;"
    );
    let tail = "</dc:title></cp:coreProperties>";
    let characters = (budgets.part() - 2 - utf16_size(&head) - utf16_size(tail)) / 2;
    let bytes = utf16(&format!("{head}{}{tail}", random.cjk_text(characters)));
    budgets.take(bytes.len(), 5);
    bytes
}

/// The package relationships part with the core properties relationship alone, in UTF-8.
fn core_relationship(budgets: &mut Budgets) -> Vec<u8> {
    let bytes =
        format!("<Relationships xmlns=\"{RELATIONSHIPS}\">{CORE_RELATIONSHIP}</Relationships>")
            .into_bytes();
    budgets.take(bytes.len(), 6);
    bytes
}

/// The worst metadata before bayan-core#28 (CORE-011's review: `v1`), when the models kept several copies of each part name and identifier: a content types stream of 8 MiB with the longest CJK part names in UTF-16, then a relationships part with the longest CJK identifiers in UTF-16 that fills the rest of the size budget, both stored, with a line break after every element, which the models keep too. 127 MiB then.
fn longest_names_and_identifiers() -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let size = budgets.part();
    let content_types = Values::part_names().fill(&mut random, size, &mut budgets);
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    let size = budgets.part();
    let relationships = Values::identifiers().fill(&mut random, size, &mut budgets);
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    zip.finish().unwrap()
}

/// The worst with the core properties part as the last part before bayan-core#28 (CORE-011's review: `v4`): the same content types stream, the core properties relationship, then the core properties part with what is left of the size budget, one title in UTF-16 that begins with a character reference, all stored. 115 MiB then, with the core properties read (and 122 MiB, in this shape's lighter form, before bayan-core#61 made bayan-xml set aside less memory for a part in UTF-16).
fn longest_names_with_core_properties() -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let size = budgets.part();
    let content_types = Values::part_names().fill(&mut random, size, &mut budgets);
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    let relationships = core_relationship(&mut budgets);
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    let core = long_title(&mut random, &mut budgets);
    zip.add_stored("core.xml", &core).unwrap();
    zip.finish().unwrap()
}

/// The list of entries of [`entries_with_empty_parts`] with the metadata of [`longest_names_and_identifiers`] (CORE-011's review: `x-v1`): 9,998 empty relationships parts whose source parts do not exist, with the longest CJK names, then the stream and the relationships in what they left of the budgets, the relationships part last. 185 MiB before bayan-core#28, the heaviest package known then.
fn entries_and_longest_names_and_identifiers() -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let orphans = Limits::default().max_entries - 2;
    let size = budgets.part();
    take_orphans(&mut budgets, orphans, &EMPTY);
    let content_types = Values::part_names().fill(&mut random, size, &mut budgets);
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    add_orphans(&mut zip, &mut random, orphans, &EMPTY);
    let size = budgets.part();
    let relationships = Values::identifiers().fill(&mut random, size, &mut budgets);
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    zip.finish().unwrap()
}

/// The list of entries of [`entries_with_empty_parts`] with the metadata of [`longest_names_with_core_properties`] (CORE-011's review: `x-v4`): 9,997 empty relationships parts whose source parts do not exist, with the longest CJK names, then the metadata in what they left of the budgets. 182 MiB before bayan-core#28.
fn entries_and_longest_names_with_core_properties() -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let orphans = Limits::default().max_entries - 3;
    let size = budgets.part();
    take_orphans(&mut budgets, orphans, &EMPTY);
    let content_types = Values::part_names().fill(&mut random, size, &mut budgets);
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    add_orphans(&mut zip, &mut random, orphans, &EMPTY);
    let relationships = core_relationship(&mut budgets);
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    let core = long_title(&mut random, &mut budgets);
    zip.add_stored("core.xml", &core).unwrap();
    zip.finish().unwrap()
}

/// A name of `characters` characters: `counter`, then CJK characters (CORE-005's `segment`).
fn segment(random: &mut Random, counter: usize, characters: usize) -> String {
    let mut name = counter.to_string();
    let mut count = name.chars().count();
    while count < characters {
        name.push(random.cjk());
        count += 1;
    }
    name
}

/// CORE-005's heaviest content types stream for its nodes (`heavy_types`, its "stream A"): in UTF-16, as many overrides as fit into a part of 8 MiB, each naming a part of 341 characters, a counter and CJK characters. Returns the bytes and the nodes it takes.
fn heavy_types(random: &mut Random) -> (Vec<u8>, usize) {
    let limits = Limits::default();
    let head = format!("{UTF16}<Types xmlns=\"{CONTENT_TYPES}\">");
    let tail = "</Types>";
    let mut current = 2 + utf16_size(&head);
    let mut text = head;
    let mut nodes = 2;
    let mut count = 0;
    loop {
        let item = format!(
            "<Override PartName=\"/{}\" ContentType=\"a/b\"/>",
            segment(random, count, 341)
        );
        let item_size = utf16_size(&item);
        if current + item_size + 2 * tail.len() > limits.max_metadata_size
            || nodes + 3 > limits.max_xml_nodes
        {
            break;
        }
        current += item_size;
        text.push_str(&item);
        nodes += 3;
        count += 1;
    }
    text.push_str(tail);
    (utf16(&text), nodes)
}

/// A piece of one of CORE-005's parts.
#[derive(Clone, Copy)]
enum Piece {
    /// One relationship whose CJK target takes about this many bytes of the file.
    Target(usize),
    /// This many empty elements in the extension namespace, one node each.
    Elements(usize),
}

/// The bytes that `count` small items of `each` characters take in UTF-16 (CORE-005's `small`).
fn small(count: usize, each: usize) -> usize {
    count * each * 2
}

/// One of CORE-005's parts in UTF-16, with CJK text (its `document`): a relationships part in which the extension namespace is declared, with the core properties relationship first if `core`, or, if `title` is given, a core properties part whose title takes about that many bytes of the file; then `pieces` in order. Returns the bytes and the nodes it takes.
fn document(
    random: &mut Random,
    core: bool,
    title: Option<usize>,
    pieces: &[Piece],
) -> (Vec<u8>, usize) {
    let mut text = UTF16.to_owned();
    let mut nodes;
    let tail;
    if let Some(title) = title {
        let _ = write!(
            text,
            "<cp:coreProperties xmlns:cp=\"{CORE_PROPERTIES}\" xmlns:dc=\"{DUBLIN_CORE}\" xmlns:x=\"{EXTENSION}\">"
        );
        nodes = 4;
        if title > 0 {
            let _ = write!(text, "<dc:title>{}</dc:title>", random.cjk_text(title / 2));
            nodes += 2;
        }
        tail = "</cp:coreProperties>";
    } else {
        let _ = write!(
            text,
            "<Relationships xmlns=\"{RELATIONSHIPS}\" xmlns:x=\"{EXTENSION}\">"
        );
        nodes = 3;
        if core {
            text.push_str(CORE_RELATIONSHIP);
            nodes += 4;
        }
        tail = "</Relationships>";
    }
    for piece in pieces {
        match *piece {
            Piece::Target(bytes) => {
                let _ = write!(
                    text,
                    "<Relationship Id=\"a\" Type=\"t\" Target=\"{}\"/>",
                    random.cjk_text(bytes / 2)
                );
                nodes += 4;
            }
            Piece::Elements(count) => {
                text.push_str(&"<x:b/>".repeat(count));
                nodes += count;
            }
        }
    }
    text.push_str(tail);
    (utf16(&text), nodes)
}

/// What CORE-005's search left of the size budget, in bytes, and of the node budget, so that its parts stay within them.
const SLACK: (usize, usize) = (64 << 10, 16);

/// CORE-005's worst metadata while parts were parsed into trees (its search's `m2`, 149 MiB then): the heaviest stream, then a relationships part with an empty extension element for every node left and a CJK target in UTF-16 with the bytes left, both stored.
fn tree_metadata() -> Vec<u8> {
    let limits = Limits::default();
    let mut random = Random::new();
    let (content_types, used) = heavy_types(&mut random);
    let elements = limits.max_xml_nodes - used - 3 - 4 - SLACK.1;
    let target = (limits.max_metadata_total_size - content_types.len())
        .min(limits.max_metadata_size)
        - small(elements, 6)
        - SLACK.0;
    let (relationships, _) = document(
        &mut random,
        false,
        None,
        &[Piece::Elements(elements), Piece::Target(target)],
    );
    let mut zip = ZipWriter::new();
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    zip.add_stored("x.bin", b"x").unwrap();
    zip.finish().unwrap()
}

/// CORE-005's worst with the core properties part as the last part while parts were parsed into trees (its search's `c2`, 144 MiB then): the heaviest stream, the core properties relationship in UTF-16, then a core properties part with a CJK title in UTF-16 with the bytes left and an empty extension element for every node left, all stored.
fn tree_core_properties() -> Vec<u8> {
    let limits = Limits::default();
    let mut random = Random::new();
    let (content_types, used) = heavy_types(&mut random);
    let (relationships, relationships_nodes) = document(&mut random, true, None, &[]);
    let elements = limits.max_xml_nodes - used - relationships_nodes - 6 - SLACK.1;
    let title = (limits.max_metadata_total_size - content_types.len() - relationships.len())
        .min(limits.max_metadata_size)
        - small(elements, 6)
        - SLACK.0;
    let (core, _) = document(
        &mut random,
        false,
        Some(title),
        &[Piece::Elements(elements)],
    );
    let mut zip = ZipWriter::new();
    zip.add_stored("[Content_Types].xml", &content_types)
        .unwrap();
    zip.add_stored("_rels/.rels", &relationships).unwrap();
    zip.add_stored("core.xml", &core).unwrap();
    zip.add_stored("x.bin", b"x").unwrap();
    zip.finish().unwrap()
}

/// The content types stream of the last review of CORE-005 (`zz_orphans.rs`): in UTF-16, as many overrides as fit into a part of 8 MiB and the budgets, each naming a part of up to 1,024 bytes, a counter and CJK characters, deflated.
fn orphans_content_types(random: &mut Random, budgets: &mut Budgets) -> Vec<u8> {
    let head = format!("{UTF16}<Types xmlns=\"{CONTENT_TYPES}\">");
    let tail = "</Types>";
    let mut current = 2 + utf16_size(&head) + utf16_size(tail);
    let mut text = head;
    let mut nodes = 2;
    let mut count = 0;
    loop {
        let item = format!(
            "<Override PartName=\"/{}\" ContentType=\"a/b\"/>",
            cjk_name(random, count, longest_name() - 1)
        );
        let item_size = utf16_size(&item);
        if current + item_size > budgets.part() || nodes + 3 > budgets.nodes {
            break;
        }
        current += item_size;
        text.push_str(&item);
        nodes += 3;
        count += 1;
    }
    text.push_str(tail);
    let bytes = utf16(&text);
    budgets.take(bytes.len(), nodes);
    bytes
}

/// The last relationships part of the last review of CORE-005 (`last_rels`): in UTF-16, one relationship whose CJK target fills what is left of the size budget after `elements` empty extension elements.
fn last_relationships(random: &mut Random, budgets: &mut Budgets, elements: usize) -> Vec<u8> {
    let head = format!(
        "{UTF16}<Relationships xmlns=\"{RELATIONSHIPS}\" xmlns:x=\"u\"><Relationship Id=\"a\" Type=\"t\" Target=\""
    );
    let middle = "\"/>";
    let element = "<x:a/>";
    let tail = "</Relationships>";
    let fixed = 2
        + utf16_size(&head)
        + utf16_size(middle)
        + utf16_size(tail)
        + elements * utf16_size(element);
    let characters = (budgets.part() - fixed) / 2 - 4;
    let bytes = utf16(&format!(
        "{head}{}{middle}{}{tail}",
        random.cjk_text(characters),
        element.repeat(elements)
    ));
    budgets.take(bytes.len(), 3 + 4 + elements);
    bytes
}

/// The core properties part of the last review of CORE-005 (`last_core`): in UTF-16, a CJK title that fills what is left of the size budget after `elements` empty extension elements.
fn last_core_properties(random: &mut Random, budgets: &mut Budgets, elements: usize) -> Vec<u8> {
    let head = format!(
        "{UTF16}<cp:coreProperties xmlns:cp=\"{CORE_PROPERTIES}\" xmlns:dc=\"{DUBLIN_CORE}\" xmlns:x=\"u\"><dc:title>"
    );
    let middle = "</dc:title>";
    let element = "<x:a/>";
    let tail = "</cp:coreProperties>";
    let fixed = 2
        + utf16_size(&head)
        + utf16_size(middle)
        + utf16_size(tail)
        + elements * utf16_size(element);
    let characters = (budgets.part() - fixed) / 2 - 4;
    let bytes = utf16(&format!(
        "{head}{}{middle}{}{tail}",
        random.cjk_text(characters),
        element.repeat(elements)
    ));
    budgets.take(bytes.len(), 6 + elements);
    bytes
}

/// The list of entries of [`entries_with_empty_parts`] with CORE-005's worst metadata (its last review's `w5`, 207 MiB then): the content types stream of that review, 9,997 empty relationships parts whose source parts do not exist, with the longest CJK names, then a part and its relationships part, last, with one long CJK target and an empty extension element for every node left, all deflated.
fn entries_and_tree_metadata() -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let content_types = orphans_content_types(&mut random, &mut budgets);
    zip.add("[Content_Types].xml", &content_types).unwrap();
    let orphans = Limits::default().max_entries - 3;
    add_orphans(&mut zip, &mut random, orphans, &EMPTY);
    take_orphans(&mut budgets, orphans, &EMPTY);
    let elements = budgets.nodes - 7;
    zip.add("z", b"z").unwrap();
    let last = last_relationships(&mut random, &mut budgets, elements);
    zip.add("_rels/z.rels", &last).unwrap();
    zip.finish().unwrap()
}

/// The list of entries of [`entries_with_empty_parts`] with CORE-005's worst core properties (its last review's `c5`, 202 MiB then): the same content types stream and entries, the core properties relationship, then a core properties part with one long CJK title and an empty extension element for every node left, all deflated.
fn entries_and_tree_core_properties() -> Vec<u8> {
    let mut random = Random::new();
    let mut budgets = Budgets::full();
    let mut zip = ZipWriter::new();
    let content_types = orphans_content_types(&mut random, &mut budgets);
    zip.add("[Content_Types].xml", &content_types).unwrap();
    let orphans = Limits::default().max_entries - 3;
    add_orphans(&mut zip, &mut random, orphans, &EMPTY);
    take_orphans(&mut budgets, orphans, &EMPTY);
    let relationships = core_relationship(&mut budgets);
    zip.add("_rels/.rels", &relationships).unwrap();
    let elements = budgets.nodes - 6;
    let core = last_core_properties(&mut random, &mut budgets, elements);
    zip.add("core.xml", &core).unwrap();
    zip.finish().unwrap()
}
