#!/usr/bin/env python3
"""Tests of ci.py, the fuzzing helper of .github/workflows/fuzz.yml. Run them with `python3 -I -m unittest discover --start-directory fuzz --pattern 'test_*.py'`; CI runs them before it fuzzes. They need no fuzz build: fake targets stand in for libFuzzer."""

from __future__ import annotations

import base64
import contextlib
import dataclasses
import hashlib
import io
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import ci

# The input that the fake targets below fail on, or run slowly on. It holds a workflow command, which must never reach the job log as one, and like every input that fails it must not reach the job log or summary at all.
INPUT = "::error::quoted from an input"

# A stand-in for a fuzz target built with libFuzzer: it prints a status line and final statistics as libFuzzer does, to standard error, where libFuzzer writes everything, and the folder that holds it says how it behaves. Named crash, timeout, oom or leak, it fails as libFuzzer does: it prints libFuzzer's report and the input (in hex, as text and in Base64), keeps the input in a file named by what went wrong, and exits with libFuzzer's code; named crash, it also prints a panic message that quotes the input, as Rust does, to standard error, and a line to standard output, as a target that prints something itself would; named broken, it exits with an error without keeping an input. Otherwise it passes, after keeping an input that ran slowly, which libFuzzer also prints in Base64. In merge mode it copies the corpus into the output folder and prints libFuzzer's summary; named sanitizer or signal, a merge prints a sanitizer's or libFuzzer's report and keeps the input that caused it, named report-only it prints a report without keeping an input, and named silent it prints no summary, and these four copy nothing, so that a test sees whether the corpus was replaced by what a failed merge left.
FAKE_TARGET = """#!/bin/sh
# Everything goes to standard error, as from libFuzzer, except what goes to file descriptor 3, the standard output.
exec 3>&1 1>&2
mode="$(basename "$(dirname "$0")")"
prefix=
merge=
for argument in "$@"; do
  case "$argument" in
    -artifact_prefix=*) prefix="${argument#-artifact_prefix=}" ;;
    -merge=1) merge=yes ;;
  esac
done
keep() {
  printf '%s' '@INPUT@' > "${prefix}$1"
  echo "artifact_prefix='$prefix'; Test unit written to ${prefix}$1"
  echo "Base64: @BASE64@"
}
dump() {
  echo "MS: 1 ChangeByte-; base unit: adc83b19e793491b1c6ea0fd8b46cd9f32e592fc"
  echo "@HEX@"
  echo '@INPUT@'
  keep "$1"
}
if [ -n "$merge" ]; then
  output="$(eval echo "\\${$(($# - 1))}")"
  input="$(eval echo "\\${$#}")"
  case "$mode" in
    sanitizer) echo "==1==ERROR: AddressSanitizer: heap-use-after-free"; dump crash-89ab ;;
    signal) echo "==1== ERROR: libFuzzer: deadly signal"; dump crash-89ab ;;
    report-only) echo "==1== ERROR: libFuzzer: deadly signal" ;;
    silent) ;;
    *) cp "$input"/* "$output"/ ;;
  esac
  case "$mode" in
    silent) ;;
    *) echo "MERGE-OUTER: $(ls "$output" | wc -l) new files with 34 new features added; 12 new coverage edges" ;;
  esac
  exit 0
fi
echo "INFO: Seed: 1"
echo "#2	INITED cov: 10 ft: 30 corp: 1/10b exec/s: 0 rss: 30Mb"
case "$mode" in
  crash)
    echo "thread '<unnamed>' panicked at fuzz_targets/zip_archive.rs:9:5:"
    echo 'a message that quotes the input: @INPUT@'
    echo 'a line that the target printed itself: @INPUT@' >&3
    echo "==1== ERROR: libFuzzer: deadly signal"
    echo "    #0 0x55555555 in __sanitizer_print_stack_trace"
    dump crash-0123
    exit 77
    ;;
  timeout)
    echo "ALARM: working on the last Unit for 10 seconds"
    dump timeout-0123
    echo "==1== ERROR: libFuzzer: timeout after 10 seconds"
    exit 70
    ;;
  oom)
    echo "==1== ERROR: libFuzzer: out-of-memory (used: 2100Mb; limit: 2048Mb)"
    dump oom-0123
    exit 71
    ;;
  leak)
    echo "==1==ERROR: LeakSanitizer: detected memory leaks"
    dump leak-0123
    exit 77
    ;;
  broken)
    echo "ParseDictionaryFile: file does not exist or is empty"
    exit 1
    ;;
esac
echo "Slowest unit: 12 s:"
keep slow-unit-0123
echo "#100	DONE   cov: 12 ft: 34 corp: 5/1Kb lim: 4 exec/s: 50 rss: 31Mb"
echo "stat::number_of_executed_units: 100"
echo "stat::average_exec_per_sec:     50"
echo "stat::peak_rss_mb:              31"
""".replace("@INPUT@", INPUT).replace("@HEX@", ",".join(f"0x{byte:02x}" for byte in INPUT.encode())).replace("@BASE64@", base64.b64encode(INPUT.encode()).decode())

# The kinds of failure of the fakes, by the name of their folder.
KINDS = {"crash": "crash", "timeout": "timeout", "oom": "out of memory", "leak": "leak"}


class Isolated(unittest.TestCase):
    """Runs each test outside GitHub Actions, so that ci.py prints no workflow commands and writes no job summary, and keeps what it prints out of the test output."""

    def setUp(self) -> None:
        environment = mock.patch.dict(os.environ)
        environment.start()
        self.addCleanup(environment.stop)
        os.environ.pop("GITHUB_ACTIONS", None)
        os.environ.pop("GITHUB_STEP_SUMMARY", None)
        self.output = io.StringIO()
        redirect = contextlib.redirect_stdout(self.output)
        redirect.__enter__()
        self.addCleanup(redirect.__exit__, None, None, None)
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def fake_targets(self, names: list[str]) -> Path:
        binaries = self.folder / "binaries"
        binaries.mkdir(exist_ok=True)
        for name in names:
            path = binaries / name
            path.write_text(FAKE_TARGET)
            path.chmod(path.stat().st_mode | stat.S_IXUSR)
        return binaries

    def fake_named(self, word: str) -> Path:
        """A folder whose fake zip_archive behaves as `word` says (see FAKE_TARGET)."""
        folder = self.folder / word
        folder.mkdir()
        (folder / "zip_archive").symlink_to(self.fake_targets(["zip_archive"]) / "zip_archive")
        return folder

    def assert_shows_nothing_of(self, logs: list[Path], *shown: str) -> None:
        """Checks that no line of the logs, and nothing of the input that the fakes fail on, is in what ci.py showed."""
        lines = [line for log in logs for line in log.read_text().splitlines() if line.strip()]
        self.assertTrue(lines)
        # The input as text, in Base64 and in hex, and the stand-ins for the SHA-1s in the names of the inputs kept (a temporary folder's name never holds a dash).
        secrets = [INPUT, base64.b64encode(INPUT.encode()).decode(), "0x3a,0x3a,0x65", "-0123", "-89ab"]
        for text in shown:
            for secret in lines + secrets:
                self.assertNotIn(secret, text)


class Targets(Isolated):
    def test_every_fuzz_target_has_settings_and_every_setting_a_target(self) -> None:
        self.assertEqual(ci.check_targets(ci.fuzz_targets_in_manifest()), [])

    def test_names_each_difference_between_the_lists(self) -> None:
        problems = ci.check_targets([*ci.TARGETS, "new_target"][1:])
        self.assertEqual(len(problems), 2)
        self.assertIn("new_target is a fuzz target in fuzz/Cargo.toml but has no settings", problems[0])
        self.assertIn(f"{next(iter(ci.TARGETS))} has settings in TARGETS of fuzz/ci.py but is no fuzz target", problems[1])

    def test_every_dictionary_exists(self) -> None:
        for name, target in ci.TARGETS.items():
            if target.dictionary:
                self.assertTrue((ci.FUZZ / "dictionaries" / target.dictionary).is_file(), name)

    def test_the_engine_and_crdt_targets_have_their_settings(self) -> None:
        for name in ("engine_messages", "engine_tile", "engine_config", "engine_replay"):
            target = ci.TARGETS[name]
            self.assertEqual((target.dictionary, target.max_len, target.share, target.long_inputs), ("engine.dict", 64 << 10, 1, False), name)
        # crdt_import's custom mutator makes its own seeds from real editing, and returns whole blobs from the start.
        crdt = ci.TARGETS["crdt_import"]
        self.assertEqual((crdt.seeds, crdt.dictionary, crdt.long_inputs), (None, None, True))

    def test_lab_scan_has_its_settings(self) -> None:
        # Settings like docx_hints': whole packages and XML parts, which ooxml.dict serves better than zip.dict, at the targets' usual length, timeout and share.
        target = ci.TARGETS["lab_scan"]
        self.assertEqual((target.dictionary, target.max_len, target.timeout, target.share, target.seeds, target.long_inputs, target.parked), ("ooxml.dict", 64 << 10, 10, 1, "scan_inputs", False, None))

    def test_lab_scan_numbers_its_parts_as_ci_py_does(self) -> None:
        # The seeds of lab_scan choose a part by its number in SCAN_PARTS, and the target by its number in its own PARTS: the two lists must be the same, in the same order.
        source = (ci.FUZZ / "fuzz_targets" / "lab_scan.rs").read_text()
        block = source[source.index("const PARTS"):]
        block = block[:block.index("];")]
        names = re.findall(r'name: (?:DOCUMENT|"([^"]+)")', block)
        self.assertEqual([name or "/word/document.xml" for name in names], ["/" + part for part in ci.SCAN_PARTS])
        self.assertIn('const DOCUMENT: &str = "/word/document.xml";', source)
        self.assertEqual(ci.scan_part("word/header3.xml"), ci.SCAN_PARTS.index("word/header1.xml"))
        self.assertEqual(ci.scan_part("word/charts/chart12.xml"), ci.SCAN_PARTS.index("word/charts/chart1.xml"))
        self.assertIsNone(ci.scan_part("word/stylesWithEffects.xml"))
        self.assertIsNone(ci.scan_part("word/header.xml"))

    def test_only_crdt_import_may_be_parked_and_only_with_a_reason(self) -> None:
        # The orchestrator's decision for CORE-010: crdt_import, and no other target, may be left out of the automatic runs, and only with its reason written out.
        parked = {name for name, target in ci.TARGETS.items() if target.parked is not None}
        self.assertLessEqual(parked, {"crdt_import"})
        for name in parked:
            reason = ci.TARGETS[name].parked
            assert reason is not None
            self.assertGreater(len(reason.split()), 5, f"{name} is parked without a reason")

    def test_the_default_limits_targets_get_long_inputs_and_more_time(self) -> None:
        for name in ("zip_archive_default_limits", "package_default_limits"):
            target = ci.TARGETS[name]
            self.assertEqual((target.max_len, target.long_inputs, target.share), (1 << 20, True, 2), name)
        self.assertEqual({target.max_len for name, target in ci.TARGETS.items() if not name.endswith("_default_limits")}, {64 << 10})


