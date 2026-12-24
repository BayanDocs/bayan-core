//! The checks of `downloads.rs`, and the strict reader they use, on broken examples: each rule must find what breaks it, so that a check that can no longer fail is noticed. The examples follow bayan-web's (bayan-web#28, `tests/unit/workflow-artifacts.test.ts`), with bayan-core's own cases added: a job without a matrix that reads the per-run outputs of a matrix job, a value that more than one run of a matrix has, guards in the form of [`GUARD_PROGRAM`], NODE_OPTIONS, inputs in another letter case, a key twice, and the steps' shells; and, since the review of bayan-core#64, the variables of [`SHELL_VARIABLES`] in any letter case, keys whose names are not ASCII, and every refusal that had no example: each kind of matrix whose runs the checks cannot tell, an output that is not an upload step's artifact-id or names a step that its job does not have, a job without a matrix that reads one output per run, and `steps:` that is not a block of items; and, at the orchestrator's direction after FU-41 (bayan-web#30), every `uses:` but an action of a GitHub repository in the one form that the checks recognise, a job that calls another workflow, inputs in any letter case, a key twice in another letter case, and a list at its key's indentation.

use super::*;

const SHA: &str = "9000827ccba6bdab643e8b6fd33ac0654aef8333";

/// `text` with `@SHA` replaced by a full commit SHA, each line `CASE <variable>` by a bash guard of the shared workflows' form for that variable, and each line `NODE <names>` by a guard in the form of [`GUARD_PROGRAM`], both at the indentation of a step's keys.
fn expand(text: &str) -> String {
    let mut out = String::new();
    for line in text
        .replace("@SHA", &format!("@{SHA}"))
        .split_inclusive('\n')
    {
        if let Some(variable) = line.trim().strip_prefix("CASE ") {
            out.push_str(&format!(
                "        run: |\n          case \"${variable}\" in\n            '' | 0* | *[!0-9]*)\n              exit 1\n              ;;\n          esac\n"
            ));
        } else if let Some(names) = line.trim().strip_prefix("NODE ") {
            out.push_str(&format!(
                "        run: |\n          node -e '{GUARD_PROGRAM}' {names}\n"
            ));
        } else {
            out.push_str(line);
        }
    }
    out
}

/// The problems of each download of a workflow, which this test must be able to read.
fn downloads(workflow: &str) -> Vec<(String, Vec<String>)> {
    check("scratch.yml", workflow)
        .unwrap_or_else(|problem| panic!("{problem}\n{workflow}"))
        .downloads
}

/// `text` with `lines` inserted after the one occurrence of `after`.
fn inserted(text: &str, after: &str, lines: &str) -> String {
    assert_eq!(text.matches(after).count(), 1, "exactly one {after:?}");
    text.replacen(after, &format!("{after}{lines}"), 1)
}

