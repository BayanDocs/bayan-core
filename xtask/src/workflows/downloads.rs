//! The artifacts that one job of a workflow hands to another job of the same run (FU-36; threat T16 and residual risk 16 in the docs repository's `specs/threat-model.md`), checked in every workflow of this repository as bayan-web's tests check its own since FU-36 (bayan-web#28: `tests/unit/workflow-artifacts.test.ts` and `tests/unit/workflows.ts`).
//!
//! download-artifact finds an artifact by its name, and a later upload in the same run, by any job that holds the run's runtime token, can put another artifact under that name. So every `actions/download-artifact` step downloads by the ID that the artifact service gave the upload: upload-artifact's `artifact-id` output, passed on through an output of the producing job to the consuming job, which needs that job. The runs of a matrix job share one set of outputs, which GitHub combines, so a matrix job passes each run's ID in an output of its own, whose expression gives a value only in the run of one matrix value (`${{ matrix.<key> == '<value>' && steps.<id>.outputs.artifact-id || '' }}`), and exactly one run of the matrix has that value. Each download gives exactly one ID: download-artifact 8.0.2 drops the empty entries of a list of IDs and only warns about the IDs that it does not find, so a list could lose an artifact without failing. download-artifact downloads every artifact of the run when it is given an empty ID, and reads an ID with `parseInt`, which takes `12abc` for 12, so the consuming job's first step, its guard, stops the job unless the ID is a positive whole number, and nothing may skip that step, let the job go on after it failed or change how it runs ([`guard_problems`]). The step must not choose artifacts by name or pattern, or from another run or repository, through inputs that download-artifact reads in any letter case. GitHub finds an action's owner and repository whatever their letter case, so the actions are recognised in any letter case and with any path and ref, and fail on a ref that is not a full commit SHA; and a line that names download-artifact outside a step that the checks check, such as a `uses:` written as a block scalar, fails too ([`Report::unchecked`]).
//!
//! A guard runs in the runner's default shell, which is bash on Linux and macOS but PowerShell on Windows, so a guard that may run on Windows is one command of Node.js that both shells pass on unchanged ([`GUARD_PROGRAM`]), and the checks accept that form only exactly. They also accept, as bayan-web's tests do, a bash `case` that exits for `'' | 0* | *[!0-9]*`, the form of the shared workflows, which this repository's own workflows use only in jobs that run on Linux: PowerShell cannot read it, so on Windows it would fail the job, never pass it. Every other step that runs a script, in a workflow that downloads an artifact, names `shell: bash` (or `shell: pwsh` for a PowerShell script), so that none runs in the default shell by accident ([`Report::shells`]); the shared workflows ([`SHARED`]) keep their own form, which their own test checks.
//!
//! In every workflow, every step's `uses:` names an action of a GitHub repository in the one form in which the checks recognise one, `<owner>/<repository>[/<path>]@<ref>`, and no job calls another workflow ([`uses_problem`], [`Report::uses`]): a local action, a Docker image and a called workflow hold steps that no check reads, and GitHub's runner reads other spellings as actions that the checks would not recognise. Inputs (`with:`) are read in any letter case, as the action reads them. These are the rules that `.github/supply-chain/test_shared_workflows.py` applies to the shared workflows since FU-41 (bayan-web#30), applied here to every workflow of bayan-core at the orchestrator's direction.
//!
//! The workflows are read through [`strict::check`] first, which refuses every form that YAML parsers read otherwise than the outline of `workflows.rs`, and the mappings that the checks read must not repeat a key, also not in another letter case, which GitHub refuses too. Each check is also tested on broken examples (`downloads/tests.rs`).

use std::collections::BTreeSet;

use super::{Key, Node, block, items, jobs, keys, list, outline, script, split, strict, unquoted};

/// The workflows that every BayanDocs repository shares and that hand artifacts between their jobs. Their downloads are checked here as every other workflow's, but their steps keep the shells that all five repositories give them (the analysis jobs name bash through `defaults: run: shell:`, and CodeQL's upload jobs check the SARIF file's SHA-256 in the default shell), which `.github/supply-chain/test_shared_workflows.py` checks, so [`Report::shells`] leaves them out.
pub const SHARED: [&str; 2] = ["codeql.yml", "scorecard.yml"];

/// The program of a guard that runs the same in bash and in PowerShell, as `node -e '<program>' NAME…`: it fails, with an error annotation, unless each environment variable that the arguments name holds a positive whole number. It holds no quote of any kind and no backslash, so that the single quotes around it pass it on unchanged in both shells (in PowerShell, a single-quoted string is verbatim, and node.exe gets it back whole from the double quotes that PowerShell puts around an argument with spaces), and it builds its message from a regular expression's source, which needs no quotes. The step ends with node's exit code in both shells: bash runs the script with `-e`, and GitHub ends a PowerShell script with the last native command's exit code. A missing variable reads as undefined, which the expression tests as the text "undefined".
pub const GUARD_PROGRAM: &str = "for (const name of process.argv.slice(1)) if (!/^[1-9][0-9]*$/.test(process.env[name])) { console.log(/::error::This variable holds no artifact ID, which is a positive whole number: /.source + name); process.exitCode = 1 }";