class Seeds(Isolated):
    def test_writes_the_public_seeds_of_every_target(self) -> None:
        counts = ci.seeds(self.folder)
        documents = len(list(ci.DOCUMENTS.glob("*.docx")))
        self.assertGreater(documents, 0)
        for name in ("zip_archive", "package", "zip_archive_default_limits", "package_default_limits"):
            self.assertEqual(counts[name], documents, name)
        self.assertEqual(counts["content_types"], documents)
        self.assertEqual(counts["core_properties"], documents)
        self.assertGreaterEqual(counts["relationships"], documents)
        self.assertEqual(counts["compound_file"], 0)
        self.assertEqual(counts["markup_compatibility"], counts["xml_reader"] * len(ci.MC_CONFIGURATIONS))
        pdfs = len(list(ci.PDFS.glob("*.pdf")))
        self.assertGreater(pdfs, 0)
        self.assertEqual(counts["pdf_extract"], pdfs + len(ci.synthetic_pdfs()))
        for seed in (self.folder / "pdf_extract").iterdir():
            self.assertTrue(seed.read_bytes().startswith(b"%PDF-1.") and seed.read_bytes().rstrip().endswith(b"%%EOF"), seed.name)
        # The documents, their main document parts and the synthetic parts.
        self.assertEqual(counts["docx_hints"], 2 * documents + len(ci.synthetic_hint_parts()))
        for seed in (self.folder / "docx_hints").iterdir():
            data = seed.read_bytes()
            self.assertTrue(data.startswith(b"PK") or data.startswith(b"<?xml"), seed.name)
        for part in ci.synthetic_hint_parts():
            self.assertIn(b"lastRenderedPageBreak", part)
        # The documents, every part of them that the tagger reads after its number in SCAN_PARTS, and the synthetic main document parts after 0.
        scan_inputs = [seed.read_bytes() for seed in (self.folder / "lab_scan").iterdir()]
        packages = [data for data in scan_inputs if data.startswith(b"PK")]
        parts = [data for data in scan_inputs if not data.startswith(b"PK")]
        self.assertEqual(len(packages), documents + len(ci.container_variants()))
        # The container variants of the safety check have valid checksums, so that bayan-opc accepts them.
        for variant in ci.container_variants():
            self.assertIn(variant, packages)
            with zipfile.ZipFile(io.BytesIO(variant)) as archive:
                self.assertIsNone(archive.testzip())
        self.assertGreater(len(parts), documents)
        for data in parts:
            self.assertLess(data[0], len(ci.SCAN_PARTS))
            self.assertTrue(data[1:].lstrip(b"\xef\xbb\xbf").startswith(b"<"), data[:40])
        self.assertLessEqual({0, 1, 3, 4, 5, 6, 7, 8, 9, 13}, {data[0] for data in parts})
        for part in ci.synthetic_hint_parts() + ci.synthetic_vetting_parts():
            self.assertIn(bytes([0]) + part, parts)
        for name, target in ci.TARGETS.items():
            for seed in (self.folder / name).iterdir():
                data = seed.read_bytes()
                self.assertEqual(seed.name, hashlib.sha1(data).hexdigest())
                self.assertLessEqual(len(data), target.max_len, f"{name}/{seed.name}")
        for seed in (self.folder / "markup_compatibility").iterdir():
            self.assertIn(seed.read_bytes()[0], ci.MC_CONFIGURATIONS)
        self.assertEqual(counts["crdt_import"], 0)
        # The text to paste after its length, then sessions of messages, one per line, every line JSON but those written to be refused; some texts to paste are not UTF-8.
        self.assertEqual(counts["engine_messages"], len(ci.engine_sessions()))
        self.assertEqual(ci.session(b"ab", b"{}"), b"\x02\x00ab{}")
        pasted = []
        for seed in (self.folder / "engine_messages").iterdir():
            data = seed.read_bytes()
            length = int.from_bytes(data[:2], "little")
            pasted.append(data[2 : 2 + length])
            lines = data[2 + length :].split(b"\n")
            parsed = [json.loads(line) for line in lines if line not in (b"not json",)]
            self.assertGreater(len(parsed), 3, seed.name)
            self.assertTrue(all(isinstance(message, (dict, list)) for message in parsed), seed.name)
        def is_utf8(text: bytes) -> bool:
            try:
                text.decode("utf-8")
            except UnicodeDecodeError:
                return False
            return True

        self.assertIn(ci.NOT_UTF8, pasted)
        self.assertTrue(pasted and not any(is_utf8(text) for text in pasted))
        # A flags byte, the tile's size and a request.
        self.assertEqual(counts["engine_tile"], len(ci.tile_requests()))
        for seed in (self.folder / "engine_tile").iterdir():
            self.assertTrue(seed.read_bytes()[5:].startswith(b'{"doc_id":'), seed.name)
        self.assertEqual(counts["engine_config"], len(ci.configurations()))
        recordings = sorted(ci.RECORDINGS.glob("*.json"))
        self.assertGreater(len(recordings), 0)
        self.assertEqual(counts["engine_replay"], len(recordings))
        for seed in (self.folder / "engine_replay").iterdir():
            self.assertEqual(json.loads(seed.read_bytes())["format"], "bayan-engine-recording", seed.name)
        for name in ("content_types", "relationships", "core_properties", "xml_reader"):
            for seed in (self.folder / name).iterdir():
                self.assertTrue(seed.read_bytes().lstrip(b"\xef\xbb\xbf").startswith(b"<"), f"{name}/{seed.name}")

    def test_writes_the_seeds_of_the_measurement_and_layout_targets(self) -> None:
        counts = ci.seeds(self.folder)
        measures = {seed.read_bytes() for seed in (self.folder / "ooxml_measures").iterdir()}
        self.assertEqual(counts["ooxml_measures"], len(set(ci.measure_texts())))
        # The bounds of an i64 and one beyond them, and the near misses that the readers refuse.
        for text in ("9223372036854775807", "-9223372036854775808", "9223372036854775808", "-9223372036854775809", "1e3", "0x10", ".5in", "5.in", "1 pt", "+1pt", ""):
            self.assertIn(text.encode(), measures)
        for unit in ci.UNIVERSAL_UNITS:
            self.assertTrue(any(text.endswith(unit.encode()) for text in measures), unit)
        # The samples as compact JSON, layouts of every producer, and two texts that are not JSON.
        layouts = [seed.read_bytes() for seed in (self.folder / "layout_json").iterdir()]
        self.assertEqual(counts["layout_json"], len(set(ci.layouts())))
        samples = ci.layout_samples()
        self.assertEqual(len(samples), len(list(ci.LAYOUT_SAMPLES.glob("*.json"))))
        for sample in samples:
            self.assertIn(ci.compact(sample), layouts)
        # A layout whose optional numbers are zero where they may be, glyph 0 (.notdef) among them, so that a writer that drops a zero fails layout_json's round trip.
        zeros = ci.zeros(ci.every_field(ci.engine_layout(ci.LAYOUT_PAGES)))
        self.assertIn(ci.compact(zeros), layouts)
        self.assertEqual(zeros["pages"][0]["lines"][0]["glyphs"][0]["gid"], 0)
        parsed = []
        for data in layouts:
            with contextlib.suppress(ValueError):
                parsed.append(json.loads(data))
        self.assertEqual(len(parsed), len(layouts) - 2)
        self.assertEqual({layout.get("source") for layout in parsed if isinstance(layout, dict)}, {"pdf", "word", "engine"})
        # Each pair: the reference's JSON and the candidate's, with one NUL byte between them.
        self.assertEqual(counts["layout_compare"], len(set(ci.layout_pairs())))
        for seed in (self.folder / "layout_compare").iterdir():
            reference, separator, candidate = seed.read_bytes().partition(b"\0")
            self.assertEqual(separator, b"\0", seed.name)
            self.assertIsInstance(json.loads(reference), dict)
            self.assertIsInstance(json.loads(candidate), dict)

    def test_writes_the_same_seeds_again(self) -> None:
        first = ci.seeds(self.folder)
        self.assertEqual(ci.seeds(self.folder), first)