/// Downloads, good and broken: the job names say what each one shows.
const EXAMPLE: &str = r#"name: Example
jobs:
  build:
    runs-on: ubuntu-24.04
    outputs:
      artifact-id: ${{ steps.upload.outputs.artifact-id }}
      from-run: ${{ steps.record.outputs.artifact-id }}
      artifact-url: ${{ steps.upload.outputs.artifact-url }}
      from-nowhere: ${{ steps.missing.outputs.artifact-id }}
    steps:
      - run: echo build
        shell: bash
      - id: upload
        uses: actions/upload-artifact@SHA # v7.0.2
        with:
          name: package
      - id: record
        shell: bash
        run: echo "artifact-id=1" >> "$GITHUB_OUTPUT"
  good:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        CASE PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
  by-name:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          name: package
  by-pattern-from-another-run:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          pattern: pack*
          run-id: "12345"
          repository: someone/else
          github-token: ${{ github.token }}
  everything:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          path: all
  not-needed:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
  literal:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: "4711"
  a-list:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        CASE PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }},${{ needs.build.outputs.artifact-id }}
  not-an-upload:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.from-run }}
        CASE PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.from-run }}
  no-output:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.missing }}
        CASE PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.missing }}
  unchecked:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        run: echo "$PACKAGE"
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
  checked-later:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        CASE PACKAGE
  node-guard:
    needs: build
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-24.04, windows-latest]
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        NODE OTHER PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
  node-guard-of-another-variable:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        NODE OTHER
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
  node-guard-changed:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        run: |
          node -e 'process.exitCode = 0' PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
  node-guard-and-more:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-id }}
        NODE PACKAGE
          echo "PowerShell takes the exit code of this command"
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
  matrix-build:
    strategy:
      matrix:
        part: [one, two]
    runs-on: ubuntu-24.04
    outputs:
      one-artifact-id: ${{ matrix.part == 'one' && steps.upload.outputs.artifact-id || '' }}
      two-artifact-id: ${{ matrix.part == 'two' && steps.upload.outputs.artifact-id || '' }}
      three-artifact-id: ${{ matrix.part == 'one' && steps.upload.outputs.artifact-id || '' }}
      shared: ${{ steps.upload.outputs.artifact-id }}
    steps:
      - id: upload
        uses: actions/upload-artifact@SHA # v7.0.2
        with:
          name: part-${{ matrix.part }}
  matrix-use:
    needs: matrix-build
    strategy:
      matrix:
        part: [one, two]
    runs-on: ubuntu-24.04
    steps:
      - env:
          PART: ${{ needs.matrix-build.outputs[format('{0}-artifact-id', matrix.part)] }}
        CASE PART
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.matrix-build.outputs[format('{0}-artifact-id', matrix.part)] }}
  matrix-other-run:
    needs: matrix-build
    strategy:
      matrix:
        part: [one, three]
    runs-on: ubuntu-24.04
    steps:
      - env:
          PART: ${{ needs.matrix-build.outputs[format('{0}-artifact-id', matrix.part)] }}
        CASE PART
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.matrix-build.outputs[format('{0}-artifact-id', matrix.part)] }}
  matrix-shared:
    needs: matrix-build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PART: ${{ needs.matrix-build.outputs.shared }}
        CASE PART
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.matrix-build.outputs.shared }}
  fan-in:
    needs: [matrix-build, include-build]
    runs-on: ubuntu-24.04
    steps:
      - env:
          ONE: ${{ needs.matrix-build.outputs.one-artifact-id }}
          LINUX: ${{ needs.include-build.outputs.linux }}
        run: |
          case "$ONE" in
            '' | 0* | *[!0-9]*)
              exit 1
              ;;
          esac
          case "$LINUX" in
            '' | 0* | *[!0-9]*)
              exit 1
              ;;
          esac
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.matrix-build.outputs.one-artifact-id }}
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.include-build.outputs.linux }}
  include-build:
    strategy:
      matrix:
        include:
          - os: ubuntu-24.04
            platform: linux
          - os: windows-latest
            platform: windows
    runs-on: ${{ matrix.os }}
    outputs:
      linux: ${{ matrix.platform == 'linux' && steps.upload.outputs.artifact-id || '' }}
    steps:
      - id: upload
        uses: actions/upload-artifact@SHA # v7.0.2
        with:
          name: results-${{ matrix.platform }}
  cross-build:
    strategy:
      matrix:
        part: [one, two]
        os: [ubuntu-24.04, windows-latest]
    runs-on: ${{ matrix.os }}
    outputs:
      one-artifact-id: ${{ matrix.part == 'one' && steps.upload.outputs.artifact-id || '' }}
    steps:
      - id: upload
        uses: actions/upload-artifact@SHA # v7.0.2
        with:
          name: part-${{ matrix.part }}-${{ matrix.os }}
  cross-use:
    needs: cross-build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PART: ${{ needs.cross-build.outputs.one-artifact-id }}
        CASE PART
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.cross-build.outputs.one-artifact-id }}
  excluding-build:
    strategy:
      matrix:
        part: [one, two]
        exclude:
          - part: two
    runs-on: ubuntu-24.04
    outputs:
      one-artifact-id: ${{ matrix.part == 'one' && steps.upload.outputs.artifact-id || '' }}
    steps:
      - id: upload
        uses: actions/upload-artifact@SHA # v7.0.2
        with:
          name: part-${{ matrix.part }}
  excluding-use:
    needs: excluding-build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PART: ${{ needs.excluding-build.outputs.one-artifact-id }}
        CASE PART
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.excluding-build.outputs.one-artifact-id }}
  not-the-id:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.artifact-url }}
        CASE PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-url }}
  no-such-step:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PACKAGE: ${{ needs.build.outputs.from-nowhere }}
        CASE PACKAGE
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.from-nowhere }}
  per-run-without-matrix:
    needs: matrix-build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PART: ${{ needs.matrix-build.outputs[format('{0}-artifact-id', matrix.part)] }}
        CASE PART
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.matrix-build.outputs[format('{0}-artifact-id', matrix.part)] }}
"#;

#[test]
fn finds_every_download_that_is_not_by_the_id_of_a_needed_jobs_upload_or_whose_id_the_job_does_not_check_first()
 {
    let missing = "gives no artifact-ids, so it downloads every artifact of the run";
    let refused = |input: &str| {
        let (_, reason) = REFUSED_INPUTS
            .iter()
            .find(|(name, _)| *name == input)
            .unwrap();
        format!("{reason} ({input}:)")
    };
    let build_id = "${{ needs.build.outputs.artifact-id }}";
    let unchecked = format!(
        "its job's first step does not stop the job unless {build_id} is a positive whole number"
    );
    let expected: Vec<(String, Vec<String>)> = [
        ("good, step 2", vec![]),
        ("by-name, step 1", vec![refused("name"), missing.to_owned()]),
        (
            "by-pattern-from-another-run, step 1",
            vec![
                refused("pattern"),
                refused("github-token"),
                refused("repository"),
                refused("run-id"),
                missing.to_owned(),
            ],
        ),
        ("everything, step 1", vec![missing.to_owned()]),
        (
            "not-needed, step 1",
            vec![format!(
                "{build_id} is an output of the job build, which it does not need"
            )],
        ),
        (
            "literal, step 1",
            vec!["4711 is not an output of a job it needs".to_owned()],
        ),
        // One ID per download: download-artifact drops the empty entries of a list.
        (
            "a-list, step 2",
            vec![format!(
                "{build_id},{build_id} is not an output of a job it needs"
            )],
        ),
        (
            "not-an-upload, step 2",
            vec![
                "the output from-run of the job build does not come from actions/upload-artifact"
                    .to_owned(),
            ],
        ),
        (
            "no-output, step 2",
            vec!["the job build has no output missing".to_owned()],
        ),
        ("unchecked, step 2", vec![unchecked.clone()]),
        ("checked-later, step 1", vec![unchecked.clone()]),
        // The guard that runs the same in every shell checks the variable among the names that it is given.
        ("node-guard, step 2", vec![]),
        ("node-guard-of-another-variable, step 2", vec![unchecked.clone()]),
        ("node-guard-changed, step 2", vec![unchecked.clone()]),
        // In PowerShell, a later command would decide the step's exit code.
        ("node-guard-and-more, step 2", vec![unchecked.clone()]),
        ("matrix-use, step 2", vec![]),
        // The run of "three" reads an output that the run of "one" sets.
        (
            "matrix-other-run, step 2",
            vec!["the output three-artifact-id of the matrix job matrix-build is not set by the run of its matrix value three alone".to_owned()],
        ),
        // A matrix job's runs share one set of outputs: an output that every run sets belongs to none of them.
        (
            "matrix-shared, step 2",
            vec!["the output shared of the matrix job matrix-build is not set by the run of its matrix value (none read) alone".to_owned()],
        ),
        // A job without a matrix may read the outputs that one run each of a matrix job sets, of a matrix of lists or of include: entries.
        ("fan-in, step 2", vec![]),
        ("fan-in, step 3", vec![]),
        // Two runs have part one, so the later one's ID would replace the earlier one's.
        (
            "cross-use, step 2",
            vec!["the output one-artifact-id of the matrix job cross-build is set by 2 runs of its matrix, not by exactly one (part one)".to_owned()],
        ),
        (
            "excluding-use, step 2",
            vec!["the output one-artifact-id of the matrix job excluding-build cannot be traced to one of its runs: its matrix has exclude:".to_owned()],
        ),
        // An output that passes on another output of the upload step than its artifact-id.
        (
            "not-the-id, step 2",
            vec!["the output artifact-url of the job build is not the artifact-id output of one of its steps".to_owned()],
        ),
        // An output that passes on the artifact-id of a step that its job does not have.
        (
            "no-such-step, step 2",
            vec!["the job build has no step missing".to_owned()],
        ),
        // A job without a matrix has no runs whose values could choose the outputs it reads.
        (
            "per-run-without-matrix, step 2",
            vec!["${{ needs.matrix-build.outputs[format('{0}-artifact-id', matrix.part)] }} reads matrix.part, whose values this test cannot tell from its matrix".to_owned()],
        ),
    ]
    .into_iter()
    .map(|(step, problems)| (step.to_owned(), problems))
    .collect();
    assert_eq!(downloads(&expand(EXAMPLE)), expected);
}