const NOT_PINNED: &str = "is not pinned to a full commit SHA (40 lower-case hexadecimal digits)";

/// download-artifact's inputs that choose artifacts by name, or from another run or repository. The action reads its inputs in any letter case (`NAME:` is `name:`), so they are compared without it.
pub const REFUSED_INPUTS: [(&str, &str); 5] = [
    (
        "name",
        "downloads an artifact by its name, which a later upload in the same run can take over",
    ),
    (
        "pattern",
        "downloads the artifacts whose names match a pattern, which later uploads in the same run can take over",
    ),
    ("github-token", "downloads from another run or repository"),
    ("repository", "downloads from another repository"),
    ("run-id", "downloads from another run"),
];

/// The problem of `continue-on-error:` on a job whose first step is a guard.
pub const JOB_CONTINUES: &str =
    "it has continue-on-error:, with which a run can pass although the job failed";
/// The problem of an `if:` on a guard.
pub const GUARD_IF: &str = "its first step has an if: of its own, which can skip it";
/// The problem of `continue-on-error:` on a guard.
pub const GUARD_CONTINUES: &str =
    "its first step has continue-on-error:, with which the job goes on after the step failed";
/// The problem of a `shell:` on a guard.
pub const GUARD_SHELL: &str =
    "its first step has a shell: of its own, which can run something else than its script";
/// The problem of an `env:` from an expression that reaches a guard.
pub const ENV_FROM_EXPRESSION: &str = "an env: that reaches its first step comes from an expression, whose variables this reader cannot see";

/// The variables with which the guard's shell, or its program, runs other code first, or reads the script without running it: bash on Linux and macOS, and Node.js for a guard in the form of [`GUARD_PROGRAM`]. They are found in any letter case, because Windows, where the Node.js guards also run, reads the names of environment variables in any letter case: there an `env:` that sets `node_options` sets `NODE_OPTIONS` (the review of bayan-core#64). Comparing in ASCII's letter case is enough, because [`strict::check`] admits only ASCII letters, digits, `_` and `-` in a key's name, which leaves out the letters, such as `ſ` and `ı`, that some case tables map to ASCII ones.
pub const SHELL_VARIABLES: [(&str, &str); 3] = [
    (
        "BASH_ENV",
        "bash runs the file that it names before the script",
    ),
    (
        "SHELLOPTS",
        "bash reads the script without running it (noexec)",
    ),
    (
        "NODE_OPTIONS",
        "Node.js runs other code before the guard's program (--require, --import)",
    ),
];

/// The problem of a `defaults: run: shell:` of the job or the workflow.
pub fn default_shell(owner: &str) -> String {
    format!(
        "{owner} sets defaults: run: shell:, which can run something else than the first step's script"
    )
}

/// The problem of a variable of [`SHELL_VARIABLES`] in an `env:` that reaches a guard.
pub fn shell_variable_set(variable: &str) -> String {
    let effect = SHELL_VARIABLES
        .iter()
        .find(|(name, _)| *name == variable)
        .map_or("", |(_, effect)| effect);
    format!("{variable} is set in an env: that reaches its first step, with which {effect}")
}

/// The problem of a step's `uses:` that is a local action: `./` and `.\` name the checked-out files, `$/` the workflow's own repository.
pub const LOCAL_ACTION: &str = "is a local action, inside which no check looks";
/// The problem of a step's `uses:` that is a Docker image (`docker://`; GitHub runs it in lower case only, and the checks refuse it in any letter case, which only refuses more).
pub const DOCKER_IMAGE: &str = "is a Docker image, inside which no check looks";
/// The problem of a step's `uses:` that is not an action in the one form in which the checks recognise one.
pub const NOT_THE_FORM: &str = "is not <owner>/<repository>[/<path>]@<ref> with one / between its parts, the form in which the checks recognise an action";
/// The problem of a step's `uses:` with a part `.` or `..` in its name.
pub const DOT_PART: &str = "has a part . or .., which the runner keeps in the action's path, while the checks compare the path as written";
/// The problem of a step's `uses:` whose repository ends in `.git`.
pub const DOT_GIT: &str =
    "names its repository with .git at its end, which the checks do not take for the repository";

/// What the checks found in one workflow.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Every download-artifact step, as `<job>, step <number>` (from 1), with what is wrong with it.
    pub downloads: Vec<(String, Vec<String>)>,
    /// The lines, apart from blank lines and comments, that name download-artifact, in any letter case, outside a step that the checks check, as `line <number>: <line>`.
    pub unchecked: Vec<String>,
    /// In a workflow that downloads an artifact and that is not one of [`SHARED`], every step that runs a script, other than a guard, that does not name `shell: bash` (or `shell: pwsh`), as `<job>, step <number>: <problem>`.
    pub shells: Vec<String>,
    /// In every workflow, each job that calls another workflow (a `uses:` of the job's own), whose steps no check reads, and each step whose `uses:` [`uses_problem`] refuses, as `job <job>: …` and `job <job>, step <number>: <uses> <problem>`.
    pub uses: Vec<String>,
}

