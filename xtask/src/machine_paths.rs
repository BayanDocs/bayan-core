//! Keeps the build machine's folder names out of the engine's artifacts (PATH-REMAP).
//!
//! Rust records the path of a source file wherever code can report where it is, such as the place of a panic, and the engine's binaries keep those paths although the engine never prints a panic. Cargo compiles the crates it downloads where it keeps them, in its home folder (`~/.cargo/registry/src/…`), so the WebAssembly module and the C SDK's libraries carried the paths of serde_json's and serde_core's source files in the builder's home folder: the builder's account name, in a file that every visitor of the web app downloads, and different bytes from the same commit on every machine (bayan-web's WEB-002 report, finding 6 and follow-up F4; the security review of bayan-web#32). The workspace's own crates were never affected, because Cargo names their files relative to the workspace (`crates/bayan-engine/src/engine.rs`), and neither was the standard library, whose paths the Rust project already replaces with `/rustc/<commit>/…`.
//!
//! `cargo xtask sdk` and `cargo xtask wasm-package` therefore do two things:
//!
//! 1. They build the engine's library with rustc's `--remap-path-prefix` for each folder of the build machine that [`Kind`] lists, which replaces the folder at the start of every source path that rustc writes into its output with a fixed name such as `<cargo-home>` ([`remap_flags`]). Cargo's own `trim-paths` would do the same, but the pinned toolchain's Cargo offers it only on nightly. The flags must reach every crate compiled for the target, the dependencies too, so they travel in `CARGO_ENCODED_RUSTFLAGS`, which the artifact commands set only for their own builds of the library, after the flags that Cargo would otherwise take from the environment ([`rustflags`] says how they combine with every other source of compiler flags). Build scripts and procedural macros, which run on the build machine, are compiled without them, as before; the check below still covers what they write into an artifact.
//! 2. They read every file they package and fail if one still holds the path of one of those folders, whatever wrote it there: rustc, a linker or a later tool ([`check_artifact`]). The check reads the bytes as they are stored, and compares with either separator, as UTF-8 and as UTF-16, ignoring the case of ASCII letters and of no others ([`leaks`]).
//!
//! What this does not cover:
//!
//! - paths of other folders, such as the C compiler's or the system's (`/usr/lib/…`), which name tools, not the person who built, and the paths that the toolchain's own prebuilt libraries carry from the Rust project's machines, which are the same for everyone who uses that toolchain;
//! - on Windows, the 8.3 short name of a folder that is known by its long name, such as `C:\Users\RUNNER~1` for `C:\Users\runneradmin`, which Rust's standard library cannot work out without asking Windows itself (the other way round, a folder given by its short name is also looked for under its long name, as the file system resolves it);
//! - text inside compressed data, such as compressed debug sections (ELF's `SHF_COMPRESSED` or `.zdebug_*`, Mach-O's `__zdebug_*`), because the check reads the bytes as they are stored; none of the artifacts has such sections today;
//! - a folder's path written with letters outside ASCII in another case, or with doubled separators, as JSON, JavaScript and C escape a Windows path (`C:\\Users\\alice`); no file of the artifacts holds such text today;
//! - Cargo settings other than compiler flags: [`rustflags`] says which settings of a machine's own Cargo configuration still reach the artifacts.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// A folder of the build machine whose name must not reach the engine's artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The user's home folder, which holds the account name.
    Home,
    /// Cargo's home folder, where the crates from crates.io (`registry/src/`) and Git (`git/checkouts/`) are unpacked and compiled from.
    CargoHome,
    /// rustup's home folder, which holds the toolchains with the standard library.
    RustupHome,
    /// The checkout of bayan-core, the workspace.
    Checkout,
    /// Cargo's build folder (`build-dir`, the target folder unless configured otherwise), where build scripts write the code they generate.
    BuildDir,
}

impl Kind {
    /// How the check names the folder.
    pub const fn description(self) -> &'static str {
        match self {
            Self::Home => "the user's home folder",
            Self::CargoHome => "Cargo's home folder",
            Self::RustupHome => "rustup's home folder",
            Self::Checkout => "the checkout of bayan-core",
            Self::BuildDir => "Cargo's build folder",
        }
    }

    /// The fixed name that takes the folder's place in the artifacts. The angle brackets keep it from being taken for a real folder.
    pub const fn neutral(self) -> &'static str {
        match self {
            Self::Home => "<home>",
            Self::CargoHome => "<cargo-home>",
            Self::RustupHome => "<rustup-home>",
            Self::Checkout => "<checkout>",
            Self::BuildDir => "<build-dir>",
        }
    }
}