/// A matrix job whose matrix is the lines that replace `MATRIX`, and whose run of part one alone sets its output `one-artifact-id`, and a job without a matrix that downloads by that output.
const MATRIX_JOB: &str = r#"name: Example
jobs:
  build:
    strategy:
      matrix:
MATRIX
    runs-on: ubuntu-24.04
    outputs:
      one-artifact-id: ${{ matrix.part == 'one' && steps.upload.outputs.artifact-id || '' }}
    steps:
      - id: upload
        uses: actions/upload-artifact@SHA # v7.0.2
        with:
          name: part-${{ matrix.part }}
  use:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - env:
          PART: ${{ needs.build.outputs.one-artifact-id }}
        CASE PART
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.one-artifact-id }}
"#;

#[test]
fn finds_every_matrix_whose_runs_this_test_cannot_tell() {
    let with_matrix = |lines: &str| downloads(&expand(&MATRIX_JOB.replace("MATRIX\n", lines)));
    // The run of part one is the only one that sets the output, in a matrix of lists or of include: entries.
    for lines in [
        "        part: [one, two]\n",
        "        include:\n          - part: one\n          - part: two\n",
    ] {
        assert_eq!(
            with_matrix(lines),
            [("use, step 2".to_owned(), Vec::new())],
            "{lines}"
        );
    }
    // Runs that this test does not model, or that it cannot see, could set the output more than once, or never.
    for (lines, why) in [
        (
            "        part: [one, two]\n        include:\n          - part: three\n",
            "its matrix has both lists and include:, whose runs this test does not model",
        ),
        (
            "        part: ${{ fromJSON(vars.PARTS) }}\n",
            "a value of its matrix comes from an expression",
        ),
        (
            "        part:\n          - one\n          - ${{ vars.PART }}\n",
            "a value of its matrix comes from an expression",
        ),
        (
            "        include:\n          - part: one\n          - part: ${{ vars.PART }}\n",
            "a value of its matrix comes from an expression",
        ),
        (
            "        include: ${{ fromJSON(vars.RUNS) }}\n",
            "its matrix's include: comes from an expression",
        ),
        ("", "its matrix is empty"),
    ] {
        assert_eq!(
            with_matrix(lines),
            [(
                "use, step 2".to_owned(),
                vec![format!(
                    "the output one-artifact-id of the matrix job build cannot be traced to one of its runs: {why}"
                )]
            )],
            "{lines}"
        );
    }
}

#[test]
fn refuses_steps_that_are_not_a_block_of_items() {
    let steps =
        "    steps:\n      - id: upload\n        uses: actions/upload-artifact@SHA # v7.0.2\n";
    for replacement in [
        "    steps: []\n",
        "    steps: ${{ fromJSON(vars.STEPS) }}\n",
    ] {
        assert_eq!(GUARDED.matches(steps).count(), 1);
        let text = expand(&GUARDED.replace(steps, replacement));
        let problem = check("scratch.yml", &text).expect_err(replacement);
        assert_eq!(
            problem,
            "scratch.yml, job `build`, line 7: `steps:` must open a block of items below it; this test cannot read it",
            "{replacement}"
        );
    }
}

/// A job that downloads by the ID of a needed job's upload, behind a guard that stops it unless the ID is a positive whole number.
const GUARDED: &str = r#"name: Example
jobs:
  build:
    runs-on: ubuntu-24.04
    outputs:
      artifact-id: ${{ steps.upload.outputs.artifact-id }}
    steps:
      - id: upload
        uses: actions/upload-artifact@SHA # v7.0.2
  use:
    needs: build
    runs-on: ubuntu-24.04
    steps:
      - name: Stop unless the ID is a number
        env:
          ID: ${{ needs.build.outputs.artifact-id }}
        run: |
          case "$ID" in
            '' | 0* | *[!0-9]*)
              exit 1
              ;;
          esac
      - uses: actions/download-artifact@SHA # v8.0.2
        with:
          artifact-ids: ${{ needs.build.outputs.artifact-id }}