class Budget(Isolated):
    """The fuzzing job's time limits leave every target its full time (LAB-003's follow-up 9, CORE-010), in every kind of run, and a pull request's or a merge group's job that fuzzes stays within its ceiling (CORE-015)."""

    # The minutes a run takes besides fuzzing, with a margin (fuzz/README.md, "The time budget"): the setup, the supply-chain checks, the tests of this helper, the decision, Clippy, the build, the tests of the targets' harness, the seeds and the corpus, and in scheduled and manual runs also minimizing and saving the corpora. Measured on CORE-015's runs: 5.3 and 6.6 minutes on the pull request's two runs that fuzzed (the build 3.6 and 4.6 of them), and 6.9 on its run on demand, minimizing and saving (1.5) included; before CORE-015, the pull requests' runs had taken 4.7 to 6.3 minutes and the nightly ones about 6.6. The margin covers slower runners and builds, and at night a corpus that grows from night to night and takes longer to minimize. A merge group has a pull request's budget, and a manual run a scheduled one's.
    OTHER_MINUTES = {"pull_request": 10, "merge_group": 10, "schedule": 30, "workflow_dispatch": 30}

    # The longest that a pull request's or a merge group's job that fuzzes may take, from its start to its end, in minutes, and the least time a share of fuzzing may have there, in seconds (CORE-015): a later target that needs another round, or a lower FUZZ_SECONDS, fails a test instead of passing unnoticed.
    CEILING_MINUTES = 30
    FLOOR_SECONDS = 120

    def workflow_values(self, name: str) -> dict[str, int]:
        """The value of `name` in .github/workflows/fuzz.yml for each kind of run: one for pull requests and merge groups, the other for scheduled and manual runs."""
        workflow = (ci.REPOSITORY / ".github" / "workflows" / "fuzz.yml").read_text()
        found = re.search(rf"^\s*{name}: \$\{{\{{ \(github\.event_name == 'pull_request' \|\| github\.event_name == 'merge_group'\) && (\d+) \|\| (\d+) \}}\}}$", workflow, re.MULTILINE)
        self.assertIsNotNone(found, name)
        assert found is not None
        short, long = int(found.group(1)), int(found.group(2))
        return {"pull_request": short, "merge_group": short, "schedule": long, "workflow_dispatch": long}

    def test_counts_rounds_as_run_schedules_the_targets(self) -> None:
        self.assertEqual(ci.rounds([2, 2] + [1] * 10), 4)
        self.assertEqual(ci.rounds([2, 2] + [1] * 12), 4)
        self.assertEqual(ci.rounds([2, 2] + [1] * 13), 5)
        self.assertEqual(ci.rounds([2, 2] + [1] * 16), 5)
        self.assertEqual(ci.rounds([2, 2] + [1] * 17), 6)
        self.assertEqual(ci.rounds([2, 2] + [1] * 20), 6)
        self.assertEqual(ci.rounds([2, 2] + [1] * 21), 7)
        self.assertEqual(ci.rounds([3, 1], jobs=2), 3)
        self.assertEqual(ci.rounds([]), 0)

    def test_the_workflow_leaves_every_target_its_full_time(self) -> None:
        workflow = (ci.REPOSITORY / ".github" / "workflows" / "fuzz.yml").read_text()
        rounds = ci.rounds([target.share for target in ci.TARGETS.values()])
        # The workflow's comment states the rounds, which fuzz/README.md explains.
        self.assertIn(f"every target has run after {rounds} × FUZZ_SECONDS", workflow)
        seconds, timeout = self.workflow_values("FUZZ_SECONDS"), self.workflow_values("timeout-minutes")
        for event in ("pull_request", "merge_group", "schedule", "workflow_dispatch"):
            needed = rounds * seconds[event] / 60 + self.OTHER_MINUTES[event]
            self.assertLessEqual(needed, timeout[event], f"{event}: {rounds} rounds of {seconds[event]} s and {self.OTHER_MINUTES[event]} minutes besides fuzzing need {needed} minutes")

    def test_a_pull_request_or_merge_group_that_fuzzes_stays_within_its_ceiling(self) -> None:
        rounds = ci.rounds([target.share for target in ci.TARGETS.values()])
        seconds = self.workflow_values("FUZZ_SECONDS")
        for event in ("pull_request", "merge_group"):
            self.assertGreaterEqual(seconds[event], self.FLOOR_SECONDS, f"{event}: a share of fuzzing may not be shorter than {self.FLOOR_SECONDS} s")
            needed = rounds * seconds[event] / 60 + self.OTHER_MINUTES[event]
            self.assertLessEqual(needed, self.CEILING_MINUTES, f"{event}: {rounds} rounds of {seconds[event]} s and {self.OTHER_MINUTES[event]} minutes besides fuzzing need {needed} minutes, more than the ceiling of {self.CEILING_MINUTES}")

    @staticmethod
    def jobs_options(workflow: str) -> list[str]:
        """The value of every `--jobs` that a command of `workflow` passes to ci.py, also under an abbreviation, which argparse accepts."""
        values = []
        for line in workflow.replace("\\\n", " ").splitlines():
            if "fuzz/ci.py" not in line or line.lstrip().startswith("#"):
                continue
            tokens = shlex.split(line.split("fuzz/ci.py", 1)[1], comments=True)
            for index, token in enumerate(tokens):
                name, equals, value = token.partition("=")
                if name.startswith("--j") and "--jobs".startswith(name):
                    values.append(value if equals else (tokens[index + 1] if index + 1 < len(tokens) else ""))
        return values

    def test_the_workflow_runs_as_many_targets_at_a_time_as_the_budget_counts(self) -> None:
        # The rounds above are counted with ci.JOBS, which the workflow uses by passing no other --jobs.
        self.assertEqual(self.jobs_options("run: python3 -I fuzz/ci.py run --all --job 8 \\\n  --jobs=4 --seconds 1 # --jobs 2"), ["8", "4"])
        workflow = (ci.REPOSITORY / ".github" / "workflows" / "fuzz.yml").read_text()
        self.assertIn("fuzz/ci.py run --all", workflow)
        for value in self.jobs_options(workflow):
            self.assertEqual(value, str(ci.JOBS), "the workflow passes a --jobs other than the one the budget counts with")


# Git's settings for the repositories of the tests below: no system or global configuration of the machine, and a fixed author.
GIT_SETTINGS = {
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_AUTHOR_NAME": "Test",
    "GIT_AUTHOR_EMAIL": "test@example.invalid",
    "GIT_COMMITTER_NAME": "Test",
    "GIT_COMMITTER_EMAIL": "test@example.invalid",
}


class Repository:
    """A Git repository in a temporary folder, for the tests of `decide`, whose commits each write or remove files."""

    def __init__(self, path: Path) -> None:
        self.path = path
        path.mkdir(parents=True)
        self.git("init", "--quiet", "--initial-branch=main")

    def git(self, *arguments: str) -> str:
        process = subprocess.run(["git", "-C", str(self.path), *arguments], capture_output=True, text=True, check=False, env=dict(os.environ, **GIT_SETTINGS))
        if process.returncode != 0:
            raise AssertionError(f"git {arguments[0]} failed: {process.stderr}")
        return process.stdout.strip()

    def commit(self, changes: dict[str, bytes | None], parent: str | None = None) -> str:
        """A commit on `parent`, or on HEAD, that writes each file of `changes` or, where its content is None, removes it; HEAD is left at the commit."""
        if parent is not None:
            self.git("checkout", "--quiet", "--detach", parent)
        for name, content in changes.items():
            if content is None:
                self.git("rm", "--quiet", "--", name)
            else:
                (self.path / name).parent.mkdir(parents=True, exist_ok=True)
                (self.path / name).write_bytes(content)
                self.git("add", "--", name)
        self.git("commit", "--quiet", "--allow-empty", "--message", "a change")
        return self.git("rev-parse", "HEAD")

    def orphan(self, changes: dict[str, bytes]) -> str:
        """A commit without parents."""
        self.git("checkout", "--quiet", "--orphan", f"orphan-{len(self.git('rev-list', '--all').split())}")
        self.git("rm", "--quiet", "-r", "-f", "--ignore-unmatch", ".")
        return self.commit(changes)

    def merge(self, first: str, second: str) -> str:
        """A merge commit whose first parent is `first` and second `second`, as GitHub makes of a pull request's base and head; HEAD is left at it."""
        self.git("checkout", "--quiet", "--detach", first)
        self.git("merge", "--quiet", "--no-ff", "--no-edit", "--allow-unrelated-histories", second)
        return self.git("rev-parse", "HEAD")

    def checkout(self, commit: str) -> None:
        self.git("checkout", "--quiet", "--detach", commit)