/// A folder of the build machine, with what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// What it is.
    pub kind: Kind,
    /// Where it is, as Cargo and rustc name it.
    pub path: PathBuf,
}

/// The folders of this machine to keep out of the artifacts: the user's home folder, Cargo's and rustup's homes, the checkout (`checkout`, where xtask runs Cargo) and Cargo's build folder (`build_dir`, from `cargo metadata`).
pub fn discover(checkout: &Path, build_dir: &Path) -> Vec<Folder> {
    folders_from(
        std::env::home_dir(),
        std::env::var_os("CARGO_HOME"),
        std::env::var_os("RUSTUP_HOME"),
        checkout,
        build_dir,
        |path| std::fs::canonicalize(path).ok(),
    )
}

/// The folders, from the home folder and the values of `CARGO_HOME` and `RUSTUP_HOME`, with `resolve` standing for the file system (`std::fs::canonicalize`).
///
/// Cargo and rustup find their homes as the `home` crate does: the variable, if it is set and not empty, taken from the folder where the program runs when it is relative (for the builds of the artifacts, the checkout), and otherwise `.cargo` or `.rustup` in the home folder. Each folder is listed as given and, if it differs, as the file system resolves it, in its plain form ([`plain_form`]), so that a home folder reached through a symbolic link or a junction, or given by its 8.3 short name on Windows, is found under both names. A folder without a name of its own, such as the root of the file system, is left out: looking for `/` would find every path.
fn folders_from(
    home: Option<PathBuf>,
    cargo_home: Option<OsString>,
    rustup_home: Option<OsString>,
    checkout: &Path,
    build_dir: &Path,
    resolve: impl Fn(&Path) -> Option<PathBuf>,
) -> Vec<Folder> {
    let home = home.filter(|path| !path.as_os_str().is_empty());
    let tool_home = |variable: Option<OsString>, default: &str| match variable
        .filter(|value| !value.is_empty())
    {
        // `join` keeps an absolute value as it is.
        Some(value) => Some(checkout.join(value)),
        None => home.as_ref().map(|home| home.join(default)),
    };
    let candidates = [
        (Kind::Home, home.clone()),
        (Kind::CargoHome, tool_home(cargo_home, ".cargo")),
        (Kind::RustupHome, tool_home(rustup_home, ".rustup")),
        (Kind::Checkout, Some(checkout.to_path_buf())),
        (Kind::BuildDir, Some(build_dir.to_path_buf())),
    ];
    let mut folders: Vec<Folder> = Vec::new();
    for (kind, path) in candidates {
        let Some(path) = path else {
            continue;
        };
        let resolved = resolve(&path)
            .map(|resolved| plain_form(&resolved))
            .filter(|resolved| *resolved != path);
        for path in std::iter::once(path).chain(resolved) {
            let named = path
                .components()
                .any(|component| matches!(component, Component::Normal(_)));
            if named && folders.iter().all(|folder| folder.path != path) {
                folders.push(Folder { kind, path });
            }
        }
    }
    folders
}