"#;

const GUARD_LINE: &str = "      - name: Stop unless the ID is a number\n";
const DOWNLOAD: &str = "      - uses: actions/download-artifact@SHA # v8.0.2\n        with:\n";

/// Where lines go into [`GUARDED`]: after the workflow's name, among the consuming job's keys, among its guard's keys, into its `env:`.
fn place(name: &str) -> String {
    match name {
        "workflow" => "name: Example\n".to_owned(),
        "job" => "    needs: build\n".to_owned(),
        "step" => GUARD_LINE.to_owned(),
        "env" => format!("{GUARD_LINE}        env:\n"),
        other => panic!("no place {other}"),
    }
}

/// [`GUARDED`] with its download step's first two lines replaced by `step`.
fn with_download(step: &str) -> String {
    expand(&GUARDED.replace(DOWNLOAD, step))
}

#[test]
fn recognises_the_actions_in_any_letter_case_and_with_any_ref_and_fails_on_a_ref_that_is_not_a_commit()
 {
    let by_name = format!(
        "{} (name:)",
        REFUSED_INPUTS
            .iter()
            .find(|(name, _)| *name == "name")
            .unwrap()
            .1
    );
    let use_step = |problems: Vec<String>| vec![("use, step 2".to_owned(), problems)];
    assert_eq!(downloads(&expand(GUARDED)), use_step(vec![]));
    for (spelling, expected) in [
        (
            format!("Actions/Download-Artifact@{SHA}"),
            vec![by_name.clone()],
        ),
        (
            format!("ACTIONS/download-artifact/sub/@{SHA}"),
            vec![by_name.clone()],
        ),
        (
            "actions/download-artifact@v8.0.2".to_owned(),
            vec![NOT_PINNED.to_owned(), by_name.clone()],
        ),
        (
            format!("actions/download-artifact@{}", SHA.to_uppercase()),
            vec![NOT_PINNED.to_owned(), by_name.clone()],
        ),
        (
            format!("\"actions/download-artifact@{SHA}\""),
            vec![by_name.clone()],
        ),
    ] {
        let text = with_download(&format!(
            "      - uses: {spelling}\n        with:\n          name: package\n"
        ));
        assert_eq!(downloads(&text), use_step(expected), "{spelling}");
    }
    // download-artifact reads its inputs in any letter case.
    for (input, refused) in [
        ("NAME", "name"),
        ("Pattern", "pattern"),
        ("GITHUB-TOKEN", "github-token"),
        ("Repository", "repository"),
        ("Run-Id", "run-id"),
    ] {
        let text = with_download(&format!(
            "      - uses: actions/download-artifact@{SHA}\n        with:\n          {input}: \"1\"\n"
        ));
        let reason = REFUSED_INPUTS
            .iter()
            .find(|(name, _)| *name == refused)
            .unwrap()
            .1;
        assert_eq!(
            downloads(&text),
            use_step(vec![format!("{reason} ({refused}:)")]),
            "{input}"
        );
    }
    // The input that the checks require, in another letter case, is the same input.
    let ids = "          artifact-ids: ${{ needs.build.outputs.artifact-id }}\n";
    assert_eq!(GUARDED.matches(ids).count(), 1);
    let other_case = expand(&GUARDED.replace(
        ids,
        "          Artifact-IDs: ${{ needs.build.outputs.artifact-id }}\n",
    ));
    assert_eq!(downloads(&other_case), use_step(vec![]));
    for (spelling, expected) in [
        (format!("Actions/Upload-Artifact@{SHA}"), vec![]),
        (
            "actions/upload-artifact@main".to_owned(),
            vec![format!(
                "the output artifact-id of the job build comes from an actions/upload-artifact step that {NOT_PINNED}"
            )],
        ),
    ] {
        let text = expand(&GUARDED.replace("actions/upload-artifact@SHA", &spelling));
        assert_eq!(downloads(&text), use_step(expected), "{spelling}");
    }
}