/// Why a step's `uses:` is not an action in the one form in which the checks recognise one, if it is not, as `.github/supply-chain/test_shared_workflows.py` (FU-41) refuses it in the shared workflows: a local action (`./`, `.\`, `$/`) or a Docker image (`docker://`, in any letter case), inside which no check looks; another spelling than `<owner>/<repository>[/<path>]@<ref>`, with one `/` between parts that are not empty and hold only ASCII letters, digits, `_`, `.` and `-`, an owner that does not begin with `.`, and a ref without white space or `@`, because GitHub's runner takes `\` for `/` and leaves empty parts out (`actions\download-artifact@…` runs download-artifact, which [`action_ref`] would not recognise); a part `.` or `..`, which the runner keeps in the action's path and joins to the action's folder without normalising it (`github/codeql-action/./init@…` runs CodeQL's init); and a repository whose name ends in `.git`, in any letter case, which nobody has shown how GitHub resolves.
fn uses_problem(uses: &str) -> Option<&'static str> {
    if uses.starts_with("./") || uses.starts_with(".\\") || uses.starts_with("$/") {
        return Some(LOCAL_ACTION);
    }
    if uses
        .get(..9)
        .is_some_and(|start| start.eq_ignore_ascii_case("docker://"))
    {
        return Some(DOCKER_IMAGE);
    }
    let Some((name, reference)) = uses.split_once('@') else {
        return Some(NOT_THE_FORM);
    };
    let parts: Vec<&str> = name.split('/').collect();
    let named = |part: &&str| {
        !part.is_empty()
            && part
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || "_.-".contains(character))
    };
    if parts.len() < 2
        || !parts.iter().all(named)
        || name.starts_with('.')
        || reference.is_empty()
        || reference.contains(|character: char| character == '@' || character.is_whitespace())
    {
        return Some(NOT_THE_FORM);
    }
    if parts.iter().any(|part| *part == "." || *part == "..") {
        return Some(DOT_PART);
    }
    if parts
        .get(1)
        .is_some_and(|repository| repository.to_ascii_lowercase().ends_with(".git"))
    {
        return Some(DOT_GIT);
    }
    None
}

/// A full commit SHA as pins write it: 40 hexadecimal digits in lower case.
fn is_full_sha(reference: &str) -> bool {
    reference.len() == 40
        && reference
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The value of the key `name` of a mapping.
fn get<'k, 'n, 'a>(mapping: &'k [Key<'n, 'a>], name: &str) -> Option<&'k Key<'n, 'a>> {
    mapping.iter().find(|key| key.name == name)
}

/// The input `name` (in lower case) that a step gives its action (below `with:`), in any letter case: the runner hands each input to the action as the environment variable `INPUT_<NAME>`, its name in upper case, so the action reads `Artifact-IDs:` as `artifact-ids:` (as `.github/supply-chain/test_shared_workflows.py` reads inputs since FU-41).
fn find_input<'k, 'n, 'a>(inputs: &'k [Key<'n, 'a>], name: &str) -> Option<&'k Key<'n, 'a>> {
    inputs
        .iter()
        .find(|key| key.name.eq_ignore_ascii_case(name))
}

/// Checks that no key of a mapping that the checks read stands in it twice, also not in another letter case: GitHub refuses two keys of a mapping that differ only in letter case (its runner's template reader keeps them in a set that ignores letter case, as the shared test says), YAML parsers refuse a repeated key or keep one of the two, and the outline would read the first. The strict reader admits only ASCII in a key's name, so ASCII's letter case is every letter case.
fn once(context: &str, mapping: &[Key<'_, '_>]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for key in mapping {
        if !seen.insert(key.name.to_ascii_lowercase()) {
            return Err(format!(
                "{context}, line {}: the key `{}` twice, in any letter case; this test cannot read it",
                key.number, key.name
            ));
        }
    }
    Ok(())
}

/// The keys below a key whose value must be a block of keys that stand once each ([`block`], [`once`]).
fn block_once<'n, 'a>(context: &str, key: &Key<'n, 'a>) -> Result<Vec<Key<'n, 'a>>, String> {
    let mapping = block(context, key)?;
    once(context, &mapping)?;
    Ok(mapping)
}

/// The ref of a step that uses an action of `repository` (an owner and a repository, in lower case): GitHub finds an action's owner and repository whatever their letter case, so they are compared without it, and any path in the repository and any ref count; `None` when the step uses another action or none.
fn action_ref(step: &[Key<'_, '_>], repository: &str) -> Option<String> {
    let uses = unquoted(get(step, "uses")?.value);
    let (action, reference) = uses.split_once('@')?;
    let mut parts = action.splitn(3, '/');
    let owner = parts.next()?;
    let name = parts.next()?;
    if owner.is_empty() || name.is_empty() {
        return None;
    }
    format!("{owner}/{name}")
        .eq_ignore_ascii_case(repository)
        .then(|| reference.to_owned())
}

/// A reader of the expressions that the checks follow, which skips ASCII spaces where the expression allows white space.
struct Cursor<'e>(&'e str);

impl<'e> Cursor<'e> {
    fn eat(&mut self, text: &str) -> Option<()> {
        self.0 = self.0.strip_prefix(text)?;
        Some(())
    }