class Decide(Isolated):
    """Whether a run fuzzes (CORE-015, AC-2): a pull request or a merge group that changes a fuzzed path fuzzes, one that changes none does not, scheduled and manual runs always fuzz, and anything that keeps the decision from being certain fuzzes and says why."""

    def setUp(self) -> None:
        super().setUp()
        # ci.py runs Git in this environment too.
        os.environ.update(GIT_SETTINGS)
        self.repository = Repository(self.folder / "repository")
        self.base = self.repository.commit({"README.md": b"read me\n", "fuzz/moved.txt": b"moved\n", "docs/notes.md": b"notes\n"})

    def event(self, event: object) -> str:
        """A new event file that holds `event`."""
        path = self.folder / f"event-{len(list(self.folder.glob('event-*.json')))}.json"
        path.write_text(json.dumps(event))
        return str(path)

    def pull_request(self, base: str, head: str) -> str:
        return self.event({"action": "synchronize", "pull_request": {"base": {"sha": base, "ref": "main"}, "head": {"sha": head, "ref": "topic"}, "title": "::error::a title"}})

    def merge_group(self, base: str, head: str) -> str:
        return self.event({"action": "checks_requested", "merge_group": {"base_sha": base, "head_sha": head, "base_ref": "refs/heads/main", "head_ref": "refs/heads/gh-readonly-queue/main/pr-1-" + base}})

    def decide_pull_request(self, changes: dict[str, bytes | None]) -> ci.Decision:
        """The decision for a pull request that makes `changes` on the base commit, checked out as GitHub's merge commit."""
        head = self.repository.commit(changes, parent=self.base)
        self.repository.merge(self.base, head)
        return ci.decide("pull_request", self.pull_request(self.base, head), self.repository.path)

    def assert_unsure(self, decision: ci.Decision, reason: str) -> None:
        self.assertTrue(decision.fuzz)
        self.assertEqual(len(decision.lines), 1)
        self.assertTrue(decision.lines[0].startswith("Could not tell whether a fuzzed path changed, so every target that is not parked is fuzzed: "), decision.lines[0])
        self.assertIn(reason, decision.lines[0])

    def test_a_change_in_each_kind_of_fuzzed_path_fuzzes(self) -> None:
        changes = {entry + "changed.txt" if entry.endswith("/") else entry: entry for entry in ci.FUZZED_PATHS}
        # A .gitattributes in a folder above a fuzzed path decides the bytes of the files below it.
        changes.update({"crates/.gitattributes": ".gitattributes", "lab/schema/.gitattributes": ".gitattributes", ".github/.gitattributes": ".gitattributes"})
        for path, entry in changes.items():
            with self.subTest(path=path):
                decision = self.decide_pull_request({path: b"changed\n"})
                self.assertTrue(decision.fuzz)
                self.assertIn(f"because the change reaches the fuzzed paths `{entry}`", decision.lines[-1])

    def test_a_change_only_outside_the_fuzzed_paths_does_not_fuzz(self) -> None:
        outside = ["README.md", "docs/notes.md", "crates/README.md", "lab/README.md", "lab/schema/layout-json.md", "lab/bayan-labx/file", "xtask/src/main.rs", ".github/workflows/verify.yml", "spikes/.gitattributes", "fuzz.yml"]
        decision = self.decide_pull_request({name: b"changed\n" for name in outside})
        self.assertFalse(decision.fuzz)
        head = self.repository.git("rev-parse", "HEAD^2")
        self.assertEqual(decision.lines, [f"Compared the pull request's head {head} with the merge base {self.base} of its head and its base {self.base}: 10 paths differ.", "Nothing to fuzz: none of them is a fuzzed path (FUZZED_PATHS in fuzz/ci.py), so the later steps are skipped and the job passes."])

    def test_a_file_moved_out_of_a_fuzzed_folder_fuzzes(self) -> None:
        decision = self.decide_pull_request({"fuzz/moved.txt": None, "docs/moved.txt": b"moved\n"})
        self.assertTrue(decision.fuzz)
        self.assertIn("`fuzz/`", decision.lines[-1])
        self.assertIn(": 2 paths differ.", decision.lines[0])

    def test_changes_that_the_base_branch_made_after_the_pull_request_branched_do_not_count(self) -> None:
        later = self.repository.commit({"fuzz/ci.py": b"changed on main\n"}, parent=self.base)
        head = self.repository.commit({"README.md": b"changed by the pull request\n"}, parent=self.base)
        self.repository.merge(later, head)
        decision = ci.decide("pull_request", self.pull_request(later, head), self.repository.path)
        self.assertFalse(decision.fuzz)
        self.assertIn(f"with the merge base {self.base} of its head and its base {later}: 1 path differs.", decision.lines[0])
        # The same pull request with a change to a fuzzed path of its own fuzzes.
        head = self.repository.commit({"crates/bayan-xml/src/lib.rs": b"changed\n"}, parent=self.base)
        self.repository.merge(later, head)
        self.assertTrue(ci.decide("pull_request", self.pull_request(later, head), self.repository.path).fuzz)

    def test_a_merge_group_is_compared_with_its_base_commit(self) -> None:
        # Two pull requests in the queue: the first changes a fuzzed path, the second does not, and the second's merge group is built on the first's.
        first = self.repository.commit({"lab/bayan-lab-layout/src/lib.rs": b"changed\n"}, parent=self.base)
        second = self.repository.commit({"README.md": b"changed\n"}, parent=first)
        decision = ci.decide("merge_group", self.merge_group(first, second), self.repository.path)
        self.assertFalse(decision.fuzz)
        self.assertEqual(decision.lines[0], f"Compared the merge group's head {second} with its base {first}: 1 path differs.")
        self.repository.checkout(first)
        decision = ci.decide("merge_group", self.merge_group(self.base, first), self.repository.path)
        self.assertTrue(decision.fuzz)
        self.assertIn("`lab/bayan-lab-layout/`", decision.lines[-1])

    def test_scheduled_and_manual_runs_always_fuzz(self) -> None:
        nowhere = self.folder / "not a repository"
        self.assertEqual(ci.decide("schedule", None, nowhere), ci.Decision(True, ["A scheduled run fuzzes every target that is not parked, whatever changed."]))
        self.assertEqual(ci.decide("workflow_dispatch", None, nowhere), ci.Decision(True, ["A manual run fuzzes every target that is not parked, whatever changed."]))

    def test_an_event_that_the_workflow_does_not_handle_fails(self) -> None:
        for name in ("push", "pull_request_target", "", None):
            with self.subTest(name=name), self.assertRaises(ci.UnhandledEvent):
                ci.decide(name, self.pull_request(self.base, self.base), self.repository.path)
        output = self.folder / "output"
        os.environ.update(GITHUB_EVENT_NAME="push", GITHUB_EVENT_PATH=self.pull_request(self.base, self.base), GITHUB_OUTPUT=str(output))
        self.assertEqual(ci.main(["decide", "--repository", str(self.repository.path)]), 1)
        self.assertIn("does not handle the event push", self.output.getvalue())
        self.assertFalse(output.exists())

    def test_each_failure_fuzzes_and_says_why(self) -> None:
        head = self.repository.commit({"README.md": b"changed\n"}, parent=self.base)
        merge = self.repository.merge(self.base, head)
        missing, cases = "0" * 40, []
        for value in ("abc", self.base.upper(), self.base + "0", 5, None):
            cases.append((self.pull_request(value, head), "the event's pull_request.base.sha is not an object ID"))  # type: ignore[arg-type]
        cases += [
            (self.pull_request(self.base, missing), f"the checkout does not hold the commit {missing}"),
            (self.event({"pull_request": {"base": {"sha": self.base}}}), "the event's pull_request.head.sha is not an object ID"),
            (self.event([]), "the event's pull_request.base.sha is not an object ID"),
            (str(self.folder / "no event.json"), "the event file could not be read"),
            (str(self.folder), "the event file could not be read"),
            (None, "GITHUB_EVENT_PATH names no event file"),
        ]
        broken = self.folder / "broken.json"
        broken.write_bytes(b'{"pull_request": ')
        cases.append((str(broken), "the event file could not be read"))
        not_utf8 = self.folder / "not-utf8.json"
        not_utf8.write_bytes(b'{"pull_request": "\xff"}')
        cases.append((str(not_utf8), "the event file could not be read"))
        for event, reason in cases:
            with self.subTest(event=event, reason=reason):
                self.repository.checkout(merge)
                self.assert_unsure(ci.decide("pull_request", event, self.repository.path), reason)

    def test_commits_that_are_not_related_as_the_event_says_fuzz(self) -> None:
        elsewhere = self.repository.commit({"docs/elsewhere.md": b"elsewhere\n"}, parent=self.base)
        head = self.repository.commit({"README.md": b"changed\n"}, parent=self.base)
        merge = self.repository.merge(self.base, head)
        # A pull request's base that is not an ancestor of the checkout.
        self.assertEqual(self.repository.git("rev-parse", "HEAD"), merge)
        self.assert_unsure(ci.decide("pull_request", self.pull_request(elsewhere, head), self.repository.path), f"the pull request's base {elsewhere} is not an ancestor of the checkout's first parent {self.base}, the base branch's side of the merge")
        # A merge group's base that is not an ancestor of its head.
        self.repository.checkout(head)
        self.assert_unsure(ci.decide("merge_group", self.merge_group(elsewhere, head), self.repository.path), f"the merge group's base {elsewhere} is not an ancestor of its head {head}")
        # A pull request whose head has no history in common with its base.
        unrelated = self.repository.orphan({"other.txt": b"unrelated\n"})
        merged = self.repository.merge(self.base, unrelated)
        self.assertEqual(self.repository.git("rev-parse", "HEAD^2"), unrelated)
        self.assert_unsure(ci.decide("pull_request", self.pull_request(self.base, unrelated), self.repository.path), f"the pull request's base {self.base} and head {unrelated} have no common ancestor")
        self.assertEqual(self.repository.git("rev-parse", "HEAD"), merged)

    def test_a_base_on_the_heads_side_of_the_merge_fuzzes(self) -> None:
        # The pull request first changes a fuzzed path, then another file; an event whose base is the first of the two, an ancestor of the checkout through its head but not of the base branch's side, would leave the first change out of the comparison.
        first = self.repository.commit({"fuzz/ci.py": b"changed\n"}, parent=self.base)
        head = self.repository.commit({"README.md": b"changed\n"}, parent=first)
        self.repository.merge(self.base, head)
        self.assert_unsure(ci.decide("pull_request", self.pull_request(first, head), self.repository.path), f"the pull request's base {first} is not an ancestor of the checkout's first parent {self.base}, the base branch's side of the merge")
        # With the base branch's commit as its base, the same pull request fuzzes because of its change.
        decision = ci.decide("pull_request", self.pull_request(self.base, head), self.repository.path)
        self.assertTrue(decision.fuzz)
        self.assertIn(": 2 paths differ.", decision.lines[0])
        self.assertIn("`fuzz/`", decision.lines[-1])

    def test_a_checkout_that_is_not_what_the_event_says_fuzzes(self) -> None:
        head = self.repository.commit({"README.md": b"changed\n"}, parent=self.base)
        other = self.repository.commit({"docs/other.md": b"other\n"}, parent=self.base)
        # A pull request's checkout that is its head, not GitHub's merge commit.
        self.repository.checkout(head)
        self.assert_unsure(ci.decide("pull_request", self.pull_request(self.base, head), self.repository.path), f"the checkout {head} is not a merge commit whose second parent is the pull request's head {head}")
        # A merge commit whose second parent is not the pull request's head.
        merge = self.repository.merge(self.base, other)
        self.assert_unsure(ci.decide("pull_request", self.pull_request(self.base, head), self.repository.path), f"the checkout {merge} is not a merge commit whose second parent is the pull request's head {head}")
        # A merge group's checkout that is not its head.
        self.repository.checkout(other)
        self.assert_unsure(ci.decide("merge_group", self.merge_group(self.base, head), self.repository.path), f"the checkout {other} is not the merge group's head {head}")

    def test_a_git_command_that_fails_fuzzes_and_is_named_alone(self) -> None:
        head = self.repository.commit({"README.md": b"changed\n"}, parent=self.base)
        self.repository.merge(self.base, head)
        event = self.pull_request(self.base, head)
        # Git cannot work in a folder that is no repository.
        nowhere = self.folder / "not a repository"
        nowhere.mkdir()
        self.assert_unsure(ci.decide("pull_request", event, nowhere), f"the checkout does not hold the commit {self.base} (`git cat-file` failed or found no commit)")
        # Git cannot be started.
        os.environ["PATH"] = str(self.folder / "no programs")
        self.assert_unsure(ci.decide("pull_request", event, self.repository.path), "`git cat-file` could not be started")

    def test_an_unexpected_error_fuzzes_and_shows_only_its_type(self) -> None:
        head = self.repository.commit({"fuzz/x": b"x\n"}, parent=self.base)
        self.repository.merge(self.base, head)
        with mock.patch.object(ci, "compared", side_effect=KeyError("fuzz/a name\n::error::from a file name")):
            decision = ci.decide("pull_request", self.pull_request(self.base, head), self.repository.path)
        self.assert_unsure(decision, "ci.py failed unexpectedly (KeyError).")
        self.assertNotIn("name", decision.lines[0].replace("names", ""))

    def test_writes_the_step_output_and_the_job_summary(self) -> None:
        output, summary = self.folder / "output", self.folder / "summary.md"
        os.environ.update(GITHUB_OUTPUT=str(output), GITHUB_STEP_SUMMARY=str(summary), GITHUB_EVENT_NAME="pull_request")
        for change, value in (("README.md", ci.NOTHING_TO_FUZZ), ("fuzz/ci.py", "true")):
            head = self.repository.commit({change: b"changed\n"}, parent=self.base)
            self.repository.merge(self.base, head)
            os.environ["GITHUB_EVENT_PATH"] = self.pull_request(self.base, head)
            output.unlink(missing_ok=True)
            self.assertEqual(ci.main(["decide", "--repository", str(self.repository.path)]), 0)
            self.assertEqual(output.read_text(), f"fuzz={value}\n")
        self.assertEqual(summary.read_text().count("### Whether to fuzz\n"), 2)
        self.assertEqual(ci.NOTHING_TO_FUZZ, "false")

    def test_no_file_name_reaches_the_log_an_annotation_or_the_job_summary(self) -> None:
        # Git writes a line feed in a name as it is with -z, and a runner reads every line of a step's output that starts with :: as a workflow command.
        names = {"fuzz/a\n::error::from a fuzzed name": True, "docs/b\n::warning::from a name outside\n::add-mask::x": False}
        for name, fuzzed in names.items():
            with self.subTest(fuzzed=fuzzed):
                head = self.repository.commit({name: b"changed\n"}, parent=self.base)
                self.repository.merge(self.base, head)
                output, summary = self.folder / "output", self.folder / "summary.md"
                environment = dict(os.environ, GITHUB_ACTIONS="true", GITHUB_EVENT_NAME="pull_request", GITHUB_EVENT_PATH=self.pull_request(self.base, head), GITHUB_OUTPUT=str(output), GITHUB_STEP_SUMMARY=str(summary))
                process = subprocess.run([sys.executable, "-I", str(ci.FUZZ / "ci.py"), "decide", "--repository", str(self.repository.path)], capture_output=True, text=True, env=environment, check=False)
                self.assertEqual(process.returncode, 0, process.stderr)
                self.assertEqual(process.stderr, "")
                self.assertEqual(output.read_text(), "fuzz=true\n" if fuzzed else "fuzz=false\n")
                for shown in (process.stdout, summary.read_text(), output.read_text()):
                    for fragment in ("::", "from a", "add-mask", "fuzz/a", "docs/b"):
                        self.assertNotIn(fragment, shown)
                output.unlink()
                summary.unlink()