#[test]
fn refuses_every_uses_but_an_action_of_a_github_repository_in_the_recognised_form() {
    let uses = |text: &str| check("scratch.yml", text).unwrap().uses;
    let guarded = expand(GUARDED);
    let download = format!("      - uses: actions/download-artifact@{SHA} # v8.0.2\n");
    assert_eq!(guarded.matches(&download).count(), 1);
    let with_uses =
        |spelling: &str| guarded.replace(&download, &format!("      - uses: {spelling}\n"));
    assert_eq!(uses(&guarded), Vec::<String>::new());
    // GitHub finds an action's owner and repository in any letter case, and so do the checks; a part that only begins with a dot is a name like any other.
    for spelling in [
        format!("Actions/Download-Artifact@{SHA}"),
        format!("github/codeql-action/.github/init@{SHA}"),
    ] {
        assert_eq!(
            uses(&with_uses(&spelling)),
            Vec::<String>::new(),
            "{spelling}"
        );
    }
    for (spelling, problem) in [
        // ./ and .\ name the checked-out files, $/ the workflow's own repository.
        ("./.github/actions/download".to_owned(), LOCAL_ACTION),
        (".\\.github\\actions\\download".to_owned(), LOCAL_ACTION),
        ("$/.github/actions/download".to_owned(), LOCAL_ACTION),
        (
            "docker://docker.io/library/alpine:3.22".to_owned(),
            DOCKER_IMAGE,
        ),
        (
            "DOCKER://docker.io/library/alpine:3.22".to_owned(),
            DOCKER_IMAGE,
        ),
        // GitHub's runner takes \ for / and leaves empty parts out, so each of the first four runs download-artifact.
        (format!("actions\\download-artifact@{SHA}"), NOT_THE_FORM),
        (format!("actions//download-artifact@{SHA}"), NOT_THE_FORM),
        (format!("/actions/download-artifact@{SHA}"), NOT_THE_FORM),
        (format!("actions/download-artifact/@{SHA}"), NOT_THE_FORM),
        ("actions/download-artifact".to_owned(), NOT_THE_FORM),
        ("actions/download-artifact@".to_owned(), NOT_THE_FORM),
        // The reference, everything after the first @, holds no white space and no second @.
        (
            format!("actions/download-artifact@{SHA} v8.0.2"),
            NOT_THE_FORM,
        ),
        (
            format!("actions/download-artifact@{SHA}@v8.0.2"),
            NOT_THE_FORM,
        ),
        (format!("download-artifact@{SHA}"), NOT_THE_FORM),
        (format!(".actions/download-artifact@{SHA}"), NOT_THE_FORM),
        // The runner keeps . and .. in an action's path and joins it to the action's folder without normalising it, so the last three run CodeQL's init.
        (format!("actions/./download-artifact@{SHA}"), DOT_PART),
        (format!("github/codeql-action/./init@{SHA}"), DOT_PART),
        (format!("github/codeql-action/init/.@{SHA}"), DOT_PART),
        (
            format!("github/codeql-action/analyze/../init@{SHA}"),
            DOT_PART,
        ),
        (format!("actions/download-artifact.git@{SHA}"), DOT_GIT),
        (format!("actions/download-artifact.GIT@{SHA}"), DOT_GIT),
    ] {
        assert_eq!(
            uses(&with_uses(&spelling)),
            [format!("job use, step 2: {spelling} {problem}")],
            "{spelling}"
        );
    }
    // Such a spelling escapes the checks of downloads, which do not recognise it as download-artifact; this rule refuses it, and so does the search for lines that name download-artifact outside a step that the checks check.
    let by_name = with_download(&format!(
        "      - uses: actions\\download-artifact@{SHA}\n        with:\n          name: package\n"
    ));
    let report = check("scratch.yml", &by_name).unwrap();
    assert_eq!(report.downloads, Vec::new());
    assert_eq!(report.uses.len(), 1);
    assert_eq!(report.unchecked.len(), 1);
    // A job that calls another workflow, whose steps no check reads, local or not.
    for called in [
        "./.github/workflows/called.yml".to_owned(),
        format!("octo-org/example/.github/workflows/called.yml@{SHA}"),
    ] {
        let workflow = format!("name: Example\njobs:\n  called:\n    uses: {called}\n");
        assert_eq!(
            uses(&workflow),
            [format!(
                "job called: it calls the workflow {called}, whose steps no check reads"
            )]
        );
    }
}

#[test]
fn finds_a_line_that_names_download_artifact_outside_a_step_it_checks() {
    assert_eq!(
        check("scratch.yml", &expand(GUARDED)).unwrap().unchecked,
        Vec::<String>::new()
    );
    // A uses: written as a block scalar, which the reader does not take as the action, while GitHub runs it as one. (A folded block scalar, `>-`, the strict reader refuses outright.)
    let literal = with_download(&format!(
        "      - uses: |-\n          actions/download-artifact@{SHA}\n        with:\n          name: package\n"
    ));
    let report = check("scratch.yml", &literal).unwrap();
    assert_eq!(report.downloads, Vec::new());
    assert_eq!(
        report.unchecked,
        [format!("line 24: actions/download-artifact@{SHA}")]
    );
    // Anywhere else but in a comment, in the workflow or in a job.
    let elsewhere = inserted(
        &inserted(
            &expand(GUARDED),
            &place("workflow"),
            "env:\n  STEP: Actions/Download-Artifact # the one to use\n",
        ),
        &place("job"),
        "    env:\n      STEP: actions/DOWNLOAD-ARTIFACT\n    # actions/download-artifact in a comment\n",
    );
    assert_eq!(
        check("scratch.yml", &elsewhere).unwrap().unchecked,
        [
            "line 3: STEP: Actions/Download-Artifact # the one to use",
            "line 15: STEP: actions/DOWNLOAD-ARTIFACT",
        ]
    );
}