    fn spaces(&mut self) {
        self.0 = self.0.trim_start_matches(' ');
    }

    /// A name of a job, an output, a step or a matrix key: ASCII letters, digits, `_` and `-`.
    fn name(&mut self) -> Option<&'e str> {
        let end = self
            .0
            .find(|character: char| {
                !(character.is_ascii_alphanumeric() || character == '_' || character == '-')
            })
            .unwrap_or(self.0.len());
        let (name, rest) = (self.0.get(..end)?, self.0.get(end..)?);
        if name.is_empty() {
            return None;
        }
        self.0 = rest;
        Some(name)
    }

    /// The text up to the next `stop`, which it consumes.
    fn until(&mut self, stop: char) -> Option<&'e str> {
        let (text, rest) = self.0.split_once(stop)?;
        self.0 = rest;
        Some(text)
    }

    fn end(&self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

/// What a download's `artifact-ids` reads: `${{ needs.<job>.outputs.<output> }}`, or, one per run of the consuming job's matrix, `${{ needs.<job>.outputs[format('{0}<suffix>', matrix.<key>)] }}`.
enum Source<'e> {
    Plain {
        job: &'e str,
        output: &'e str,
    },
    PerRun {
        job: &'e str,
        suffix: &'e str,
        key: &'e str,
    },
}

fn source(expression: &str) -> Option<Source<'_>> {
    let mut cursor = Cursor(expression);
    cursor.eat("${{")?;
    cursor.spaces();
    cursor.eat("needs.")?;
    let job = cursor.name()?;
    cursor.eat(".outputs")?;
    if cursor.eat(".").is_some() {
        let output = cursor.name()?;
        cursor.spaces();
        cursor.eat("}}")?;
        cursor.end()?;
        return Some(Source::Plain { job, output });
    }
    cursor.eat("[")?;
    cursor.spaces();
    cursor.eat("format(")?;
    cursor.spaces();
    cursor.eat("'{0}")?;
    let suffix = cursor.until('\'')?;
    if !suffix
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
    {
        return None;
    }
    cursor.spaces();
    cursor.eat(",")?;
    cursor.spaces();
    cursor.eat("matrix.")?;
    let key = cursor.name()?;
    cursor.spaces();
    cursor.eat(")")?;
    cursor.spaces();
    cursor.eat("]")?;
    cursor.spaces();
    cursor.eat("}}")?;
    cursor.end()?;
    Some(Source::PerRun { job, suffix, key })
}

/// The step whose `artifact-id` an output of a job without a matrix passes on: `${{ steps.<id>.outputs.artifact-id }}`.
fn plain_step(expression: &str) -> Option<&str> {
    let mut cursor = Cursor(expression);
    cursor.eat("${{")?;
    cursor.spaces();
    cursor.eat("steps.")?;
    let step = cursor.name()?;
    cursor.eat(".outputs.artifact-id")?;
    cursor.spaces();
    cursor.eat("}}")?;
    cursor.end()?;
    Some(step)
}

/// The matrix key, its value and the step of an output of a matrix job that only one value's run sets: `${{ matrix.<key> == '<value>' && steps.<id>.outputs.artifact-id || '' }}`.
fn per_run_step(expression: &str) -> Option<(&str, &str, &str)> {
    let mut cursor = Cursor(expression);
    cursor.eat("${{")?;
    cursor.spaces();
    cursor.eat("matrix.")?;
    let key = cursor.name()?;
    cursor.spaces();
    cursor.eat("==")?;
    cursor.spaces();
    cursor.eat("'")?;
    let value = cursor.until('\'')?;
    cursor.spaces();
    cursor.eat("&&")?;
    cursor.spaces();
    cursor.eat("steps.")?;
    let step = cursor.name()?;
    cursor.eat(".outputs.artifact-id")?;
    cursor.spaces();
    cursor.eat("||")?;
    cursor.spaces();
    cursor.eat("''")?;
    cursor.spaces();
    cursor.eat("}}")?;
    cursor.end()?;
    Some((key, value, step))
}