def built_crates() -> dict[str, str]:
    """The crates that the fuzz targets build from folders of this repository, directly or through another, each as its folder from the root and its package's name: the path dependencies of fuzz/Cargo.toml and of every crate they reach, normal and build dependencies, also those of a target's own tables and those that a manifest takes from the root manifest's [workspace.dependencies]."""
    with (ci.REPOSITORY / "Cargo.toml").open("rb") as file:
        inherited = tomllib.load(file).get("workspace", {}).get("dependencies", {})
    built: dict[str, str] = {}
    pending = [ci.FUZZ]
    while pending:
        folder = pending.pop()
        with (folder / "Cargo.toml").open("rb") as file:
            manifest = tomllib.load(file)
        tables = [manifest.get("dependencies", {}), manifest.get("build-dependencies", {})]
        for target in manifest.get("target", {}).values():
            tables += [target.get("dependencies", {}), target.get("build-dependencies", {})]
        for table in tables:
            for name, dependency in table.items():
                base = folder
                if isinstance(dependency, dict) and dependency.get("workspace"):
                    dependency, base = inherited.get(name), ci.REPOSITORY
                if isinstance(dependency, dict) and "path" in dependency:
                    path = (base / dependency["path"]).resolve()
                    key = path.relative_to(ci.REPOSITORY).as_posix()
                    if key not in built:
                        with (path / "Cargo.toml").open("rb") as file:
                            built[key] = tomllib.load(file)["package"]["name"]
                        pending.append(path)
    return built


def data_files() -> list[tuple[list[str], list[str]]]:
    """The entries of DATA_FILES in xtask/src/verify.rs, each as its files and its members."""
    source = (ci.REPOSITORY / "xtask" / "src" / "verify.rs").read_text()
    block = source[source.index("pub const DATA_FILES") :]
    block = block[: block.index("\n];\n")]
    entries = [
        (re.findall(r'"([^"]+)"', entry.group(1)), re.findall(r'"([^"]+)"', entry.group(2)))
        for entry in re.finditer(r"DataFiles \{\s*files: &\[(.*?)\],\s*members: &\[(.*?)\],", block, re.DOTALL)
    ]
    if len(entries) != block.count("DataFiles {"):
        raise AssertionError("an entry of DATA_FILES that this test cannot read; update data_files")
    return entries


# What makes the compiler read another file: the include macros and the path attribute, with the path as a string literal.
COMPILED_IN = re.compile(r'\b(include|include_str|include_bytes)!\s*\(\s*"([^"\\]+)"\s*\)|#\[\s*path\s*=\s*"([^"\\]+)"\s*\]')


def compiled_in() -> set[Path]:
    """Every file that the fuzz workspace's Rust files make the compiler read from elsewhere, and those that the files reached through a path attribute make it read in turn."""
    pending = sorted((ci.FUZZ / "src").glob("**/*.rs")) + sorted((ci.FUZZ / "fuzz_targets").glob("**/*.rs"))
    seen: set[Path] = set()
    found: set[Path] = set()
    while pending:
        file = pending.pop()
        if file in seen:
            continue
        seen.add(file)
        source = file.read_text()
        matches = list(COMPILED_IN.finditer(source))
        # Every use must be one that this test reads, with its path written out as a plain string.
        written = len(re.findall(r"\binclude(?:_str|_bytes)?!", source)) + len(re.findall(r"#\[\s*path\b", source))
        if len(matches) != written:
            raise AssertionError(f"{file}: an include macro or a path attribute whose path this test cannot read")
        for match in matches:
            target = (file.parent / (match.group(2) or match.group(3))).resolve()
            found.add(target)
            if match.group(3):
                pending.append(target)
    return found


def fuzzed(path: Path) -> bool:
    """Whether a file of this repository lies in a fuzzed path."""
    return ci.fuzzed_entry(path.resolve().relative_to(ci.REPOSITORY).as_posix().encode()) is not None


class FuzzedPaths(Isolated):
    """The list of fuzzed paths is complete (CORE-015, AC-2): every crate, folder and file that can change what the targets build, read or run lies in it."""

    def test_names_the_entry_that_a_path_lies_in(self) -> None:
        for name, entry in (
            ("lab/bayan-lab/src/lib.rs", "lab/bayan-lab/"),
            ("lab/bayan-lab-layout/src/lib.rs", "lab/bayan-lab-layout/"),
            ("lab/bayan-labx", None),
            ("Cargo.toml", "Cargo.toml"),
            ("crates/Cargo.toml", None),
            ("Cargo.lock", None),
            (".github/workflows/fuzz.yml", ".github/workflows/fuzz.yml"),
            (".github/workflows/verify.yml", None),
            (".gitattributes", ".gitattributes"),
            ("crates/.gitattributes", ".gitattributes"),
            (".github/workflows/.gitattributes", ".gitattributes"),
            ("lab/schema/samples/.gitattributes", "lab/schema/samples/"),
            ("spikes/.gitattributes", None),
            ("xtask/.gitattributes", None),
            ("fuzz", None),
            ("fuzz/a\nb", "fuzz/"),
            ("rust-toolchain", "rust-toolchain"),
            ("rust-toolchain.toml", "rust-toolchain.toml"),
            ("rust-toolchain.toml.orig", None),
            ("crates/rust-toolchain", None),
            (".clippy.toml", ".clippy.toml"),
            ("fuzz/.clippy.toml", "fuzz/"),
        ):
            self.assertEqual(ci.fuzzed_entry(name.encode()), entry, name)

    def test_the_fuzzed_paths_hold_every_file_that_chooses_the_toolchain_or_clippys_settings(self) -> None:
        # The job runs rustup and Clippy in the root folder: rustup reads rust-toolchain before rust-toolchain.toml, and Clippy .clippy.toml before clippy.toml.
        for name in ("rust-toolchain", "rust-toolchain.toml", ".clippy.toml", "clippy.toml"):
            self.assertIn(name, ci.FUZZED_PATHS)

    def test_the_fuzzed_paths_hold_every_crate_that_the_targets_build(self) -> None:
        built = built_crates()
        self.assertLessEqual({"crates/bayan-opc", "crates/bayan-units", "lab/bayan-lab", "lab/bayan-lab-compare"}, set(built))
        for folder in built:
            self.assertIn(folder + "/", ci.FUZZED_PATHS)

    def test_the_fuzzed_paths_hold_every_file_that_the_seeds_come_from(self) -> None:
        opened: list[Path] = []
        real = io.open

        def recording(file, *arguments, **options):  # type: ignore[no-untyped-def]
            if isinstance(file, (str, os.PathLike)):
                opened.append(Path(file).resolve())
            return real(file, *arguments, **options)

        with mock.patch("io.open", recording):
            ci.seeds(self.folder / "seeds")
        read = {path for path in opened if path.is_relative_to(ci.REPOSITORY)}
        self.assertIn((ci.LAYOUT_SAMPLES / "engine.json").resolve(), read)
        self.assertIn(next(ci.DOCUMENTS.glob("*.docx")).resolve(), read)
        for path in read:
            self.assertTrue(fuzzed(path), path)

    def test_the_fuzzed_paths_hold_every_file_compiled_in_from_elsewhere(self) -> None:
        names = set(built_crates().values())
        listed = [Path(ci.REPOSITORY / file) for files, members in data_files() if names & set(members) for file in files]
        self.assertIn(ci.LAYOUT_SAMPLES / "word.json", listed)
        compiled = compiled_in()
        self.assertIn((ci.REPOSITORY / "crates" / "bayan-engine" / "tests" / "engine" / "support" / "schema_validator.rs").resolve(), compiled)
        self.assertIn((ci.FUZZ / "Cargo.lock").resolve(), compiled)
        for path in listed + sorted(compiled):
            self.assertTrue(fuzzed(path), path)

    def test_each_check_of_the_list_fails_without_its_entry(self) -> None:
        # The checks above would notice a missing entry: without bayan-units, the crates; without the samples, the seeds and bayan-lab-layout's data files; without bayan-engine, the schema validator that the harness compiles in.
        for missing, checks in (
            ("crates/bayan-units/", [self.test_the_fuzzed_paths_hold_every_crate_that_the_targets_build]),
            ("lab/schema/samples/", [self.test_the_fuzzed_paths_hold_every_file_that_the_seeds_come_from, self.test_the_fuzzed_paths_hold_every_file_compiled_in_from_elsewhere]),
            ("crates/bayan-engine/", [self.test_the_fuzzed_paths_hold_every_file_compiled_in_from_elsewhere]),
        ):
            with mock.patch.object(ci, "FUZZED_PATHS", tuple(entry for entry in ci.FUZZED_PATHS if entry != missing)):
                for check in checks:
                    with self.subTest(missing=missing, check=check.__name__), self.assertRaises(AssertionError):
                        check()

    def test_no_file_that_git_tracks_in_the_fuzzed_paths_is_a_symbolic_link(self) -> None:
        # A link would let a file outside the fuzzed paths change what the targets read.
        listed = subprocess.run(["git", "-C", str(ci.REPOSITORY), "ls-files", "--stage", "-z"], capture_output=True, check=True).stdout
        entries = [entry.partition(b"\t") for entry in listed.split(b"\0") if entry]
        self.assertGreater(len(entries), 100)
        links = [name for info, _, name in entries if info.split()[0] == b"120000" and ci.fuzzed_entry(name)]
        self.assertEqual(links, [])


def workflow_steps() -> list[dict[str, str]]:
    """The steps of fuzz.yml's job in order, each as its keys and their values as written (the lines of a block below a key joined to it), read from the block style that the workflow uses."""
    lines = (ci.REPOSITORY / ".github" / "workflows" / "fuzz.yml").read_text().splitlines()
    steps: list[dict[str, str]] = []
    key = ""
    for line in lines[lines.index("    steps:") + 1 :]:
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line.startswith("      "):
            break
        if line.startswith("      - "):
            steps.append({})
            line = "        " + line[8:]
        if not line.startswith("         "):
            key, _, value = line.strip().partition(":")
            steps[-1][key] = value.strip()
        else:
            steps[-1][key] = (steps[-1][key] + "\n" + line.strip()).strip()
    return steps