#[test]
fn finds_every_way_to_keep_a_guard_from_stopping_its_job() {
    // Each way: where its lines go, the lines, and the problem that the checks report.
    let breaks = [
        (
            "step",
            "        if: ${{ github.event_name == 'push' }}\n",
            GUARD_IF.to_owned(),
        ),
        (
            "step",
            "        continue-on-error: true\n",
            GUARD_CONTINUES.to_owned(),
        ),
        (
            "job",
            "    continue-on-error: ${{ github.event_name != 'push' }}\n",
            JOB_CONTINUES.to_owned(),
        ),
        ("step", "        shell: true {0}\n", GUARD_SHELL.to_owned()),
        (
            "job",
            "    defaults:\n      run:\n        shell: true {0}\n",
            default_shell("the job"),
        ),
        (
            "workflow",
            "defaults:\n  run:\n    shell: true {0}\n",
            default_shell("the workflow"),
        ),
        (
            "workflow",
            "env:\n  BASH_ENV: /etc/hostname\n",
            shell_variable_set("BASH_ENV"),
        ),
        (
            "job",
            "    env:\n      BASH_ENV: /etc/hostname\n",
            shell_variable_set("BASH_ENV"),
        ),
        (
            "env",
            "          SHELLOPTS: noexec\n",
            shell_variable_set("SHELLOPTS"),
        ),
        (
            "job",
            "    container:\n      image: ubuntu:24.04\n      env:\n        SHELLOPTS: noexec\n",
            shell_variable_set("SHELLOPTS"),
        ),
        // A guard in the form of GUARD_PROGRAM runs Node.js, which NODE_OPTIONS can make load other code first.
        (
            "job",
            "    env:\n      NODE_OPTIONS: --require /etc/hostname\n",
            shell_variable_set("NODE_OPTIONS"),
        ),
        (
            "workflow",
            "env:\n  NODE_OPTIONS: --require /etc/hostname\n",
            shell_variable_set("NODE_OPTIONS"),
        ),
        // Windows reads the names of environment variables in any letter case, and the Node.js guards also run there (the review of bayan-core#64): with this value, the guard's command passes an empty ID.
        (
            "job",
            "    env:\n      node_options: --import=data:text/javascript,process.exit(0)\n",
            shell_variable_set("NODE_OPTIONS"),
        ),
        (
            "env",
            "          Node_Options: --require /etc/hostname\n",
            shell_variable_set("NODE_OPTIONS"),
        ),
        (
            "workflow",
            "env:\n  bash_env: /etc/hostname\n",
            shell_variable_set("BASH_ENV"),
        ),
        (
            "job",
            "    container:\n      image: ubuntu:24.04\n      env:\n        Bash_Env: /etc/hostname\n",
            shell_variable_set("BASH_ENV"),
        ),
        (
            "env",
            "          shellopts: noexec\n",
            shell_variable_set("SHELLOPTS"),
        ),
        (
            "workflow",
            "env:\n  ShellOpts: noexec\n",
            shell_variable_set("SHELLOPTS"),
        ),
        (
            "job",
            "    env: ${{ fromJSON(vars.ENVIRONMENT) }}\n",
            ENV_FROM_EXPRESSION.to_owned(),
        ),
        (
            "workflow",
            "env: ${{ fromJSON(vars.ENVIRONMENT) }}\n",
            ENV_FROM_EXPRESSION.to_owned(),
        ),
    ];
    for (where_, lines, expected) in breaks {
        let text = inserted(&expand(GUARDED), &place(where_), lines);
        assert_eq!(
            downloads(&text),
            [("use, step 2".to_owned(), vec![expected])],
            "{lines}"
        );
    }
    // Settings that change nothing in how the guard runs: other variables (also those whose names hold one of the three) and defaults, and an action's inputs, which reach no shell.
    let mut harmless = expand(GUARDED);
    for (after, lines) in [
        (
            place("workflow"),
            "env:\n  OTHER: value\ndefaults:\n  run:\n    working-directory: src\n",
        ),
        (
            place("job"),
            "    env:\n      OTHER: value\n      MY_NODE_OPTIONS: value\n      BASH_ENV_FILE: value\n",
        ),
        (
            "        with:\n".to_owned(),
            "          env: production\n          BASH_ENV: an input of the action\n",
        ),
    ] {
        harmless = inserted(&harmless, &after, lines);
    }
    assert_eq!(
        downloads(&harmless),
        [("use, step 2".to_owned(), Vec::new())]
    );
}

#[test]
fn every_other_step_that_runs_a_script_names_its_shell_in_a_workflow_that_downloads() {
    let report = |file: &str, text: &str| check(file, text).unwrap().shells;
    // The guard runs in the default shell; every other step that runs a script names bash, or pwsh for PowerShell.
    let download_end = "          artifact-ids: ${{ needs.build.outputs.artifact-id }}\n";
    let named = inserted(
        &expand(GUARDED),
        download_end,
        "      - run: echo done\n        shell: bash\n      - run: Write-Output done\n        shell: pwsh\n",
    );
    assert_eq!(report("scratch.yml", &named), Vec::<String>::new());
    let unnamed = inserted(
        &inserted(
            &expand(GUARDED),
            "      artifact-id: ${{ steps.upload.outputs.artifact-id }}\n    steps:\n",
            "      - run: echo build\n",
        ),
        download_end,
        "      - run: echo done\n      - run: echo done\n        shell: sh\n",
    );
    assert_eq!(
        report("scratch.yml", &unnamed),
        [
            "build, step 1: it names no shell: bash, so it runs in the runner's default shell, PowerShell on Windows and bash without pipefail elsewhere",
            "use, step 3: it names no shell: bash, so it runs in the runner's default shell, PowerShell on Windows and bash without pipefail elsewhere",
            "use, step 4: it names shell: sh, where a step that is not a guard names bash, or pwsh for a PowerShell script",
        ]
    );
    // The shared workflows keep the shells that all five repositories give them, and a workflow that downloads nothing has no guard to protect.
    assert_eq!(report("codeql.yml", &unnamed), Vec::<String>::new());
    let nothing = "name: Example\njobs:\n  build:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: echo build\n";
    assert_eq!(report("scratch.yml", nothing), Vec::<String>::new());
}