/// The runs of a job's matrix.
enum Matrix {
    /// The job has no matrix.
    None,
    /// Its runs, each with its values by key.
    Runs(Vec<Vec<(String, String)>>),
    /// Why this test cannot tell its runs.
    Unknown(&'static str),
}

/// The runs of a job's matrix: the combinations of its lists, or, for a matrix of `include:` entries only, one run per entry. This test does not model `exclude:`, a matrix with both lists and `include:`, or a value from an expression, and cannot tell the runs of such a matrix.
fn matrix_runs(context: &str, job: &[Key<'_, '_>]) -> Result<Matrix, String> {
    let Some(strategy) = get(job, "strategy") else {
        return Ok(Matrix::None);
    };
    let Some(matrix) = block_once(context, strategy)?
        .into_iter()
        .find(|key| key.name == "matrix")
    else {
        return Ok(Matrix::None);
    };
    let mut lists = Vec::new();
    let mut entries = Vec::new();
    for key in block_once(context, &matrix)? {
        match key.name {
            "exclude" => return Ok(Matrix::Unknown("its matrix has exclude:")),
            "include" => {
                if !key.value.is_empty() {
                    return Ok(Matrix::Unknown(
                        "its matrix's include: comes from an expression",
                    ));
                }
                for entry in items(context, key.below)? {
                    once(context, &entry)?;
                    entries.push(
                        entry
                            .iter()
                            .map(|key| (key.name.to_owned(), unquoted(key.value)))
                            .collect::<Vec<_>>(),
                    );
                }
            }
            name => lists.push((
                name.to_owned(),
                list(context, &key)?
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )),
        }
    }
    let values = lists
        .iter()
        .flat_map(|(_, values)| values)
        .chain(entries.iter().flatten().map(|(_, value)| value));
    if values.clone().any(|value| value.contains("${{")) {
        return Ok(Matrix::Unknown(
            "a value of its matrix comes from an expression",
        ));
    }
    match (lists.is_empty(), entries.is_empty()) {
        (true, true) => Ok(Matrix::Unknown("its matrix is empty")),
        (false, false) => Ok(Matrix::Unknown(
            "its matrix has both lists and include:, whose runs this test does not model",
        )),
        (true, false) => Ok(Matrix::Runs(entries)),
        (false, true) => {
            let mut runs: Vec<Vec<(String, String)>> = vec![Vec::new()];
            for (name, values) in &lists {
                runs = runs
                    .iter()
                    .flat_map(|run| {
                        values.iter().map(move |value| {
                            let mut run = run.clone();
                            run.push((name.clone(), value.clone()));
                            run
                        })
                    })
                    .collect();
            }
            Ok(Matrix::Runs(runs))
        }
    }
}

/// The value of `key` in a run, if the run has the key.
fn run_value<'r>(run: &'r [(String, String)], key: &str) -> Option<&'r str> {
    run.iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

/// The steps of a job, each as its item in the outline and its keys, which stand once each.
fn steps_of<'n, 'a>(
    context: &str,
    job: &[Key<'n, 'a>],
) -> Result<Vec<(&'n Node<'a>, Vec<Key<'n, 'a>>)>, String> {
    let Some(steps) = get(job, "steps") else {
        return Ok(Vec::new());
    };
    if !steps.value.is_empty() || steps.below.is_empty() {
        return Err(format!(
            "{context}, line {}: `steps:` must open a block of items below it; this test cannot read it",
            steps.number
        ));
    }
    let listed = items(context, steps.below)?;
    for step in &listed {
        once(context, step)?;
    }
    Ok(steps.below.iter().zip(listed).collect())
}

/// Why the output `output` of the job `producer` does not pass on the `artifact-id` of an upload-artifact step pinned to a full commit SHA, if it does not. In a job without a matrix the output must be `${{ steps.<id>.outputs.artifact-id }}`; in a matrix job, whose runs share one set of outputs, `${{ matrix.<key> == '<value>' && steps.<id>.outputs.artifact-id || '' }}`, with a value that exactly one run of its matrix has (in any letter case, as GitHub compares strings), and that is `only`, the reading run's own value, where the reader reads one output per run.
fn upload_problem(
    context: &str,
    producer: &str,
    job: &[Key<'_, '_>],
    output: &str,
    only: Option<&str>,
) -> Result<Option<String>, String> {
    let missing = || Ok(Some(format!("the job {producer} has no output {output}")));
    let Some(outputs) = get(job, "outputs") else {
        return missing();
    };
    let outputs = block_once(context, outputs)?;
    let Some(expression) = get(&outputs, output) else {
        return missing();
    };
    let expression = unquoted(expression.value);
    let id = match matrix_runs(context, job)? {
        Matrix::None => match plain_step(&expression) {
            Some(id) => id.to_owned(),
            None => {
                return Ok(Some(format!(
                    "the output {output} of the job {producer} is not the artifact-id output of one of its steps"
                )));
            }
        },
        Matrix::Unknown(why) => {
            return Ok(Some(format!(
                "the output {output} of the matrix job {producer} cannot be traced to one of its runs: {why}"
            )));
        }
        Matrix::Runs(runs) => {
            let alone = || {
                format!(
                    "the output {output} of the matrix job {producer} is not set by the run of its matrix value {} alone",
                    only.unwrap_or("(none read)")
                )
            };
            let Some((key, value, id)) = per_run_step(&expression) else {
                return Ok(Some(alone()));
            };
            if only.is_some_and(|only| only != value) {
                return Ok(Some(alone()));
            }
            let matching = runs
                .iter()
                .filter(|run| {
                    run_value(run, key).is_some_and(|run| run.eq_ignore_ascii_case(value))
                })
                .count();
            if matching != 1 {
                return Ok(Some(format!(
                    "the output {output} of the matrix job {producer} is set by {matching} runs of its matrix, not by exactly one ({key} {value})"
                )));
            }
            id.to_owned()
        }
    };
    let steps = steps_of(context, job)?;
    let Some((_, step)) = steps
        .iter()
        .find(|(_, step)| get(step, "id").is_some_and(|key| unquoted(key.value) == id))
    else {
        return Ok(Some(format!("the job {producer} has no step {id}")));
    };
    Ok(match action_ref(step, "actions/upload-artifact") {
        None => Some(format!(
            "the output {output} of the job {producer} does not come from actions/upload-artifact"
        )),
        Some(reference) if !is_full_sha(&reference) => Some(format!(
            "the output {output} of the job {producer} comes from an actions/upload-artifact step that {NOT_PINNED}"
        )),
        Some(_) => None,
    })
}