class Workflow(Isolated):
    """The order and the conditions of fuzz.yml's steps (CORE-015)."""

    # The Clippy step's command, with the two lints with which the main workspace enforces its rule for exceptions.
    CLIPPY = "cargo clippy --manifest-path fuzz/Cargo.toml --all-targets --locked -- -D warnings -D clippy::allow_attributes -D clippy::allow_attributes_without_reason"

    def test_the_decision_follows_the_checks_and_every_later_step_but_the_corpus_ones_depends_on_it(self) -> None:
        steps = workflow_steps()
        runs = [step.get("run", "") for step in steps]
        decision = next(index for index, step in enumerate(steps) if step.get("id") == "decide")
        self.assertEqual(runs[decision], "python3 -I fuzz/ci.py decide")
        # Before the decision, every step runs on every run: the checkout, the stable toolchain, the supply-chain checks and the tests of this helper.
        for command in ("cargo xtask check-exact-pins", "cargo xtask check-lockfile-age", "python3 -I -m unittest discover --start-directory fuzz --pattern 'test_*.py'"):
            self.assertIn(command, runs[:decision])
        for step in steps[: decision + 1]:
            self.assertNotIn("if", step, step["name"])
        # After it, every step runs only if the decision is to fuzz, with a condition that a missing or unexpected output does not skip; minimizing and saving keep their own conditions, which a skipped fuzzing step fails.
        later = steps[decision + 1 :]
        self.assertGreaterEqual(len(later), 9)
        for step in later:
            if step["name"] in ("Minimize the corpora", "Save the corpora for the next run"):
                self.assertIn("steps.fuzz.outcome == 'success'", step["if"])
            else:
                self.assertEqual(step.get("if"), f"${{{{ steps.decide.outputs.fuzz != '{ci.NOTHING_TO_FUZZ}' }}}}", step["name"])

    def test_no_failure_of_the_job_or_of_a_step_is_ignored(self) -> None:
        # `continue-on-error` on the job, or on the decision, Clippy, the build, the harness's tests or the fuzzing, would let the check pass with failing targets, so the workflow has it nowhere, in any letter case. The gate's strict reader of workflows (xtask/src/workflows/strict.rs) refuses quoted keys, flow mappings, anchors and aliases in every workflow, so the key can only be written as it is here.
        lines = (ci.REPOSITORY / ".github" / "workflows" / "fuzz.yml").read_text().splitlines()
        self.assertEqual([line for line in lines if "continue-on-error" in line.lower() and not line.lstrip().startswith("#")], [])
        steps = workflow_steps()
        self.assertGreaterEqual(len(steps), 15)
        for step in steps:
            self.assertNotIn("continue-on-error", {key.lower() for key in step}, step["name"])

    def test_the_workflow_lints_the_fuzz_workspace_after_the_checks_and_before_the_build(self) -> None:
        runs = [step.get("run", "") for step in workflow_steps()]
        self.assertEqual(runs.count(self.CLIPPY), 1)
        clippy = runs.index(self.CLIPPY)
        build = next(index for index, run in enumerate(runs) if "fuzz build" in run)
        self.assertLess(max(runs.index("cargo xtask check-exact-pins"), runs.index("cargo xtask check-lockfile-age")), clippy)
        self.assertLess(clippy, build)
        for option in ("-D warnings", "-D clippy::allow_attributes ", "-D clippy::allow_attributes_without_reason"):
            self.assertIn(option, self.CLIPPY + " ")


# A character literal of Rust, such as 'x', '\n' or '\u{301}', where a quote that starts none starts a lifetime or a label.
CHARACTER = re.compile(r"'(?:[^'\\\n]|\\(?:[nrt\\0'\"]|x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]{1,6}\}))'")
# The start of a raw string, raw byte string or raw C string, with its hashes: r"…", r#"…"#, br##"…"##, cr"…".
RAW_STRING = re.compile(r'(?<![A-Za-z0-9_])[bc]?r(#*)"')
# A lint attribute that lowers a level, also as a raw identifier, before its parenthesis: `allow` and `expect`, and `warn`, which undoes the Clippy step's `-D warnings` for what it names (tightening uses `deny` or `forbid`, which stay).
EXCEPTION = re.compile(r"(?<![A-Za-z0-9_])(?:r#)?(?:allow|expect|warn)\s*\(")
# The identifier `clippy`, also as a raw identifier, and not a lifetime, with what follows it.
CLIPPY = re.compile(r"(?<![A-Za-z0-9_'])(?:r#)?clippy(?![A-Za-z0-9_])")


def rust_code(text: str) -> str:
    """`text`, a Rust file, with its comments (doc comments among them) and the contents of its string and character literals blanked out, so that only code remains to be searched."""
    out: list[str] = []
    position = 0
    while position < len(text):
        rest = text[position:]
        if rest.startswith("//"):
            end = text.find("\n", position)
            position = len(text) if end < 0 else end
        elif rest.startswith("/*"):
            # Block comments nest.
            depth, position = 1, position + 2
            while depth and position < len(text):
                if text.startswith("/*", position):
                    depth, position = depth + 1, position + 2
                elif text.startswith("*/", position):
                    depth, position = depth - 1, position + 2
                else:
                    position += 1
            out.append(" ")
        elif raw := RAW_STRING.match(text, position):
            end = text.find('"' + raw.group(1), raw.end())
            position = len(text) if end < 0 else end + 1 + len(raw.group(1))
            out.append('""')
        elif text[position] == '"':
            position += 1
            while position < len(text) and text[position] != '"':
                position += 2 if text[position] == "\\" else 1
            position += 1
            out.append('""')
        elif text[position] == "'" and (character := CHARACTER.match(text, position)):
            position = character.end()
            out.append("' '")
        else:
            out.append(text[position])
            position += 1
    return "".join(out)


def lint_exceptions(text: str) -> list[str]:
    """The attributes of `text`, a Rust file, that lower a lint's level with `allow`, `expect` or `warn`: outer and inner ones, written with or without spaces between `#`, `!` and `[`, also inside `cfg_attr`; comments and strings do not count. It reads the attributes as they are written: one that a macro assembles from tokens handed in separately is not seen."""
    code, found = rust_code(text), []
    for start in re.finditer(r"#\s*!?\s*\[", code):
        depth, end = 0, start.end() - 1
        for end in range(start.end() - 1, len(code)):
            depth += {"[": 1, "(": 1, "{": 1, "]": -1, ")": -1, "}": -1}.get(code[end], 0)
            if depth == 0:
                break
        attribute = code[start.start() : end + 1]
        if EXCEPTION.search(attribute):
            found.append(" ".join(attribute.split()))
    return found


def bare_clippy(text: str) -> list[int]:
    """The lines of `text`, a Rust file, where the identifier `clippy` stands without `::` after it, outside comments, strings and character literals, as the gate's preflight finds it in the main workspace (xtask/src/sources.rs): Clippy sets the condition `clippy` and a normal build does not, so code under `#[cfg(not(clippy))]`, `cfg_attr(clippy, …)` or `cfg!(clippy)` is compiled by cargo-fuzz but never linted, and every lint path starts with `clippy::`."""
    code = rust_code(text)
    return [code.count("\n", 0, found.start()) + 1 for found in CLIPPY.finditer(code) if not code[found.end() :].lstrip().startswith("::")]


def build_settings(manifest: str) -> list[str]:
    """The settings of `manifest`, a Cargo.toml, that give a package code that runs while it is built: a `build` key (a build script, which could set CLIPPY_CONF_DIR for its crate or declare the condition `fuzzing` that hides code from the Clippy step) and `proc-macro = true` (a procedural macro, which can write any code)."""
    data = tomllib.loads(manifest)
    package, library = data.get("package"), data.get("lib")
    found = []
    if isinstance(package, dict) and "build" in package:
        found.append("package.build")
    if isinstance(library, dict) and (library.get("proc-macro") is True or library.get("proc_macro") is True):
        found.append("lib.proc-macro")
    return found


def lints_tables(manifest: str) -> list[str]:
    """The lint tables of `manifest`, a Cargo.toml: `[lints]` and `[workspace.lints]`, in whatever form TOML writes them."""
    data = tomllib.loads(manifest)
    workspace = data.get("workspace")
    return [name for name, present in (("lints", "lints" in data), ("workspace.lints", isinstance(workspace, dict) and "lints" in workspace)) if present]


def fuzz_workspace_files(suffix: str) -> list[Path]:
    """The files that Git tracks in this folder, the fuzz workspace, whose names end with `suffix`."""
    listed = subprocess.run(["git", "-C", str(ci.REPOSITORY), "ls-files", "-z", "--", "fuzz"], capture_output=True, check=True).stdout
    return [ci.REPOSITORY / os.fsdecode(name) for name in listed.split(b"\0") if name.endswith(suffix.encode())]