#[test]
fn reads_neither_a_key_twice_nor_what_yaml_parsers_read_otherwise() {
    let guarded = expand(GUARDED);
    let guard_end = "              exit 1\n              ;;\n          esac\n";
    let flow_step =
        format!("      - {{uses: actions/download-artifact@{SHA}, with: {{name: package}}}}\n");
    // Each one is read by YAML parsers otherwise than by the outline, or shows otherwise than it is read; the strict reader must refuse it.
    let mut unreadable: Vec<(String, String)> = vec![
        (
            "a quoted key".to_owned(),
            inserted(&guarded, GUARD_LINE, "        \"if\": ${{ false }}\n"),
        ),
        (
            "a quoted key in single quotes".to_owned(),
            inserted(&guarded, &place("job"), "    'continue-on-error': true\n"),
        ),
        (
            "an explicit key".to_owned(),
            inserted(&guarded, GUARD_LINE, "        ? if\n        : ${{ false }}\n"),
        ),
        (
            "a space before a key's colon".to_owned(),
            inserted(&guarded, &place("job"), "    continue-on-error : true\n"),
        ),
        (
            "a step as a flow mapping".to_owned(),
            expand(&GUARDED.replace(
                "      - uses: actions/download-artifact@SHA # v8.0.2\n        with:\n          artifact-ids: ${{ needs.build.outputs.artifact-id }}\n",
                &flow_step,
            )),
        ),
        (
            "a flow mapping other than {}".to_owned(),
            inserted(&guarded, &place("job"), "    permissions: {contents: write}\n"),
        ),
        (
            "an anchor".to_owned(),
            inserted(&guarded, &place("workflow"), "env: &environment\n  OTHER: value\n"),
        ),
        (
            "an alias".to_owned(),
            inserted(&guarded, &place("job"), "    timeout-minutes: *minutes\n"),
        ),
        (
            "a tag".to_owned(),
            inserted(&guarded, &place("job"), "    timeout-minutes: !!int 5\n"),
        ),
        (
            "a merge key".to_owned(),
            inserted(&guarded, &place("job"), "    <<: *defaults\n"),
        ),
        (
            "a tab".to_owned(),
            inserted(&guarded, &place("job"), "    timeout-minutes:\t5\n"),
        ),
        (
            "a tab in a script".to_owned(),
            guarded.replace("              exit 1\n", "              exit 1\t\n"),
        ),
        (
            "a control character".to_owned(),
            inserted(&guarded, &place("job"), "    name: a \u{1b}[8mb\n"),
        ),
        (
            "a format character (zero width space)".to_owned(),
            inserted(&guarded, &place("job"), "    time\u{200b}out-minutes: 5\n"),
        ),
        (
            "a format character (right-to-left override) in a comment".to_owned(),
            inserted(&guarded, &place("job"), "    # a \u{202e}b\n"),
        ),
        (
            "a format character (byte order mark)".to_owned(),
            format!("\u{feff}{guarded}"),
        ),
        (
            "a space other than ASCII's (no-break space)".to_owned(),
            inserted(&guarded, &place("job"), "    name:\u{a0}a\n"),
        ),
        (
            "a space other than ASCII's (ideographic space)".to_owned(),
            inserted(&guarded, &place("job"), "  \u{3000}name: a\n"),
        ),
        (
            "an escape in a double-quoted value".to_owned(),
            inserted(&guarded, &place("job"), "    name: \"a\\x62\"\n"),
        ),
        (
            "a quoted value that does not end on its line".to_owned(),
            inserted(&guarded, &place("job"), "    name: \"a\n      b\"\n"),
        ),
        (
            "text after a quoted value".to_owned(),
            inserted(&guarded, &place("job"), "    name: \"a\" b\n"),
        ),
        (
            "a value continued on the next line".to_owned(),
            inserted(&guarded, &place("job"), "    name: a\n      b\n"),
        ),
        (
            "a list continued on the next line".to_owned(),
            guarded.replace("    needs: build\n", "    needs: [build,\n      other]\n"),
        ),
        (
            "a colon that YAML reads as a key's".to_owned(),
            inserted(&guarded, &place("job"), "    name: a: b\n"),
        ),
        (
            "an indentation indicator".to_owned(),
            inserted(&guarded, &place("job"), "    name: |2\n      a\n"),
        ),
        (
            "a folded uses:".to_owned(),
            with_download(&format!(
                "      - uses: >-\n          actions/download-artifact@{SHA}\n        with:\n          name: package\n"
            )),
        ),
    ];
    // A folded block scalar, whose lines YAML joins into one: with a comment line on top, the whole guard becomes one comment, which runs nothing, while the outline reads a comment and then the `case` (the orchestrator's correction, from the security review of bayan-desktop's second-wave pull request).
    for indicator in [">", ">-", ">+", ">2", ">-2", ">2+"] {
        unreadable.push((
            format!("a guard in a folded block scalar ({indicator})"),
            guarded.replace(
                "        run: |\n          case",
                &format!(
                    "        run: {indicator}\n          # The ID must be a number.\n          case"
                ),
            ),
        ));
    }
    // A list item as a folded block scalar, which YAML joins into one item.
    unreadable.push((
        "a list item as a folded block scalar".to_owned(),
        guarded.replace(
            "    needs: build\n",
            "    needs:\n      - >-\n        build\n",
        ),
    ));
    for separator in ['\r', '\u{85}', '\u{2028}', '\u{2029}'] {
        unreadable.push((
            format!(
                "a key after U+{:04X} at the end of the guard's last line",
                u32::from(separator)
            ),
            guarded.replace(
                guard_end,
                &format!(
                    "{}{separator}        if: ${{{{ false }}}}\n",
                    guard_end.trim_end_matches('\n')
                ),
            ),
        ));
    }
    // A key whose name holds a letter outside ASCII: the checks compare the names of keys in ASCII's letter case only (SHELL_VARIABLES, REFUSED_INPUTS), and some case tables map such letters to ASCII ones (`ı` to `I`, `ſ` to `S`), as Windows may for the names of environment variables.
    for (what, lines) in [
        (
            "a key with a dotless i",
            "    env:\n      NODE_OPT\u{131}ONS: --require /etc/hostname\n",
        ),
        (
            "a key with a long s",
            "    env:\n      BA\u{17f}H_ENV: /etc/hostname\n",
        ),
        (
            "a key with an accented letter",
            "    env:\n      OTH\u{c9}R: value\n",
        ),
    ] {
        unreadable.push((what.to_owned(), inserted(&guarded, &place("job"), lines)));
    }
    for (what, text) in &unreadable {
        assert_ne!(*text, guarded, "{what}");
        let problem = strict::check(text).expect_err(what);
        assert!(problem.starts_with("line "), "{what}: {problem}");
        assert!(check("scratch.yml", text).is_err(), "{what}");
        // A folded block scalar is refused as such, not for something else on its lines.
        if what.contains("folded") {
            assert!(
                problem.contains(": a folded block scalar (>"),
                "{what}: {problem}"
            );
        }
    }
    // A key twice, which YAML parsers refuse or read as one of the two, while the outline would read the first.
    for (what, text) in [
        (
            "a step's key twice",
            inserted(&guarded, GUARD_LINE, "        run: exit 0\n"),
        ),
        (
            "an input twice",
            inserted(
                &guarded,
                "        with:\n",
                "          artifact-ids: ${{ needs.build.outputs.artifact-id }}\n",
            ),
        ),
        (
            "a job's key twice",
            inserted(&guarded, &place("job"), "    needs: build\n"),
        ),
        // GitHub refuses two keys of a mapping that differ only in letter case, and an action reads its inputs in any letter case.
        (
            "an input twice, in another letter case",
            inserted(
                &guarded,
                "        with:\n",
                "          Artifact-IDs: ${{ needs.build.outputs.artifact-id }}\n",
            ),
        ),
        (
            "a variable twice, in another letter case",
            inserted(&guarded, &place("env"), "          id: '1'\n"),
        ),
        (
            "a job's key twice, in another letter case",
            inserted(&guarded, &place("job"), "    Needs: build\n"),
        ),
    ] {
        strict::check(&text).unwrap_or_else(|problem| panic!("{what}: {problem}"));
        let problem = check("scratch.yml", &text).expect_err(what);
        assert!(problem.contains("twice"), "{what}: {problem}");
    }
    // A list at its key's indentation, which YAML reads as the key's value, while the outline would read its items as keys of the mapping: the outline refuses them.
    let list_at_key = guarded.replace("    needs: build\n", "    needs:\n    - build\n");
    assert_ne!(list_at_key, guarded);
    strict::check(&list_at_key).unwrap();
    let problem = check("scratch.yml", &list_at_key).expect_err("a list at its key's indentation");
    assert!(problem.contains("is not a key of a mapping"), "{problem}");
}