/// Whether `name` is the name of an environment variable as a guard of the form of [`GUARD_PROGRAM`] names it: an ASCII capital letter or `_`, then capital letters, digits and `_`.
fn is_variable_name(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_uppercase() || first == '_')
        && name.chars().all(|character| {
            character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_'
        })
}

/// Whether a script is exactly the one command `node -e '<GUARD_PROGRAM>' NAME…`, with `variable` among the names, each separated by one space.
fn runs_guard(script: &str, variable: &str) -> bool {
    let Some(names) = script
        .trim()
        .strip_prefix(&format!("node -e '{GUARD_PROGRAM}' "))
    else {
        return false;
    };
    let names: Vec<&str> = names.split(' ').collect();
    names.iter().all(|name| is_variable_name(name)) && names.contains(&variable)
}

/// Whether a bash script stops the job unless the variable holds a positive whole number: a `case "$<variable>" in` whose next line is `'' | 0* | *[!0-9]*)` and that runs `exit 1` before its `;;`, as the shared workflows' guards and bayan-web's tests write it.
fn stops_unless_number(script: &str, variable: &str) -> bool {
    let lines: Vec<&str> = script.lines().map(str::trim).collect();
    let opening = format!("case \"${variable}\" in");
    let Some(start) = lines.iter().position(|line| *line == opening) else {
        return false;
    };
    if lines.get(start + 1) != Some(&"'' | 0* | *[!0-9]*)") {
        return false;
    }
    let end = lines
        .iter()
        .skip(start)
        .position(|line| *line == ";;")
        .map_or(lines.len(), |at| start + at);
    lines
        .get(start + 2..end)
        .is_some_and(|between| between.contains(&"exit 1"))
}

/// Whether a job's first step reads `ids` into a variable of its own `env:` and stops the job unless that variable holds a positive whole number ([`runs_guard`], [`stops_unless_number`]).
fn first_step_checks(context: &str, first: &[Key<'_, '_>], ids: &str) -> Result<bool, String> {
    let (Some(env), Some(run)) = (get(first, "env"), get(first, "run")) else {
        return Ok(false);
    };
    if !env.value.is_empty() {
        return Ok(false);
    }
    let script = script(run);
    Ok(block_once(context, env)?
        .iter()
        .filter(|variable| unquoted(variable.value) == ids)
        .any(|variable| {
            runs_guard(&script, variable.name) || stops_unless_number(&script, variable.name)
        }))
}

/// Whether a value is a block scalar's indicator (`|` or `>`, with or without `-` or `+`).
fn is_block_scalar(value: &str) -> bool {
    value.starts_with(['|', '>'])
}