/// The plain form of an extended-length Windows path, the form that `std::fs::canonicalize` returns on Windows: `\\?\C:\…` becomes `C:\…`, and `\\?\UNC\server\share\…` becomes `\\server\share\…`, the forms in which Cargo, rustc and other tools write paths. Any other path stays as it is, also an extended-length one that has no plain form, such as `\\?\Volume{…}\…`. It works on the text, so that it does the same on every system and its tests run everywhere.
fn plain_form(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    let Some(rest) = text.strip_prefix(r"\\?\") else {
        return path.to_path_buf();
    };
    if let Some(share) = rest
        .get(..4)
        .filter(|unc| unc.eq_ignore_ascii_case(r"UNC\"))
        .and_then(|_| rest.get(4..))
    {
        return PathBuf::from(format!(r"\\{share}"));
    }
    let mut chars = rest.chars();
    let drive = chars
        .next()
        .is_some_and(|letter| letter.is_ascii_alphabetic())
        && chars.next() == Some(':')
        && matches!(chars.next(), None | Some('\\'));
    if drive {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

/// rustc's `--remap-path-prefix` for each folder, which replaces the folder at the start of a source path with its neutral name ([`Kind::neutral`]).
///
/// rustc applies the last mapping that matches a path, comparing whole folder names, so the mappings go from the folders with the fewest components to those with the most: a folder inside another, such as Cargo's home inside the home folder, comes later and wins for the paths inside it.
///
/// # Errors
///
/// Fails on a folder whose name is not Unicode text or holds the character 0x1F, which cannot travel in `CARGO_ENCODED_RUSTFLAGS`.
pub fn remap_flags(folders: &[Folder]) -> Result<Vec<String>, String> {
    let mut ordered: Vec<&Folder> = folders.iter().collect();
    // A stable sort, so folders of the same depth keep their order; they cannot hold one another.
    ordered.sort_by_key(|folder| folder.path.components().count());
    ordered
        .into_iter()
        .map(|folder| {
            let path = folder
                .path
                .to_str()
                .filter(|path| !path.contains('\u{1f}'))
                .ok_or_else(|| {
                    format!(
                        "{} ({}) cannot be remapped: Cargo passes compiler flags in CARGO_ENCODED_RUSTFLAGS, which takes only Unicode text without the character 0x1F",
                        folder.kind.description(),
                        folder.path.display()
                    )
                })?;
            Ok(format!(
                "--remap-path-prefix={path}={}",
                folder.kind.neutral()
            ))
        })
        .collect()
}

/// The value of `CARGO_ENCODED_RUSTFLAGS` for the artifact commands' builds of the engine's library: the flags that Cargo would take from the environment `env` (every variable as a name and a value), followed by `remap`.
///
/// Cargo takes compiler flags from exactly one source, the first it finds of `CARGO_ENCODED_RUSTFLAGS` (arguments separated by the character 0x1F; set but empty, it means no flags), `RUSTFLAGS` (arguments separated by spaces), the `rustflags` of the `[target.<triple>]` and `[target.'cfg(…)']` tables of its configuration, and the `rustflags` of its `[build]` table. Setting `CARGO_ENCODED_RUSTFLAGS` for these builds therefore keeps the flags of either variable, in front of the remapping, and makes Cargo read no `rustflags` from its configuration, which it never reads together with either variable anyway. Arguments that xtask passes after `cargo rustc … --` reach the engine's library on top of all of these, as before, and so do the settings of the release profile.
///
/// # Errors
///
/// Fails if neither variable is set and Cargo's configuration sets `rustflags` that these builds would then no longer apply, as far as xtask can see them: `CARGO_BUILD_RUSTFLAGS` and `CARGO_TARGET_<TRIPLE>_RUSTFLAGS` in `env`, and the repository's own Cargo configuration files (`configs`, each as its path relative to the root and its text). Neither the repository nor CI sets any. The `rustflags` of configuration files outside the repository, such as `~/.cargo/config.toml`, no longer apply to these builds, without a word; every other setting of those files, such as `[profile.release]`, a target's `linker` or `[env]`, and the `CARGO_PROFILE_*` variables still apply, as they always did, so a machine's own Cargo settings can still change the bytes that ship; a path of one of the folders that they bring back still fails the check.
pub fn rustflags(
    env: &[(String, String)],
    configs: &[(String, String)],
    remap: &[String],
) -> Result<String, String> {
    let variable = |name: &str| {
        env.iter()
            .find(|(variable, _)| variable == name)
            .map(|(_, value)| value.as_str())
    };
    let mut flags: Vec<String> = if let Some(encoded) = variable("CARGO_ENCODED_RUSTFLAGS") {
        if encoded.is_empty() {
            Vec::new()
        } else {
            encoded.split('\u{1f}').map(str::to_owned).collect()
        }
    } else if let Some(plain) = variable("RUSTFLAGS") {
        plain
            .split(' ')
            .map(str::trim)
            .filter(|arg| !arg.is_empty())
            .map(str::to_owned)
            .collect()
    } else {
        let mut dropped = Vec::new();
        for (name, value) in env {
            if name.starts_with("CARGO_")
                && name.ends_with("_RUSTFLAGS")
                && !value.trim().is_empty()
            {
                dropped.push(format!("the environment variable {name}"));
            }
        }
        for (path, text) in configs {
            for (location, args) in crate::flags::rustflags_settings(text)
                .map_err(|error| format!("{path}: {error}"))?
            {
                if !args.is_empty() {
                    dropped.push(format!("{path}: `rustflags` in {location}"));
                }
            }
        }
        if !dropped.is_empty() {
            return Err(format!(
                "the builds of the engine's artifacts pass their compiler flags in CARGO_ENCODED_RUSTFLAGS, so that rustc remaps the build machine's folders in every crate, and Cargo then reads no `rustflags` from its configuration. These would no longer apply to the artifacts:\n  {}\nPut those flags in RUSTFLAGS for the artifact command, which keeps them in front of the remapping, or teach xtask to carry them over (xtask/src/machine_paths.rs).",
                dropped.join("\n  ")
            ));
        }
        Vec::new()
    };
    flags.extend(remap.iter().cloned());
    Ok(flags.join("\u{1f}"))
}

/// The folders whose paths `bytes` holds, each with the number of times: as UTF-8 and as UTF-16 (little-endian), as Windows keeps some text, comparing ASCII letters in either case (letters outside ASCII must match exactly) and `/` and `\` as the same, as Windows and its tools write paths in either form. It reads the bytes as they are stored, so it cannot see into compressed data.
pub fn leaks<'a>(bytes: &[u8], folders: &'a [Folder]) -> Vec<(&'a Folder, usize)> {
    let text = normalized(bytes);
    let mut needles: Vec<(usize, Vec<u8>)> = Vec::new();
    for (index, folder) in folders.iter().enumerate() {
        let path = folder.path.to_string_lossy();
        needles.push((index, normalized(path.as_bytes())));
        let wide: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
        needles.push((index, normalized(&wide)));
    }
    // One pass over the bytes: only where a needle could begin are the needles compared.
    let mut first_bytes = [false; 256];
    for (_, needle) in &needles {
        if let Some(&first) = needle.first()
            && let Some(slot) = first_bytes.get_mut(usize::from(first))
        {
            *slot = true;
        }
    }
    let mut counts = vec![0_usize; folders.len()];
    for (at, &byte) in text.iter().enumerate() {
        if !first_bytes.get(usize::from(byte)).copied().unwrap_or(false) {
            continue;
        }
        let rest = text.get(at..).unwrap_or_default();
        for (index, needle) in &needles {
            if !needle.is_empty()
                && rest.starts_with(needle)
                && let Some(count) = counts.get_mut(*index)
            {
                *count += 1;
            }
        }
    }
    folders
        .iter()
        .zip(counts)
        .filter(|(_, count)| *count > 0)
        .collect()
}

/// `bytes` with ASCII capitals made small and `\` made `/`, the form in which [`leaks`] compares.
fn normalized(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .map(|&byte| {
            if byte == b'\\' {
                b'/'
            } else {
                byte.to_ascii_lowercase()
            }
        })
        .collect()
}

/// Reads every file of the artifact in `out`, named `artifact` in messages, and checks that none holds the path of one of `folders` ([`leaks`]). Returns a line that says what was checked.
///
/// # Errors
///
/// Fails if a file holds such a path, naming the artifact, each such file and the folders it holds, or if a file cannot be read.
pub fn check_artifact(artifact: &str, out: &Path, folders: &[Folder]) -> Result<String, String> {
    let mut files = Vec::new();
    collect_files(out, &mut files)?;
    let mut problems = Vec::new();
    for file in &files {
        let bytes = std::fs::read(file)
            .map_err(|error| format!("cannot read {}: {error}", file.display()))?;
        let found = leaks(&bytes, folders);
        if found.is_empty() {
            continue;
        }
        let names: Vec<String> = found
            .iter()
            .map(|(folder, count)| {
                format!(
                    "{} ({}) {count} {}",
                    folder.kind.description(),
                    folder.path.display(),
                    if *count == 1 { "time" } else { "times" }
                )
            })
            .collect();
        problems.push(format!(
            "{}: {}",
            relative_name(file, out),
            names.join(", ")
        ));
    }
    let mut kinds: Vec<&str> = Vec::new();
    for folder in folders {
        if !kinds.contains(&folder.kind.description()) {
            kinds.push(folder.kind.description());
        }
    }
    if problems.is_empty() {
        let last = kinds.pop().unwrap_or_default();
        let named = if kinds.is_empty() {
            last.to_owned()
        } else {
            format!("{} or {last}", kinds.join(", "))
        };
        Ok(format!(
            "{artifact}: none of its {} files holds a path into {named}",
            files.len()
        ))
    } else {
        Err(format!(
            "{artifact} in {} still holds absolute paths of the machine that built it, which must not ship (AGENTS.md, \"Engine artifacts\"):\n  {}\nFind what wrote them: rustc's --remap-path-prefix reaches only the source paths that rustc writes (xtask/src/machine_paths.rs).",
            out.display(),
            problems.join("\n  ")
        ))
    }
}

/// Every file below `folder`, sorted, so that the check reports in the same order everywhere.
fn collect_files(folder: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries: Vec<_> = std::fs::read_dir(folder)
        .map_err(|error| format!("cannot list {}: {error}", folder.display()))?
        .collect::<Result<_, _>>()
        .map_err(|error| format!("cannot list {}: {error}", folder.display()))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let kind = entry
            .file_type()
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        if kind.is_dir() {
            collect_files(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// The path of `file` relative to `folder`, with `/` between its parts on every system.
fn relative_name(file: &Path, folder: &Path) -> String {
    let relative = file.strip_prefix(folder).unwrap_or(file);
    let parts: Vec<String> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(kind: Kind, path: &str) -> Folder {
        Folder {
            kind,
            path: PathBuf::from(path),
        }
    }

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn config(text: &str) -> Vec<(String, String)> {
        vec![(".cargo/config.toml".to_owned(), text.to_owned())]
    }

    /// A scratch folder for one test, removed again at the end.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(test: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "bayan-xtask-machine-paths-{}-{test}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, relative: &str, bytes: &[u8]) {
            let path = self.0.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_most_specific_folder_is_mapped_last_because_rustc_applies_the_last_match() {
        let flags = remap_flags(&[
            folder(Kind::CargoHome, "/home/alice/.cargo"),
            folder(Kind::Checkout, "/home/alice/src/bayan-core"),
            folder(Kind::Home, "/home/alice"),
        ])
        .unwrap();
        assert_eq!(
            flags,
            [
                "--remap-path-prefix=/home/alice=<home>",
                "--remap-path-prefix=/home/alice/.cargo=<cargo-home>",
                "--remap-path-prefix=/home/alice/src/bayan-core=<checkout>",
            ]
        );
    }

    #[test]
    fn every_folder_has_its_own_neutral_name() {
        let flags = remap_flags(&[
            folder(Kind::Home, "/u"),
            folder(Kind::CargoHome, "/c/a/r/g/o"),
            folder(Kind::RustupHome, "/r/u/s/t/u/p"),
            folder(Kind::Checkout, "/c/h/e/c/k/o/u/t"),
            folder(Kind::BuildDir, "/b/u/i/l/d/d/i/r/x"),
        ])
        .unwrap();
        assert_eq!(
            flags,
            [
                "--remap-path-prefix=/u=<home>",
                "--remap-path-prefix=/c/a/r/g/o=<cargo-home>",
                "--remap-path-prefix=/r/u/s/t/u/p=<rustup-home>",
                "--remap-path-prefix=/c/h/e/c/k/o/u/t=<checkout>",
                "--remap-path-prefix=/b/u/i/l/d/d/i/r/x=<build-dir>",
            ]
        );
    }

    #[test]
    fn a_folder_that_cannot_travel_in_cargo_s_encoded_flags_is_refused() {
        // CARGO_ENCODED_RUSTFLAGS separates arguments with the character 0x1F, so a path holding it would become two arguments.
        let problem = remap_flags(&[folder(Kind::Home, "/home/a\u{1f}b")]).unwrap_err();
        assert!(problem.contains("the user's home folder"), "{problem}");
    }

    #[test]
    fn the_remapping_follows_the_flags_that_cargo_takes_from_the_environment() {
        let remap = [
            "--remap-path-prefix=/h=<home>".to_owned(),
            "--remap-path-prefix=/h/.cargo=<cargo-home>".to_owned(),
        ];
        let cases = [
            // Nothing set: only the remapping.
            (
                env(&[("PATH", "/usr/bin")]),
                "--remap-path-prefix=/h=<home>\u{1f}--remap-path-prefix=/h/.cargo=<cargo-home>",
            ),
            // CARGO_ENCODED_RUSTFLAGS comes first, and Cargo then ignores RUSTFLAGS.
            (
                env(&[
                    ("CARGO_ENCODED_RUSTFLAGS", "-C\u{1f}opt-level=2"),
                    ("RUSTFLAGS", "-C target-cpu=native"),
                ]),
                "-C\u{1f}opt-level=2\u{1f}--remap-path-prefix=/h=<home>\u{1f}--remap-path-prefix=/h/.cargo=<cargo-home>",
            ),
            // Set but empty, it still wins over RUSTFLAGS, with no flags of its own.
            (
                env(&[
                    ("CARGO_ENCODED_RUSTFLAGS", ""),
                    ("RUSTFLAGS", "-C target-cpu=native"),
                ]),
                "--remap-path-prefix=/h=<home>\u{1f}--remap-path-prefix=/h/.cargo=<cargo-home>",
            ),
            // RUSTFLAGS is split at spaces, as Cargo splits it.
            (
                env(&[("RUSTFLAGS", "  -C  target-cpu=x86-64-v2 ")]),
                "-C\u{1f}target-cpu=x86-64-v2\u{1f}--remap-path-prefix=/h=<home>\u{1f}--remap-path-prefix=/h/.cargo=<cargo-home>",
            ),
        ];
        for (environment, expected) in cases {
            assert_eq!(
                rustflags(&environment, &[], &remap).unwrap(),
                expected,
                "{environment:?}"
            );
        }
    }

    #[test]
    fn rustflags_from_cargo_s_configuration_that_the_artifact_builds_would_drop_stop_them() {
        let remap = ["--remap-path-prefix=/h=<home>".to_owned()];
        for (name, value) in [
            ("CARGO_BUILD_RUSTFLAGS", "-C target-cpu=native"),
            (
                "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS",
                "-C target-feature=+simd128",
            ),
        ] {
            let problem = rustflags(&env(&[(name, value)]), &[], &remap).unwrap_err();
            assert!(problem.contains(name), "{name}: {problem}");
        }
        let problem = rustflags(
            &[],
            &config("[target.wasm32-unknown-unknown]\nrustflags = [\"-C\", \"target-feature=+simd128\"]\n"),
            &remap,
        )
        .unwrap_err();
        assert!(
            problem
                .contains(".cargo/config.toml: `rustflags` in [target.'wasm32-unknown-unknown']"),
            "{problem}"
        );
        // The repository's own configuration sets none.
        assert_eq!(
            rustflags(
                &[],
                &config(include_str!("../../.cargo/config.toml")),
                &remap
            )
            .unwrap(),
            "--remap-path-prefix=/h=<home>"
        );
        // With RUSTFLAGS set, Cargo never reads them anyway, so nothing is dropped that a build used before.
        assert_eq!(
            rustflags(
                &env(&[
                    ("RUSTFLAGS", "-C debuginfo=1"),
                    ("CARGO_BUILD_RUSTFLAGS", "-C target-cpu=native")
                ]),
                &config("[build]\nrustflags = [\"-C\", \"target-cpu=native\"]\n"),
                &remap
            )
            .unwrap(),
            "-C\u{1f}debuginfo=1\u{1f}--remap-path-prefix=/h=<home>"
        );
    }

    #[test]
    fn cargo_s_and_rustup_s_homes_lie_in_the_home_folder_unless_the_environment_says_otherwise() {
        let checkout = Path::new("/work/bayan-core");
        let build = Path::new("/work/bayan-core/target");
        let found = folders_from(
            Some(PathBuf::from("/home/alice")),
            None,
            None,
            checkout,
            build,
            unresolved,
        );
        assert!(
            found.contains(&folder(Kind::Home, "/home/alice")),
            "{found:?}"
        );
        assert!(
            found.contains(&Folder {
                kind: Kind::CargoHome,
                path: Path::new("/home/alice").join(".cargo"),
            }),
            "{found:?}"
        );
        assert!(
            found.contains(&Folder {
                kind: Kind::RustupHome,
                path: Path::new("/home/alice").join(".rustup"),
            }),
            "{found:?}"
        );
        assert!(
            found.contains(&folder(Kind::Checkout, "/work/bayan-core")),
            "{found:?}"
        );
        assert!(
            found.contains(&folder(Kind::BuildDir, "/work/bayan-core/target")),
            "{found:?}"
        );

        // Set, the variables win; an empty one counts as unset, as for Cargo; a relative one lies in the folder where xtask runs Cargo, the checkout.
        let found = folders_from(
            Some(PathBuf::from("/home/alice")),
            Some(OsString::from("cargo-home")),
            Some(OsString::new()),
            checkout,
            build,
            unresolved,
        );
        assert!(
            found.contains(&Folder {
                kind: Kind::CargoHome,
                path: checkout.join("cargo-home"),
            }),
            "{found:?}"
        );
        assert!(
            found.contains(&Folder {
                kind: Kind::RustupHome,
                path: Path::new("/home/alice").join(".rustup"),
            }),
            "{found:?}"
        );
    }

    /// A file system that resolves no path, so that each folder is listed only as given.
    fn unresolved(_: &Path) -> Option<PathBuf> {
        None
    }

    #[test]
    fn windows_extended_length_paths_become_their_plain_form() {
        // What std::fs::canonicalize returns on Windows, and the form in which Cargo, rustc and other tools write the same folder.
        for (given, plain) in [
            (r"\\?\C:\Users\alice", r"C:\Users\alice"),
            (
                r"\\?\d:\a\bayan-core\bayan-core",
                r"d:\a\bayan-core\bayan-core",
            ),
            (r"\\?\C:\", r"C:\"),
            (
                r"\\?\UNC\server\share\home\alice",
                r"\\server\share\home\alice",
            ),
            (r"\\?\unc\server\share", r"\\server\share"),
            // Already plain, or with no plain form: as they are.
            (r"C:\Users\alice", r"C:\Users\alice"),
            ("/home/alice", "/home/alice"),
            (
                r"\\?\Volume{0123}\Users\alice",
                r"\\?\Volume{0123}\Users\alice",
            ),
        ] {
            assert_eq!(
                plain_form(Path::new(given)),
                PathBuf::from(plain),
                "{given}"
            );
        }
    }

    #[test]
    fn a_folder_is_also_listed_under_the_name_the_file_system_resolves_it_to() {
        // A home folder reached through a symbolic link, as the file system resolves it on Linux and macOS.
        let found = folders_from(
            Some(PathBuf::from("/home/alice")),
            None,
            None,
            Path::new("/work/bayan-core"),
            Path::new("/work/bayan-core/target"),
            |path| (path == Path::new("/home/alice")).then(|| PathBuf::from("/data/home/alice")),
        );
        assert!(
            found.contains(&folder(Kind::Home, "/home/alice")),
            "{found:?}"
        );
        assert!(
            found.contains(&folder(Kind::Home, "/data/home/alice")),
            "{found:?}"
        );
        // On Windows: a home folder given by its 8.3 short name resolves to its long name, in the extended-length form that std::fs::canonicalize gives there, which is listed in its plain form.
        let found = folders_from(
            Some(PathBuf::from(r"C:\Users\ALICE~1")),
            None,
            None,
            Path::new(r"D:\a\bayan-core\bayan-core"),
            Path::new(r"D:\a\bayan-core\bayan-core\target"),
            |path| {
                let text = path.to_str()?;
                Some(PathBuf::from(format!(
                    r"\\?\{}",
                    text.replace("ALICE~1", "alice")
                )))
            },
        );
        assert!(
            found.contains(&folder(Kind::Home, r"C:\Users\ALICE~1")),
            "{found:?}"
        );
        assert!(
            found.contains(&folder(Kind::Home, r"C:\Users\alice")),
            "{found:?}"
        );
        // A folder that resolves to itself, such as the checkout here, is listed once, and no extended-length form is listed.
        assert_eq!(
            found
                .iter()
                .filter(|item| item.kind == Kind::Checkout)
                .count(),
            1,
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .all(|item| !item.path.to_string_lossy().starts_with(r"\\?\")),
            "{found:?}"
        );
    }

    #[test]
    fn the_root_of_the_file_system_is_never_a_folder_to_look_for() {
        // Looking for `/` would find every path, so a home folder at the root is left out; the homes below it stay.
        let found = folders_from(
            Some(PathBuf::from("/")),
            None,
            None,
            Path::new("/work/bayan-core"),
            Path::new("/work/bayan-core/target"),
            unresolved,
        );
        assert!(
            found.iter().all(|item| item.kind != Kind::Home),
            "{found:?}"
        );
        assert!(
            found.contains(&Folder {
                kind: Kind::CargoHome,
                path: Path::new("/").join(".cargo"),
            }),
            "{found:?}"
        );
        let found = folders_from(
            None,
            None,
            None,
            Path::new("/work/bayan-core"),
            Path::new("/work/bayan-core/target"),
            unresolved,
        );
        assert!(
            found
                .iter()
                .all(|item| item.kind == Kind::Checkout || item.kind == Kind::BuildDir),
            "{found:?}"
        );
    }

    #[test]
    fn a_path_into_a_folder_is_found_and_counted_for_every_folder_it_lies_in() {
        let folders = [
            folder(Kind::Home, "/home/alice"),
            folder(Kind::CargoHome, "/home/alice/.cargo"),
            folder(Kind::Checkout, "/work/bayan-core"),
        ];
        let bytes = b"\0\0panicked at /home/alice/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde_json-1.0.157/src/de.rs\0/home/alice/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde_core-1.0.230/src/de/mod.rs";
        let found: Vec<(Kind, usize)> = leaks(bytes, &folders)
            .into_iter()
            .map(|(item, count)| (item.kind, count))
            .collect();
        assert_eq!(found, [(Kind::Home, 2), (Kind::CargoHome, 2)]);
    }

    #[test]
    fn a_file_with_only_neutral_relative_and_toolchain_paths_is_clean() {
        let folders = [
            folder(Kind::Home, "/home/alice"),
            folder(Kind::CargoHome, "/home/alice/.cargo"),
            folder(Kind::RustupHome, "/home/alice/.rustup"),
            folder(Kind::Checkout, "/home/alice/src/bayan-core"),
        ];
        let bytes = b"<cargo-home>/registry/src/index.crates.io-1949cf8c6b5b557f/serde_json-1.0.157/src/de.rs\0/rustc/20ddd01716a87c0fcf06ae4752d85a4abc15bcdf/library/core/src/panicking.rs\0crates/bayan-engine/src/engine.rs\0/home/bob/.cargo/registry";
        assert!(leaks(bytes, &folders).is_empty());
    }

    #[test]
    fn windows_spellings_and_utf16_text_are_found_too() {
        let folders = [folder(Kind::CargoHome, r"C:\Users\Alice\.cargo")];
        // Another letter case and the other separator, as the MSVC linker writes some paths into a PDB.
        let mut bytes = b"x c:/users/alice/.cargo/registry/src/x.rs y ".to_vec();
        // UTF-16, as Windows keeps text in some places.
        bytes.extend(
            r"C:\USERS\ALICE\.CARGO\registry"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        let found: Vec<(Kind, usize)> = leaks(&bytes, &folders)
            .into_iter()
            .map(|(item, count)| (item.kind, count))
            .collect();
        assert_eq!(found, [(Kind::CargoHome, 2)]);
    }

    #[test]
    fn the_check_names_the_artifact_each_file_and_the_folders_it_holds() {
        let scratch = Scratch::new("leak");
        scratch.file("README.md", b"# nothing here");
        scratch.file(
            "lib/static/libbayan_ffi.a",
            b"\0/home/alice/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/serde_json-1.0.157/src/de.rs\0",
        );
        let folders = [
            folder(Kind::Home, "/home/alice"),
            folder(Kind::CargoHome, "/home/alice/.cargo"),
        ];
        let problem = check_artifact("the C SDK", &scratch.0, &folders).unwrap_err();
        assert!(problem.contains("the C SDK"), "{problem}");
        assert!(problem.contains("lib/static/libbayan_ffi.a"), "{problem}");
        assert!(problem.contains("Cargo's home folder"), "{problem}");
        assert!(problem.contains("the user's home folder"), "{problem}");
        assert!(!problem.contains("README.md"), "{problem}");
    }

    #[test]
    fn a_clean_artifact_passes_and_says_how_many_files_were_read() {
        let scratch = Scratch::new("clean");
        scratch.file("README.md", b"# nothing here");
        scratch.file(
            "bayan_wasm_bg.wasm",
            b"\0asm<cargo-home>/registry/src/index.crates.io-1949cf8c6b5b557f/serde_json-1.0.157/src/de.rs",
        );
        let folders = [
            folder(Kind::Home, "/home/alice"),
            folder(Kind::CargoHome, "/home/alice/.cargo"),
        ];
        let line = check_artifact("the WebAssembly package", &scratch.0, &folders).unwrap();
        assert!(line.contains("2 files"), "{line}");
        assert!(line.contains("the WebAssembly package"), "{line}");
    }
}