class FuzzWorkspaceLints(Isolated):
    """The fuzz workspace has nothing that switches the Clippy step off (CORE-015). The step's `-D clippy::allow_attributes` reports only an outer `#[allow]` and `-D clippy::allow_attributes_without_reason` only an exception without a reason, so an inner `#![allow(…, reason = "…")]`, a crate's `#![expect(clippy::all, reason = "…")]`, a `#![warn(warnings)]` that undoes `-D warnings`, code under `#[cfg(not(clippy))]`, a `[lints]` table in its Cargo.toml, or a build script or a procedural macro would pass Clippy and switch it off for a file, a target or the workspace. Until the gate's lint audit and preflight reach this workspace (the follow-up FUZZ-LINT-AUDIT), the first exception has to change these tests in a reviewed pull request. They read attributes as they are written in the source: one that a macro assembles, or a metavariable inside an attribute, is left to that follow-up (no macro exists here today, and fuzz/ is code-owned). The file that the harness compiles in from bayan-engine's tests is checked by the gate already."""

    def test_finds_every_form_of_a_lint_exception(self) -> None:
        for text in (
            "#[allow(dead_code)]\nfn f() {}",
            '#![allow(clippy::all, reason = "why")]',
            '#![expect(warnings, reason = "why")]',
            '#[expect(clippy::needless_return, reason = "why")]\nfn f() {}',
            "#[cfg_attr(test, allow(dead_code))]\nfn f() {}",
            '#![cfg_attr(not(test), expect(unused, reason = "why"))]',
            "# ! [ allow ( unused ) ]",
            "mod m {\n    #![allow(unused)]\n}",
            "#[r#allow(unused)]\nfn f() {}",
            # `warn` undoes the step's `-D warnings` for what it names: Clippy then prints the warnings and passes.
            "#![warn(warnings)]",
            "#[warn(warnings)]\nfn f() {}",
            "#[warn(clippy::all)]\nfn f() {}",
            "#[cfg_attr(test, warn(warnings))]\nfn f() {}",
            "# ! [ warn ( unused ) ]",
            "#[r#warn(unused)]\nfn f() {}",
        ):
            with self.subTest(text=text):
                self.assertEqual(len(lint_exceptions(text)), 1)

    def test_comments_strings_and_other_attributes_are_no_exception(self) -> None:
        for text in (
            "// #[allow(dead_code)]\nfn f() {}",
            "/// An example: #![allow(unused)]\nfn f() {}",
            "/* #[allow(dead_code)] /* nested */ #[allow(unused)] */\nfn f() {}",
            'const A: &str = "#[allow(dead_code)]";',
            'const A: &str = r#"#[allow(dead_code)] "with a quote""#;',
            "const A: char = '['; fn f<'a>(x: &'a str) -> &'a str { x } const B: char = '\\'';",
            '#[doc = "allow(dead_code)"]\n#[derive(Debug)]\n#[cfg(test)]\n#[should_panic(expected = "allow(")]\nfn f() {}',
            "#[deny(unused)]\n#![forbid(unsafe_code)]\nfn allowed() { let expected = allow_list(); let warned = warn_about(); warn(1); }",
        ):
            with self.subTest(text=text):
                self.assertEqual(lint_exceptions(text), [])

    def test_no_rust_file_of_the_fuzz_workspace_holds_a_lint_exception(self) -> None:
        files = fuzz_workspace_files(".rs")
        self.assertIn(ci.FUZZ / "src" / "lib.rs", files)
        self.assertIn(ci.FUZZ / "fuzz_targets" / "layout_compare.rs", files)
        for path in files:
            self.assertEqual(lint_exceptions(path.read_text()), [], path.relative_to(ci.REPOSITORY))

    def test_finds_the_bare_identifier_clippy(self) -> None:
        # As the gate's preflight reads it for the main workspace (xtask/src/sources.rs): Clippy sets the condition `clippy`, which a normal build does not, so code under it is compiled by cargo-fuzz but never linted.
        for text in (
            "#[cfg(not(clippy))]\npub fn sine(x: f64) -> f64 { x }",
            "#[cfg(clippy)]\nfn twin() {}",
            "#[cfg_attr(clippy, path = \"other.rs\")]",
            "if cfg!(clippy) {}",
            "m!(clippy);",
            "#[cfg(not(r#clippy))]",
            "#[cfg(any(test, clippy))]",
            "macro_rules! hide { () => { #[cfg(not(clippy))] fn f() {} } }",
            "let clippy = 1;",
            "fn clippy() {}",
            "#[cfg(not(clippy ))]",
            # A single colon is not a path.
            "struct S { clippy: u8 }",
        ):
            with self.subTest(text=text):
                self.assertEqual(bare_clippy(f"\n{text}\n"), [2])

    def test_paths_comments_strings_and_other_names_are_no_bare_clippy(self) -> None:
        for text in (
            "#[expect(clippy::needless_return, reason = \"why\")]",
            "use clippy :: something;",
            "clippy /* a comment */ ::lint",
            "// clippy\n/* #[cfg(not(clippy))] */\n/// Clippy reads clippy.toml",
            'const A: &str = "clippy"; const B: &[u8] = br#"clippy"#; const C: &str = r"clippy";',
            "fn f<'clippy>(x: &'clippy str) -> &'clippy str { x }",
            "let clippy_config = 1; let my_clippy = 2; let clippy2 = 3;",
        ):
            with self.subTest(text=text):
                self.assertEqual(bare_clippy(text), [])

    def test_no_rust_file_of_the_fuzz_workspace_uses_the_bare_identifier_clippy(self) -> None:
        for path in fuzz_workspace_files(".rs"):
            self.assertEqual(bare_clippy(path.read_text()), [], path.relative_to(ci.REPOSITORY))

    def test_finds_a_build_script_or_a_procedural_macro_in_a_manifest(self) -> None:
        # A build script runs while the workspace is built and can set CLIPPY_CONF_DIR for its crate through cargo::rustc-env, or declare cargo-fuzz's condition `fuzzing` through cargo::rustc-check-cfg, which hides code under #[cfg(fuzzing)] from the Clippy step; a procedural macro can write any code, which no source check sees.
        for manifest, settings in (
            ('[package]\nname = "a"\nbuild = "build.rs"\n', ["package.build"]),
            ("[package]\nbuild = false\n", ["package.build"]),
            ('package.build = "generate.rs"\n', ["package.build"]),
            ("[lib]\nproc-macro = true\n", ["lib.proc-macro"]),
            ("[lib]\nproc_macro = true\n", ["lib.proc-macro"]),
            ("lib.proc-macro = true\n", ["lib.proc-macro"]),
            ("[lib]\nproc-macro = false\n", []),
            ('[package]\nname = "a"\n[lib]\npath = "src/lib.rs"\n', []),
        ):
            with self.subTest(manifest=manifest):
                self.assertEqual(build_settings(manifest), settings)

    def test_the_fuzz_workspace_has_no_build_script_and_no_procedural_macro(self) -> None:
        tracked = fuzz_workspace_files(".rs")
        self.assertEqual([path.relative_to(ci.REPOSITORY) for path in tracked if path.name == "build.rs"], [])
        for path in fuzz_workspace_files("Cargo.toml"):
            self.assertEqual(build_settings(path.read_text()), [], path.relative_to(ci.REPOSITORY))

    def test_finds_a_lint_table_in_any_form(self) -> None:
        for manifest, tables in (
            ('[lints.clippy]\nneedless_return = "allow"\n', ["lints"]),
            ('[lints.rust]\ndead_code = "allow"\n', ["lints"]),
            ("[lints]\nworkspace = true\n", ["lints"]),
            ('[package]\nname = "a"\nlints.rust.dead_code = "allow"\n', []),
            ('lints.rust.dead_code = "allow"\n', ["lints"]),
            ('[workspace.lints.clippy]\nall = "allow"\n', ["workspace.lints"]),
            ('[workspace]\nmembers = ["."]\n', []),
        ):
            with self.subTest(manifest=manifest):
                self.assertEqual(lints_tables(manifest), tables)

    def test_no_manifest_of_the_fuzz_workspace_has_a_lint_table(self) -> None:
        manifests = fuzz_workspace_files("Cargo.toml")
        self.assertIn(ci.FUZZ / "Cargo.toml", manifests)
        for path in manifests:
            self.assertEqual(lints_tables(path.read_text()), [], path.relative_to(ci.REPOSITORY))


class Commands(Isolated):
    def test_fuzzes_with_the_settings_of_the_target(self) -> None:
        binaries = self.fake_targets(["package_default_limits", "compound_file"])
        command = ci.fuzz_command("package_default_limits", 100, self.folder / "seeds", self.folder, binaries)
        self.assertEqual(command[0], str(binaries / "package_default_limits"))
        for option in ("-max_total_time=200", "-max_len=1048576", "-timeout=60", "-rss_limit_mb=2048", "-print_final_stats=1", "-len_control=0", f"-dict={ci.FUZZ / 'dictionaries' / 'zip.dict'}"):
            self.assertIn(option, command)
        self.assertIn(f"-artifact_prefix={self.folder / 'artifacts' / 'package_default_limits'}/", command)
        # New inputs go to the first folder, the corpus; the seeds come second.
        self.assertEqual(command[-2:], [str(self.folder / "corpus" / "package_default_limits"), str(self.folder / "seeds" / "package_default_limits")])
        command = ci.fuzz_command("compound_file", 100, self.folder / "seeds", self.folder, binaries)
        self.assertIn("-max_total_time=100", command)
        self.assertFalse([option for option in command if option.startswith(("-dict=", "-len_control="))])

    def test_refuses_to_run_a_target_that_was_not_built(self) -> None:
        with self.assertRaises(SystemExit):
            ci.fuzz_command("package", 100, self.folder, self.folder, self.folder)

    def test_keeps_the_callers_options_for_address_sanitizer(self) -> None:
        self.assertEqual(ci.environment()["ASAN_OPTIONS"], "detect_odr_violation=0")
        os.environ["ASAN_OPTIONS"] = "detect_leaks=0"
        self.assertEqual(ci.environment()["ASAN_OPTIONS"], "detect_odr_violation=0:detect_leaks=0")


class Logs(Isolated):
    def test_reads_the_last_status_line_and_the_final_statistics(self) -> None:
        log = (
            "INFO: Seed: 1\n#2\tINITED cov: 10 ft: 30 corp: 1/10b exec/s: 0 rss: 30Mb\n"
            "#64\tNEW    cov: 11 ft: 32 corp: 2/20b lim: 4 exec/s: 0 rss: 30Mb L: 10/10 MS: 1 ChangeBit-\n"
            "#100\tDONE   cov: 12 ft: 34 corp: 5/1Kb lim: 4 exec/s: 50 rss: 31Mb\n"
            "stat::number_of_executed_units: 100\nstat::peak_rss_mb:              31\n"
        )
        self.assertEqual(ci.parse_log(log), {"runs": 100, "edges": 12, "features": 34, "inputs": 5, "number_of_executed_units": 100, "peak_rss_mb": 31})
        self.assertEqual(ci.last_corpus_size(log), "5/1Kb")
        self.assertEqual(ci.parse_log("ERROR: libFuzzer: deadly signal\n"), {})
        # Only a size as libFuzzer writes it can reach the summary.
        self.assertEqual(ci.last_corpus_size("#3\tNEW    cov: 11 ft: 32 corp: 2/::error::x lim: 4\n"), "")

    def test_failures_are_crashes_timeouts_out_of_memory_and_leaks(self) -> None:
        for name in ("crash-1", "timeout-2", "oom-3", "leak-4", "slow-unit-5", "other"):
            (self.folder / name).write_bytes(b"")
        self.assertEqual(ci.failures(self.folder), ["crash-1", "leak-4", "oom-3", "timeout-2"])
        self.assertEqual(ci.failures(self.folder / "missing"), [])

    def test_the_kind_of_a_failure_comes_from_the_name_libfuzzer_gave_its_input(self) -> None:
        self.assertEqual(ci.kinds(["timeout-2", "crash-1"]), ["crash", "timeout"])
        self.assertEqual(ci.kinds(["oom-3", "leak-4", "leak-5"]), ["out of memory", "leak"])
        self.assertEqual(ci.kinds([]), [])