#[test]
fn reads_a_carriage_return_and_a_line_feed_as_a_line_feed() {
    let guarded = expand(GUARDED);
    let crlf = guarded.replace('\n', "\r\n");
    strict::check(&crlf).unwrap();
    assert_eq!(
        check("scratch.yml", &crlf).unwrap(),
        check("scratch.yml", &guarded).unwrap()
    );
}

#[test]
fn refuses_the_characters_that_yaml_parsers_may_read_as_line_breaks_or_that_do_not_show() {
    for character in [
        '\t',
        '\r',
        '\u{0}',
        '\u{1b}',
        '\u{7f}',
        '\u{85}',
        '\u{a0}',
        '\u{ad}',
        '\u{1680}',
        '\u{180e}',
        '\u{2000}',
        '\u{200b}',
        '\u{200f}',
        '\u{2028}',
        '\u{2029}',
        '\u{202e}',
        '\u{202f}',
        '\u{205f}',
        '\u{2066}',
        '\u{3000}',
        '\u{feff}',
        '\u{1343f}',
        '\u{e0001}',
        '\u{e007f}',
    ] {
        assert!(strict::refused(character), "U+{:04X}", u32::from(character));
    }
    for character in ['\n', ' ', 'a', '§', '→', 'é', '\u{2065}', '\u{fffc}'] {
        assert!(
            !strict::refused(character),
            "U+{:04X}",
            u32::from(character)
        );
    }
}

/// Runs [`GUARD_PROGRAM`] in Node.js, as a guard runs it, with `ID` and `OTHER` set to these values (`None` leaves a variable unset), and returns whether it passed and what it printed.
fn run_guard(id: Option<&str>, other: Option<&str>) -> (bool, String) {
    let mut command = std::process::Command::new("node");
    command
        .args(["-e", GUARD_PROGRAM, "ID", "OTHER"])
        .env_remove("NODE_OPTIONS");
    for (name, value) in [("ID", id), ("OTHER", other)] {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let output = command.output().unwrap_or_else(|error| {
        panic!("Node.js could not run (the gate needs it on PATH, AGENTS.md): {error}")
    });
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

/// The guard's program refuses every value that is not a positive whole number, the empty value that a missing output gives and a missing variable among them, and names each variable that it refuses in an error annotation (FU-36). The shells pass it on unchanged: see [`GUARD_PROGRAM`].
#[test]
fn the_guard_program_refuses_every_id_that_is_not_a_positive_whole_number() {
    let refused = |name: &str| {
        format!(
            "::error::This variable holds no artifact ID, which is a positive whole number: {name}"
        )
    };
    for good in ["1", "42", "4877329471", "999999999999999999999"] {
        assert_eq!(
            run_guard(Some(good), Some("7")),
            (true, String::new()),
            "{good:?}"
        );
    }
    for bad in [
        "", "0", "007", "12a", " 12", "12 ", "-5", "+5", "1e3", "1,2", "1.0", "12\n", "٣",
    ] {
        let (passed, printed) = run_guard(Some(bad), Some("7"));
        assert!(!passed, "{bad:?}");
        assert_eq!(printed.trim_end(), refused("ID"), "{bad:?}");
    }
    let (passed, printed) = run_guard(None, Some("7"));
    assert!(!passed);
    assert_eq!(printed.trim_end(), refused("ID"));
    // Every variable is checked, the later ones too.
    let (passed, printed) = run_guard(Some("7"), Some(""));
    assert!(!passed);
    assert_eq!(printed.trim_end(), refused("OTHER"));
}