/// Whether any of `nodes` is, at any depth, a key `name` in any letter case, apart from the inputs that a step gives its action (below `with:`) and block scalars, which reach no shell. The value of a key `- key:` that starts an item is what stands further in than the key itself; what stands at its column are the item's other keys. The names that it looks for are those of [`SHELL_VARIABLES`], which Windows reads in any letter case, and `shell`, for which a match in another letter case can only refuse more.
fn sets_key(nodes: &[Node<'_>], name: &str) -> bool {
    nodes.iter().any(|node| {
        let (text, column) = match node.text.strip_prefix("- ") {
            Some(rest) => {
                let rest = rest.trim_start();
                (rest, node.indent + node.text.len() - rest.len())
            }
            None => (node.text, node.indent),
        };
        let Some((key, value)) = split(text) else {
            return sets_key(&node.children, name);
        };
        if key.eq_ignore_ascii_case(name) {
            return true;
        }
        let at = node
            .children
            .iter()
            .position(|child| child.indent <= column)
            .unwrap_or(node.children.len());
        let (value_nodes, siblings) = node.children.split_at(at);
        let skipped = key == "with" || is_block_scalar(value.trim());
        (!skipped && sets_key(value_nodes, name)) || sets_key(siblings, name)
    })
}

/// Whether a mapping, or anything below it, sets the key `name` in any letter case ([`sets_key`]).
fn mapping_sets_key(mapping: &[Key<'_, '_>], name: &str) -> bool {
    mapping.iter().any(|key| {
        key.name.eq_ignore_ascii_case(name)
            || (key.name != "with" && !is_block_scalar(key.value) && sets_key(key.below, name))
    })
}

/// What can keep a job's first step, its guard, from stopping the job, apart from GitHub skipping the job: `continue-on-error:` on the job lets a run pass although the job failed; an `if:` of the step's own can skip it, and its `continue-on-error:` lets the job go on after it failed; a `shell:` of its own, or the job's or the workflow's `defaults: run: shell:`, can run something else than its script; and a variable of [`SHELL_VARIABLES`], in any letter case, in an `env:` that reaches it (the workflow's, or any in the job but an action's inputs: its own, its steps', its container's) makes bash or Node.js run other code first, or bash read the script without running it. An `env:` that reaches it and comes from an expression (the workflow's, the job's, the step's or the container's) hides its variables from this reader.
fn guard_problems(
    context: &str,
    workflow: &[Key<'_, '_>],
    job: &[Key<'_, '_>],
    first: &[Key<'_, '_>],
) -> Result<Vec<String>, String> {
    let mut problems = Vec::new();
    if get(job, "continue-on-error").is_some() {
        problems.push(JOB_CONTINUES.to_owned());
    }
    for (key, problem) in [
        ("if", GUARD_IF),
        ("continue-on-error", GUARD_CONTINUES),
        ("shell", GUARD_SHELL),
    ] {
        if get(first, key).is_some() {
            problems.push(problem.to_owned());
        }
    }
    for (mapping, owner) in [(job, "the job"), (workflow, "the workflow")] {
        if get(mapping, "defaults").is_some_and(|defaults| sets_key(defaults.below, "shell")) {
            problems.push(default_shell(owner));
        }
    }
    let workflow_env = get(workflow, "env");
    let workflow_variables = match workflow_env {
        Some(env) if env.value.is_empty() => block_once(context, env)?,
        _ => Vec::new(),
    };
    for (variable, _) in SHELL_VARIABLES {
        if workflow_variables
            .iter()
            .any(|key| key.name.eq_ignore_ascii_case(variable))
            || mapping_sets_key(job, variable)
        {
            problems.push(shell_variable_set(variable));
        }
    }
    let container_env = match get(job, "container") {
        Some(container) if container.value.is_empty() => block_once(context, container)?
            .into_iter()
            .find(|key| key.name == "env")
            .map(|env| env.value),
        _ => None,
    };
    let envs = [
        workflow_env.map(|env| env.value),
        get(job, "env").map(|env| env.value),
        get(first, "env").map(|env| env.value),
        container_env,
    ];
    if envs
        .iter()
        .flatten()
        .any(|value| !value.is_empty() && *value != "{}")
    {
        problems.push(ENV_FROM_EXPRESSION.to_owned());
    }
    Ok(problems)
}

/// The line numbers of a node and of every line below it.
fn lines_of(node: &Node<'_>, lines: &mut BTreeSet<usize>) {
    lines.insert(node.number);
    for child in &node.children {
        lines_of(child, lines);
    }
}

/// Checks the downloads of artifacts in one workflow, `file` being its file name in `.github/workflows/` (see the module's documentation): every download-artifact step must be pinned to a full commit SHA and give `artifact-ids`, read from exactly one output of a job it needs that passes on the `artifact-id` of an upload-artifact step pinned the same way, in a matrix job only in the run of one matrix value; the job's first step must stop it unless the ID is a positive whole number, with nothing that can skip that step, let the job go on after it failed or change how it runs; and the step must not choose artifacts by name or pattern, or from another run or repository. Also every line that names download-artifact outside such a step; in a workflow that downloads and that is not one of [`SHARED`], every step that runs a script, other than a guard, that does not name `shell: bash` (or `shell: pwsh`); and every job that calls another workflow, and every step whose `uses:` [`uses_problem`] refuses.
///
/// # Errors
///
/// A workflow that this test cannot read: a line that [`strict::check`] refuses, a structure that the outline cannot read, or a key twice, in any letter case, in a mapping that the checks read.
pub fn check(file: &str, workflow: &str) -> Result<Report, String> {
    strict::check(workflow).map_err(|problem| format!("{file}, {problem}"))?;
    let outline = outline(workflow).map_err(|problem| format!("{file}, {problem}"))?;
    let top = keys(file, &outline)?;
    once(file, &top)?;
    let every = jobs(file, &outline)?;
    let mut report = Report::default();
    let mut checked = BTreeSet::new();
    for (job, keys_of_job) in &every {
        let context = format!("{file}, job `{job}`");
        once(&context, keys_of_job)?;
        let steps = steps_of(&context, keys_of_job)?;
        let first = steps
            .first()
            .map(|(_, step)| step.as_slice())
            .unwrap_or_default();
        if let Some(called) = get(keys_of_job, "uses") {
            report.uses.push(format!(
                "job {job}: it calls the workflow {}, whose steps no check reads",
                unquoted(called.value)
            ));
        }
        for (index, (_, step)) in steps.iter().enumerate() {
            let Some(uses) = get(step, "uses").map(|key| unquoted(key.value)) else {
                continue;
            };
            if let Some(problem) = uses_problem(&uses) {
                report
                    .uses
                    .push(format!("job {job}, step {}: {uses} {problem}", index + 1));
            }
        }
        let mut downloads = false;
        for (index, (node, step)) in steps.iter().enumerate() {
            let Some(reference) = action_ref(step, "actions/download-artifact") else {
                continue;
            };
            downloads = true;
            lines_of(node, &mut checked);
            let mut problems = Vec::new();
            if !is_full_sha(&reference) {
                problems.push(NOT_PINNED.to_owned());
            }
            let inputs = match get(step, "with") {
                Some(with) => block_once(&context, with)?,
                None => Vec::new(),
            };
            for (input, reason) in REFUSED_INPUTS {
                if find_input(&inputs, input).is_some() {
                    problems.push(format!("{reason} ({input}:)"));
                }
            }
            match find_input(&inputs, "artifact-ids").map(|key| unquoted(key.value)) {
                None => problems.push(
                    "gives no artifact-ids, so it downloads every artifact of the run".to_owned(),
                ),
                Some(ids) => {
                    problems.extend(id_problems(file, &every, job, keys_of_job, first, &ids)?);
                }
            }
            problems.extend(guard_problems(&context, &top, keys_of_job, first)?);
            report
                .downloads
                .push((format!("{job}, step {}", index + 1), problems));
        }
        // A job that downloads keeps its first step, the guard, in the default shell.
        for (index, (_, step)) in steps.iter().enumerate().skip(usize::from(downloads)) {
            shell_problem(job, index, step, &mut report.shells);
        }
    }
    if report.downloads.is_empty() || SHARED.contains(&file) {
        report.shells.clear();
    }
    for (index, line) in workflow.replace("\r\n", "\n").split('\n').enumerate() {
        let text = line.trim();
        if text.is_empty() || text.starts_with('#') || checked.contains(&(index + 1)) {
            continue;
        }
        if text.to_ascii_lowercase().contains("download-artifact") {
            report.unchecked.push(format!("line {}: {text}", index + 1));
        }
    }
    Ok(report)
}

/// What is wrong with a download's `artifact-ids`: it must be exactly one output of a job that `job` needs, which passes on the `artifact-id` of a pinned upload-artifact step ([`upload_problem`]), and the job's first step must stop it unless that ID is a positive whole number ([`first_step_checks`]).
fn id_problems(
    file: &str,
    every: &[(&str, Vec<Key<'_, '_>>)],
    job: &str,
    keys_of_job: &[Key<'_, '_>],
    first: &[Key<'_, '_>],
    ids: &str,
) -> Result<Vec<String>, String> {
    let context = format!("{file}, job `{job}`");
    let Some(source) = source(ids) else {
        return Ok(vec![format!("{ids} is not an output of a job it needs")]);
    };
    let (Source::Plain { job: producer, .. } | Source::PerRun { job: producer, .. }) = source;
    let needed = match get(keys_of_job, "needs") {
        Some(needs) => list(&context, needs)?,
        None => Vec::new(),
    };
    if !needed.contains(&producer) {
        return Ok(vec![format!(
            "{ids} is an output of the job {producer}, which it does not need"
        )]);
    }
    // The outputs that the download reads, each with the reading run's matrix value where it reads one per run.
    let reads: Vec<(String, Option<String>)> = match source {
        Source::Plain { output, .. } => vec![(output.to_owned(), None)],
        Source::PerRun { suffix, key, .. } => {
            let mut values: Vec<String> = Vec::new();
            if let Matrix::Runs(runs) = matrix_runs(&context, keys_of_job)? {
                for value in runs.iter().filter_map(|run| run_value(run, key)) {
                    if !values.iter().any(|known| known == value) {
                        values.push(value.to_owned());
                    }
                }
            }
            if values.is_empty() {
                return Ok(vec![format!(
                    "{ids} reads matrix.{key}, whose values this test cannot tell from its matrix"
                )]);
            }
            values
                .into_iter()
                .map(|value| (format!("{value}{suffix}"), Some(value)))
                .collect()
        }
    };
    let producing = every
        .iter()
        .find(|(name, _)| *name == producer)
        .map(|(_, keys)| keys.as_slice())
        .unwrap_or_default();
    let producer_context = format!("{file}, job `{producer}`");
    let mut problems = Vec::new();
    for (output, only) in &reads {
        if let Some(problem) = upload_problem(
            &producer_context,
            producer,
            producing,
            output,
            only.as_deref(),
        )? {
            problems.push(problem);
        }
    }
    if !first_step_checks(&context, first, ids)? {
        problems.push(format!(
            "its job's first step does not stop the job unless {ids} is a positive whole number"
        ));
    }
    Ok(problems)
}

/// Records why a step that runs a script does not name `shell: bash`, if it does not: without `shell:` it runs in the runner's default shell, PowerShell on Windows and bash without pipefail elsewhere; `shell: pwsh` is accepted for a PowerShell script.
fn shell_problem(job: &str, index: usize, step: &[Key<'_, '_>], problems: &mut Vec<String>) {
    if get(step, "run").is_none() {
        return;
    }
    let shell = get(step, "shell").map(|key| unquoted(key.value));
    match shell.as_deref() {
        Some("bash" | "pwsh") => {}
        Some(other) => problems.push(format!(
            "{job}, step {}: it names shell: {other}, where a step that is not a guard names bash, or pwsh for a PowerShell script",
            index + 1
        )),
        None => problems.push(format!(
            "{job}, step {}: it names no shell: bash, so it runs in the runner's default shell, PowerShell on Windows and bash without pipefail elsewhere",
            index + 1
        )),
    }
}

#[cfg(test)]
mod tests;