class Runs(Isolated):
    def test_passes_when_every_target_passes(self) -> None:
        binaries = self.fake_targets(["zip_archive", "package"])
        results = ci.run(["package", "zip_archive"], 600, 2, self.folder / "seeds", self.folder / "work", binaries)
        self.assertEqual([(result.target, result.status, result.problems) for result in results], [("zip_archive", "passed", []), ("package", "passed", [])])
        self.assertEqual(results[0].stats["edges"], 12)
        self.assertEqual(results[0].corpus, "5/1Kb")
        # It reports how long the target ran, not the time it was given.
        self.assertLess(results[0].seconds, 600)
        table = ci.run_table(results)
        self.assertIn(f"| `zip_archive` | passed | {results[0].seconds} s | 100 | 50 | 12 / 34 | 5/1Kb | 31 MB | 64 KiB |", table)
        # libFuzzer also prints an input that ran slowly, so a passing target's log is not shown either.
        self.assertIn("zip_archive: passed after", self.output.getvalue())
        self.assert_shows_nothing_of([self.folder / "work" / "logs" / "zip_archive.log"], self.output.getvalue(), table)

    def test_a_failure_shows_only_its_kind_and_keeps_its_input(self) -> None:
        for word, kind in KINDS.items():
            work = self.folder / f"work-{word}"
            results = ci.run(["zip_archive"], 1, 1, self.folder / "seeds", work, self.fake_named(word))
            self.assertEqual((results[0].status, results[0].problems), ("failed", [kind]), word)
            self.assertEqual(ci.failures(work / "artifacts" / "zip_archive"), [f"{word}-0123"])
            self.assertIn(f"zip_archive: failed: {kind}\n", self.output.getvalue())
            # The row names the target and the kind, and nothing else.
            self.assertEqual(ci.run_table(results).splitlines()[-1], f"| `zip_archive` | failed: {kind} | | | | | | | |")
            self.assert_shows_nothing_of([work / "logs" / "zip_archive.log"], self.output.getvalue(), ci.run_table(results))
        with mock.patch.object(ci, "run", return_value=results):
            self.assertEqual(ci.main(["run", "zip_archive", "--seconds", "1", "--seeds", str(self.folder)]), 1)

    def test_a_target_that_fails_without_keeping_an_input_shows_its_exit_code(self) -> None:
        results = ci.run(["zip_archive"], 1, 1, self.folder / "seeds", self.folder / "work", self.fake_named("broken"))
        self.assertEqual((results[0].status, results[0].problems), ("failed", ["libFuzzer exited with 1 and kept no input"]))
        self.assert_shows_nothing_of([self.folder / "work" / "logs" / "zip_archive.log"], self.output.getvalue(), ci.run_table(results))

    def test_minimizes_each_corpus_in_place(self) -> None:
        binaries = self.fake_targets(["zip_archive", "package"])
        corpus = self.folder / "corpus" / "zip_archive"
        corpus.mkdir(parents=True)
        for index in range(3):
            (corpus / f"input-{index}").write_bytes(bytes([index]))
        # An input that failed in the fuzzing before is not the merge's failure.
        (self.folder / "artifacts" / "zip_archive").mkdir(parents=True)
        (self.folder / "artifacts" / "zip_archive" / "crash-4567").write_bytes(b"x")
        results = ci.minimize(["zip_archive", "package"], 2, self.folder, binaries)
        self.assertEqual([(result.target, result.status) for result in results], [("zip_archive", "passed"), ("package", "empty")])
        self.assertEqual(results[0].stats, {"before": 3, "after": 3, "features": 34, "edges": 12})
        self.assertEqual(sorted(path.name for path in corpus.iterdir()), ["input-0", "input-1", "input-2"])
        self.assertFalse((self.folder / "minimized" / "zip_archive").exists())
        self.assertIn("| `zip_archive` | passed | 3 | 3 | 12 / 34 |", ci.minimize_table(results))

    def test_minimizing_fails_on_a_report_and_keeps_the_corpus(self) -> None:
        corpus = self.folder / "corpus" / "zip_archive"
        corpus.mkdir(parents=True)
        (corpus / "input").write_bytes(b"x")
        # The merge finishes and prints its summary, but a report in its log means that an input crashed the process that merging restarted. Only the kind of failure is shown, or, if the merge kept no input, that it reported one.
        for word, problem in (("sanitizer", "crash"), ("signal", "crash"), ("report-only", "merging reported a failure")):
            results = ci.minimize(["zip_archive"], 1, self.folder, self.fake_named(word))
            self.assertEqual((results[0].status, results[0].problems), ("failed", [problem]), word)
            self.assertEqual([path.name for path in corpus.iterdir()], ["input"], word)
            self.assertEqual(ci.minimize_table(results).splitlines()[-1], f"| `zip_archive` | failed: {problem} | | | |", word)
            self.assertIn(f"zip_archive: minimizing failed: {problem}\n", self.output.getvalue())
            self.assert_shows_nothing_of([self.folder / "logs" / "zip_archive-minimize.log"], self.output.getvalue(), ci.minimize_table(results))
            shutil.rmtree(self.folder / "artifacts")

    def test_minimizing_fails_without_the_merge_summary_and_keeps_the_corpus(self) -> None:
        corpus = self.folder / "corpus" / "zip_archive"
        corpus.mkdir(parents=True)
        (corpus / "input").write_bytes(b"x")
        results = ci.minimize(["zip_archive"], 1, self.folder, self.fake_named("silent"))
        self.assertEqual((results[0].status, results[0].problems), ("failed", ["merging printed no MERGE-OUTER summary"]))
        self.assertEqual([path.name for path in corpus.iterdir()], ["input"])


class Output(Isolated):
    def test_in_github_actions_a_failure_shows_only_the_target_and_the_kind(self) -> None:
        os.environ["GITHUB_ACTIONS"] = "true"
        summary = self.folder / "summary.md"
        os.environ["GITHUB_STEP_SUMMARY"] = str(summary)
        work = self.folder / "work"
        self.assertEqual(ci.main(["run", "zip_archive", "--seconds", "1", "--seeds", str(self.folder / "seeds"), "--work", str(work), "--binaries", str(self.fake_named("crash"))]), 1)
        corpus = work / "corpus" / "zip_archive"
        (corpus / "input").write_bytes(b"x")
        self.assertEqual(ci.main(["minimize", "zip_archive", "--work", str(work), "--binaries", str(self.fake_named("signal"))]), 1)
        log, shown = self.output.getvalue(), summary.read_text()
        self.assert_shows_nothing_of([work / "logs" / "zip_archive.log", work / "logs" / "zip_archive-minimize.log"], log, shown)
        # The only workflow commands are ci.py's annotations, and none comes from a target's output.
        self.assertEqual([line for line in log.splitlines() if line.startswith("::")], ["::error title=Fuzzing zip_archive::crash"] * 2)
        self.assertIn("zip_archive: failed: crash\n", log)
        self.assertIn("zip_archive: minimizing failed: crash\n", log)
        self.assertNotIn(str(work), log)
        self.assertIn("| `zip_archive` | failed: crash | | | | | | | |", shown)
        self.assertIn("| `zip_archive` | failed: crash | | | |", shown)
        self.assertEqual(shown.count(ci.KEPT_PRIVATE), 2)

    def test_in_github_actions_a_passing_run_adds_no_note(self) -> None:
        os.environ["GITHUB_ACTIONS"] = "true"
        summary = self.folder / "summary.md"
        os.environ["GITHUB_STEP_SUMMARY"] = str(summary)
        self.assertEqual(ci.main(["run", "zip_archive", "--seconds", "1", "--seeds", str(self.folder / "seeds"), "--work", str(self.folder / "work"), "--binaries", str(self.fake_targets(["zip_archive"]))]), 0)
        self.assertNotIn("::", self.output.getvalue())
        self.assertNotIn(ci.KEPT_PRIVATE, summary.read_text())
        self.assertIn("| `zip_archive` | passed |", summary.read_text())

    def test_all_leaves_a_parked_target_out_and_lists_it_as_parked(self) -> None:
        os.environ["GITHUB_ACTIONS"] = "true"
        summary = self.folder / "summary.md"
        os.environ["GITHUB_STEP_SUMMARY"] = str(summary)
        parked = [name for name, target in ci.TARGETS.items() if target.parked]
        # A fake for every target that is not parked: running a parked one would fail, because it has none.
        binaries = self.fake_targets([name for name in ci.TARGETS if name not in parked + ["zip_archive"]])
        work = self.folder / "work"
        # zip_archive too, for this test only, so that the test also shows it when no target is parked any more.
        with mock.patch.dict(ci.TARGETS, {"zip_archive": dataclasses.replace(ci.TARGETS["zip_archive"], parked="a reason given for this test only")}):
            self.assertEqual(ci.main(["run", "--all", "--seconds", "1", "--seeds", str(self.folder / "seeds"), "--work", str(work), "--binaries", str(binaries)]), 0)
            self.assertEqual(ci.main(["minimize", "--all", "--work", str(work), "--binaries", str(binaries)]), 0)
        shown, log = summary.read_text(), self.output.getvalue()
        for name in parked + ["zip_archive"]:
            self.assertIn(f"| `{name}` | parked | | | | | | | |", shown)
            self.assertIn(f"| `{name}` | parked | | | |", shown)
            self.assertIn(f"{name}: parked, not fuzzed by the automatic runs", log)
            self.assertNotIn(f"{name}: passed", log)
            self.assertFalse((work / "logs" / f"{name}.log").exists(), name)
        self.assertIn("| `package` | passed |", shown)
        self.assertNotIn("::", log)
        self.assertNotIn(ci.KEPT_PRIVATE, shown)

    def test_a_parked_target_runs_when_it_is_named(self) -> None:
        parked = [name for name, target in ci.TARGETS.items() if target.parked]
        if not parked:
            self.skipTest("no target is parked")
        work = self.folder / "work"
        self.assertEqual(ci.main(["run", *parked, "--seconds", "1", "--seeds", str(self.folder / "seeds"), "--work", str(work), "--binaries", str(self.fake_targets(parked))]), 0)
        for name in parked:
            self.assertIn(f"{name}: passed after", self.output.getvalue())

    def test_elsewhere_a_failure_also_says_where_its_log_and_inputs_are(self) -> None:
        work = self.folder / "work"
        self.assertEqual(ci.main(["run", "zip_archive", "--seconds", "1", "--seeds", str(self.folder / "seeds"), "--work", str(work), "--binaries", str(self.fake_named("timeout"))]), 1)
        log = self.output.getvalue()
        self.assertIn(f"zip_archive: failed: timeout\n  the log is {work / 'logs' / 'zip_archive.log'}, the inputs that failed are in {work / 'artifacts' / 'zip_archive'}/\n", log)
        self.assertNotIn("::", log)
        self.assertNotIn(ci.KEPT_PRIVATE, log)
        self.assert_shows_nothing_of([work / "logs" / "zip_archive.log"], log)


class Process(Isolated):
    """Runs ci.py as a process of its own, as the workflow does, and reads what it really writes to standard output and standard error. A target's output that escaped its log, through a change to run_one for example, would show only there: the tests above read Python's sys.stdout, which a target never writes to."""

    def ci(self, *arguments: str) -> subprocess.CompletedProcess[str]:
        environment = dict(os.environ, GITHUB_ACTIONS="true", GITHUB_STEP_SUMMARY=str(self.folder / "summary.md"))
        return subprocess.run([sys.executable, "-I", str(ci.FUZZ / "ci.py"), *arguments], capture_output=True, text=True, env=environment, check=False)

    def test_in_github_actions_nothing_a_target_writes_reaches_the_job_log(self) -> None:
        work, seeds = self.folder / "work", str(self.folder / "seeds")
        passed = self.ci("run", "package", "--seconds", "1", "--seeds", seeds, "--work", str(work), "--binaries", str(self.fake_targets(["package"])))
        failed = self.ci("run", "zip_archive", "--seconds", "1", "--seeds", seeds, "--work", str(work), "--binaries", str(self.fake_named("crash")))
        (work / "corpus" / "zip_archive" / "input").write_bytes(b"x")
        merged = self.ci("minimize", "zip_archive", "--work", str(work), "--binaries", str(self.fake_named("signal")))
        self.assertEqual([process.returncode for process in (passed, failed, merged)], [0, 1, 1])
        # ci.py writes nothing to standard error itself, so anything there would have come from a target.
        self.assertEqual([process.stderr for process in (passed, failed, merged)], ["", "", ""])
        self.assertIn("package: passed after", passed.stdout)
        self.assertIn("zip_archive: failed: crash\n", failed.stdout)
        self.assertIn("zip_archive: minimizing failed: crash\n", merged.stdout)
        logs = [work / "logs" / name for name in ("package.log", "zip_archive.log", "zip_archive-minimize.log")]
        self.assert_shows_nothing_of(logs, passed.stdout, failed.stdout, merged.stdout, (self.folder / "summary.md").read_text())


if __name__ == "__main__":
    unittest.main()
