#!/usr/bin/env python3
"""Builds the seed corpora of the fuzz targets, runs the targets and minimizes their corpora, as .github/workflows/fuzz.yml does in CI (bayan-core#21, follow-up 1 of CORE-005). README.md in this folder explains the targets, their settings and how to reproduce a failure.

Usage, from anywhere in the repository, after `cargo +nightly-2026-12-23 fuzz build --target x86_64-unknown-linux-gnu`:

  python3 -I fuzz/ci.py seeds SEEDS
      Writes the seeds of every target into SEEDS/<target>/, from public files only: the five python-docx documents that bayan-opc's tests keep, the metadata parts and the XML parts inside them, bayan-xml's two sample parts, for the PDF extractor the two PDFs of bayan-lab-layout's tests and three small PDFs written here, for the hint reader the documents, their main document parts and three small main document parts written here, for the scanner and the safety check the documents and their parts with six packages and three main document parts written here, for the engine's targets sessions of protocol messages, tile requests and configurations written here and the recordings that bayan-engine's tests commit, and for crdt_import nothing, because its own mutator starts from blobs that real editing makes (fuzz/src/crdt.rs). Never add documents of the private corpus: CI saves the corpora that grow from the seeds in the Actions cache, which the workflows of pull requests can read.
  python3 -I fuzz/ci.py run --seconds N --seeds SEEDS [--work WORK] [--jobs J] (--all | TARGET ...)
      Runs each target for N seconds times its share (TARGETS below), J at a time (default 4), from its seeds and its corpus in WORK/corpus/<target>/, where it adds what it finds. --all leaves out a parked target (TARGETS) and lists it as parked; a target named on the command line runs, parked or not. WORK is this folder unless given, so that the corpora and artifacts are where cargo-fuzz keeps them. Inputs that crash, time out, run out of memory or leak go to WORK/artifacts/<target>/, each target's output to WORK/logs/<target>.log. Exits with 1 if any target failed.
  python3 -I fuzz/ci.py minimize [--work WORK] [--jobs J] (--all | TARGET ...)
      Keeps only the inputs of each corpus that its coverage needs (libFuzzer's -merge=1), and reports that coverage.
  python3 -I fuzz/ci.py decide
      In GitHub Actions, before anything of this workspace is built: decides whether the run fuzzes (CORE-015), from the event that GITHUB_EVENT_NAME and GITHUB_EVENT_PATH describe and the Git history of the checkout. A scheduled or manual run always fuzzes; a pull request or a merge group fuzzes when it changes a path of FUZZED_PATHS below, or when that cannot be told for certain. Writes the step output fuzz=true or fuzz=false and says in the job log and the job summary what it compared and why it decided so, naming only commit IDs and entries of FUZZED_PATHS, never a file name. Exits with 1 for an event that the workflow does not handle.

Both run and minimize print a Markdown table, and add it to the job summary when GITHUB_STEP_SUMMARY is set. Neither prints anything of a target's output, in which libFuzzer writes the input that failed: in GitHub Actions the job log and the summary are public, and such an input can disclose a vulnerability (README.md, "When a run fails"). Of a target that failed, they show only the kind of failure (crash, timeout, out of memory or leak), in GitHub Actions also as an annotation, and elsewhere also where its log and inputs are. Needs Python 3.11 or later (for tomllib) and nothing outside its standard library. It runs the targets that cargo-fuzz built for x86_64-unknown-linux-gnu, so Linux on x86-64 only. The tests are in test_ci.py next to this file.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import copy
import dataclasses
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import tomllib
import zipfile
import zlib
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Sequence, Set, Tuple

FUZZ = Path(__file__).resolve().parent
REPOSITORY = FUZZ.parent
DOCUMENTS = REPOSITORY / "crates" / "bayan-opc" / "tests" / "fixtures" / "python-docx"
XML_SAMPLES = REPOSITORY / "crates" / "bayan-xml" / "tests" / "fixtures"
PDFS = REPOSITORY / "lab" / "bayan-lab-layout" / "tests" / "fixtures"
# The recordings that bayan-engine's tests commit and keep current (the test the_committed_recordings_are_current); engine_messages also replays session.json from its blob 3.
RECORDINGS = REPOSITORY / "crates" / "bayan-engine" / "tests" / "fixtures" / "recordings"
# The sample layout JSON files of LAB-003, one of each producer, which bayan-lab-layout's tests read too (the gate's DATA_FILES).
LAYOUT_SAMPLES = REPOSITORY / "lab" / "schema" / "samples"
BINARIES = FUZZ / "target" / "x86_64-unknown-linux-gnu" / "release"

# The memory a target may take, AddressSanitizer's share included, before libFuzzer reports it out of memory: libFuzzer's default, which CORE-005 and CORE-006 used too. For the default-limits targets it was checked against the bound that bayan-opc documents (about 160 MiB to open a package and read its core properties): under AddressSanitizer, opening the heaviest packages known takes about 3 to 5 times the memory it takes natively, and up to 12 times for many small allocations, and package_default_limits, which opens a package and then its written copy, peaked at 971 MiB on the worst of them (measured again for bayan-core#28). 2,048 MiB leaves about half of it for libFuzzer's corpus and AddressSanitizer's quarantine of freed memory, while an input that needs about three times the bound to be opened once, or about one and a half times for each of the target's two openings, exceeds it. README.md gives the measurements.
RSS_LIMIT_MB = 2048

# Options for AddressSanitizer, as cargo-fuzz sets them when it runs a target.
ASAN_OPTIONS = "detect_odr_violation=0"

# The configurations that the seeds of markup_compatibility start with. Their first byte chooses which namespaces are understood (bits 0 to 5: urn:a, urn:b, urn:c, WordprocessingML, Word 2010's w14 and wps), whether names without a namespace are (bit 6), and whether extension lists count (bit 7); see fuzz_targets/markup_compatibility.rs.
MC_CONFIGURATIONS = (0x00, 0x08, 0x38, 0x48, 0x78, 0xFF)

# The longest XML part that becomes a seed of the XML targets: their inputs are at most this long (max_len below), and libFuzzer would cut a longer one short.
XML_SEED_LIMIT = 64 << 10

# The parts that lab_scan puts an input into, numbered as PARTS in fuzz_targets/lab_scan.rs numbers them (test_ci.py compares the two): an input that does not start with PK is one of them, chosen by its first byte, with its XML after that byte.
SCAN_PARTS = (
    "word/document.xml",
    "word/styles.xml",
    "word/numbering.xml",
    "word/settings.xml",
    "word/fontTable.xml",
    "word/theme/theme1.xml",
    "word/header1.xml",
    "word/footer1.xml",
    "word/footnotes.xml",
    "word/endnotes.xml",
    "word/comments.xml",
    "word/commentsExtended.xml",
    "word/charts/chart1.xml",
    "docProps/app.xml",
)


def scan_part(name: str) -> Optional[int]:
    """The number in SCAN_PARTS of the part that a part named `name` in a document is, if lab_scan reads such a part: every header, footer and chart counts as the first of its kind."""
    name = re.sub(r"^word/(header|footer)\d+\.xml$", r"word/\g<1>1.xml", name)
    name = re.sub(r"^word/charts/chart\d+\.xml$", "word/charts/chart1.xml", name)
    return SCAN_PARTS.index(name) if name in SCAN_PARTS else None


@dataclasses.dataclass(frozen=True)
class Target:
    """How CI fuzzes one target."""

    # The libFuzzer dictionary in dictionaries/, if any.
    dictionary: Optional[str]
    # The longest input libFuzzer makes (-max_len).
    max_len: int
    # The seconds an input may take before libFuzzer reports a timeout (-timeout).
    timeout: int
    # How long the target runs, in multiples of --seconds.
    share: int
    # The kind of seeds it starts from (see seeds()), if any.
    seeds: Optional[str]
    # Whether libFuzzer may make inputs as long as max_len straight away (-len_control=0), instead of lengthening them slowly from the longest input of the corpus.
    long_inputs: bool = False
    # Why the automatic runs leave the target out, if they do: `run --all` and `minimize --all` skip a parked target and list it as parked, never as passed, while CI still builds it and runs the tests of its harness, and `run` fuzzes it when it is named. Only a target that a known problem makes fail every run is parked (README.md, "Parked targets"; test_ci.py checks which).
    parked: Optional[str] = None


# Every fuzz target of Cargo.toml, with how CI runs it; `run --all` fails if the two lists differ, so that no target is left out. The default-limits targets get inputs of up to 1 MiB straight away and twice the time of the others, since each of their inputs takes longer; their timeout is longer too, because an input that fills bayan-opc's default metadata budgets takes seconds under AddressSanitizer (12 s for the worst metadata of the memory bound's derivation). The other targets keep the 10 s of CORE-005 and CORE-006, with inputs of up to 64 KiB.
TARGETS: Dict[str, Target] = {
    "zip_archive": Target("zip.dict", 64 << 10, 10, 1, "documents"),
    "package": Target("zip.dict", 64 << 10, 10, 1, "documents"),
    "content_types": Target("xml.dict", 64 << 10, 10, 1, "content_types"),
    "relationships": Target("xml.dict", 64 << 10, 10, 1, "relationships"),
    "core_properties": Target("xml.dict", 64 << 10, 10, 1, "core_properties"),
    "compound_file": Target(None, 64 << 10, 10, 1, None),
    "zip_archive_default_limits": Target("zip.dict", 1 << 20, 60, 2, "documents", long_inputs=True),
    "package_default_limits": Target("zip.dict", 1 << 20, 60, 2, "documents", long_inputs=True),
    "xml_reader": Target("ooxml.dict", XML_SEED_LIMIT, 10, 1, "xml_parts"),
    "markup_compatibility": Target("ooxml.dict", XML_SEED_LIMIT, 10, 1, "configured_xml_parts"),
    # bayan-units' readers of OOXML measurements (CORE-015): integers and universal measures as attribute values hold them, and the near misses that the readers refuse.
    "ooxml_measures": Target("measures.dict", 64 << 10, 10, 1, "measures"),
    "pdf_extract": Target("pdf.dict", 64 << 10, 10, 1, "pdfs"),
    "docx_hints": Target("ooxml.dict", 64 << 10, 10, 1, "hint_documents"),
    # The Fidelity Lab's scanner (CORE-011): whole packages, and parts that the target puts into a package of its own (SCAN_PARTS).
    "lab_scan": Target("ooxml.dict", 64 << 10, 10, 1, "scan_inputs"),
    # The Fidelity Lab's reader of the layout JSON and its comparison of two layouts (CORE-015): layouts of every producer, kept and broken, and pairs of layouts with a NUL byte between them. The comparison's limits are lowered as docx_hints' are (fuzz_targets/layout_compare.rs), so that an input cannot keep the alignment busy for seconds.
    "layout_json": Target("layout.dict", 64 << 10, 10, 1, "layouts"),
    "layout_compare": Target("layout.dict", 64 << 10, 10, 1, "layout_pairs"),
    # The engine boundary (CORE-010). Their harness renders at most 2^22 pixels per input, replays and its own tiles included (fuzz/src/engine.rs), so that the tiles the engine's limits allow do not reach the timeout.
    "engine_messages": Target("engine.dict", 64 << 10, 10, 1, "engine_sessions"),
    "engine_tile": Target("engine.dict", 64 << 10, 10, 1, "tile_requests"),
    "engine_config": Target("engine.dict", 64 << 10, 10, 1, "configurations"),
    "engine_replay": Target("engine.dict", 64 << 10, 10, 1, "recordings"),
    # CRDT updates (CORE-010): no seeds here, because only Loro writes its blobs; the target's custom mutator replaces an input too short to be a blob with one that real editing made, so it needs inputs of full length from the start.
    "crdt_import": Target(
        None,
        64 << 10,
        10,
        1,
        None,
        long_inputs=True,
        parked="a problem reported privately in another project's code keeps it out of the automatic runs until a release of that project fixes it; the monthly dependency session runs it on each new version of Loro and removes this reason once it passes",
    ),
}

# How many targets `run` fuzzes at a time unless --jobs says otherwise: the four processors of GitHub's runners.
JOBS = 4


def rounds(shares: Sequence[int], jobs: int = JOBS) -> int:
    """How long `run` takes, in multiples of --seconds, for targets with these shares, `jobs` at a time and the longest first, as `run` schedules them: after that, every target has had its full time."""
    finish = [0] * max(jobs, 1)
    for share in sorted(shares, reverse=True):
        slot = finish.index(min(finish))
        finish[slot] += share
    return max(finish)


# How libFuzzer names the inputs it keeps, by what went wrong, and the kind of failure that ci.py reports for each: the only thing it shows about a failure. It also keeps inputs that ran slowly (slow-unit-), which are not failures.
FAILURE_PREFIXES = {"crash-": "crash", "timeout-": "timeout", "oom-": "out of memory", "leak-": "leak"}

# libFuzzer writes the corpus size in bytes, KiB or MiB (b, Kb or Mb), so nothing else of a log can reach the summary through it.
STATUS_LINE = re.compile(r"^#(\d+)\s+\S+\s+cov: (\d+) ft: (\d+) corp: (\d+)/(\d+(?:b|Kb|Mb))\b", re.MULTILINE)
FINAL_STAT = re.compile(r"^stat::(\w+):\s+(\d+)$", re.MULTILINE)
MERGE_RESULT = re.compile(r"MERGE-OUTER: (\d+) new files with (\d+) new features added; (\d+) new coverage edges")


def fuzz_targets_in_manifest(manifest: Path = FUZZ / "Cargo.toml") -> List[str]:
    """The names of the fuzz targets ([[bin]]) that Cargo.toml declares."""
    with manifest.open("rb") as file:
        return [binary["name"] for binary in tomllib.load(file).get("bin", [])]


def check_targets(declared: Sequence[str]) -> List[str]:
    """What keeps TARGETS from matching the targets that Cargo.toml declares, if anything."""
    problems = [f"{name} is a fuzz target in fuzz/Cargo.toml but has no settings in TARGETS of fuzz/ci.py" for name in declared if name not in TARGETS]
    problems += [f"{name} has settings in TARGETS of fuzz/ci.py but is no fuzz target in fuzz/Cargo.toml" for name in TARGETS if name not in declared]
    return problems


def pdf_file(objects: Sequence[bytes]) -> bytes:
    """A PDF of `objects`, numbered from 1 with the catalog first, and a cross-reference table."""
    out = bytearray(b"%PDF-1.7\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % number + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for offset in offsets:
        out += b"%010d 00000 n \n" % offset
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)


def stream_object(dictionary: bytes, data: bytes) -> bytes:
    """An uncompressed stream object."""
    return b"<< " + dictionary + b" /Length %d >>\nstream\n" % len(data) + data + b"\nendstream"


def synthetic_pdfs() -> List[bytes]:
    """Three small PDFs with uncompressed streams, which mutation can change token by token: text with every text operator in a simple font, right-to-left and Arabic text in a two-byte font with a ToUnicode map, and a form XObject, an image, an inline image and rules."""
    catalog = b"<< /Type /Catalog /Pages 2 0 R >>"
    pages = b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
    widths = b" ".join(b"%d" % (250 if code in (32, 105, 108) else 500) for code in range(32, 127))
    simple = b"<< /Type /Font /Subtype /TrueType /BaseFont /ABCDEF+Sans /FirstChar 32 /LastChar 126 /Widths [" + widths + b"] /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [39 /quoteright] >> >>"
    text = b"BT /F1 12 Tf 1 Tc 2 Tw 90 Tz 14 TL 3 Ts 72 720 Td (Hello, world) Tj T* [(Kern) -120 (ing)] TJ 0 -20 TD (next) ' 1 0.5 (more) \" 0 Ts 100 Tz 2 0 0 2 72 600 Tm (big) Tj 3 Tr (hidden) Tj ET"
    page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
    text_pdf = pdf_file([catalog, pages, page, simple, stream_object(b"", text)])
    cmap = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n1 begincodespacerange <0000> <FFFF> endcodespacerange\n2 beginbfchar <0003> <0020> <0004> <00660069> endbfchar\n2 beginbfrange <0010> <001A> <05D0> <0020> <0022> [<0645> <06440627> <0633>] endbfrange\nendcmap end end"
    composite = b"<< /Type /Font /Subtype /Type0 /BaseFont /GHIJKL+Hebrew /Encoding /Identity-H /DescendantFonts [5 0 R] /ToUnicode 6 0 R >>"
    cid_font = b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /GHIJKL+Hebrew /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /DW 600 /W [3 [300] 32 34 400] >>"
    rtl = b"BT /F2 10 Tf 300 700 Td <0013001200110003001500140010> Tj 0 -14 Td <002200210020> Tj ET"
    page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F2 4 0 R >> >> /Contents 7 0 R >>"
    rtl_pdf = pdf_file([catalog, pages, page, composite, cid_font, stream_object(b"", cmap), stream_object(b"", rtl)])
    form = stream_object(b"/Type /XObject /Subtype /Form /BBox [0 0 100 100] /Matrix [1 0 0 1 10 20] /Resources << /Font << /F1 4 0 R >> >>", b"BT /F1 10 Tf 0 0 Td (in a form) Tj ET")
    image = stream_object(b"/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray", b"\x80")
    drawing = b"q 1 0 0 1 50 500 cm /Fm1 Do Q q 100 0 0 50 200 600 cm /Im1 Do Q 0.5 w 72 400 m 540 400 l S 72 380 468 1 re f q 20 0 0 10 300 300 cm BI /W 2 /H 2 /BPC 8 /CS /G ID \x01\x02\x03\x04 EI Q /Tag << /MCID 0 >> BDC EMC"
    page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> /XObject << /Fm1 5 0 R /Im1 6 0 R >> >> /Contents 7 0 R >>"
    drawing_pdf = pdf_file([catalog, pages, page, simple, form, image, stream_object(b"", drawing)])
    return [text_pdf, rtl_pdf, drawing_pdf]


def synthetic_hint_parts() -> List[bytes]:
    """Small main document parts with everything the hint reader of docx_hints treats apart, as XML that mutation can change name by name: page break hints in runs and in a table cell, tracked insertions, deletions and moves, a complex field and a simple one, a hidden run and a shown one, a symbol, a non-breaking hyphen, and a text box in both alternatives of alternate content."""
    namespaces = (
        'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
        'xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" '
        'xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" '
        'xmlns:v="urn:schemas-microsoft-com:vml" mc:Ignorable="wps"'
    )

    def part(body: str) -> bytes:
        return f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {namespaces}><w:body>{body}</w:body></w:document>'.encode()

    pages = (
        "<w:p><w:r><w:t>Text with a page break</w:t></w:r></w:p>"
        "<w:p><w:r><w:lastRenderedPageBreak/><w:t>Second page</w:t></w:r></w:p>"
        "<w:tbl><w:tr><w:tc><w:p><w:r><w:lastRenderedPageBreak/><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"
    )
    revisions = (
        '<w:p><w:pPr><w:rPr><w:del w:id="9" w:author="A"/><w:vanish/></w:rPr></w:pPr>'
        '<w:ins w:id="1" w:author="A"><w:r><w:t>Inserted</w:t></w:r></w:ins>'
        '<w:del w:id="2" w:author="A"><w:r><w:delText>Deleted</w:delText></w:r></w:del>'
        '<w:moveFrom w:id="3" w:author="A"><w:r><w:t>Moved</w:t></w:r></w:moveFrom>'
        '<w:r><w:rPr><w:vanish/></w:rPr><w:t>Hidden</w:t></w:r>'
        '<w:r><w:rPr><w:vanish w:val="0"/></w:rPr><w:t>Shown</w:t></w:r>'
        '<w:r><w:lastRenderedPageBreak/><w:sym w:font="Symbol" w:char="F0B7"/><w:noBreakHyphen/><w:tab/></w:r></w:p>'
    )
    fields = (
        '<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>'
        '<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>3</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>'
        '<w:fldSimple w:instr="NUMPAGES"><w:r><w:t>9</w:t></w:r></w:fldSimple></w:p>'
        '<w:p><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wps:txbx><w:txbxContent><w:p><w:r><w:t>Box</w:t></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></mc:Choice>'
        '<mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:lastRenderedPageBreak/><w:t>Box</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>'
        '<w:r><w:t>After the box</w:t></w:r></w:p>'
    )
    return [part(pages), part(revisions), part(fields)]


def synthetic_vetting_parts() -> List[bytes]:
    """Small main document parts for the safety check that lab_scan runs after the scanner (bayan-lab's vet, LAB-002), as XML that mutation can change name by name: fields inside tracked insertions, deletions and moves and inside both an insertion and a deletion, instruction text where Word does not read it, a link within the document, and a field split across a text box in both alternatives of alternate content."""
    namespaces = (
        'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
        'xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" '
        'xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" '
        'xmlns:v="urn:schemas-microsoft-com:vml" mc:Ignorable="wps"'
    )

    def part(body: str) -> bytes:
        return f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {namespaces}><w:body>{body}</w:body></w:document>'.encode()

    begin = '<w:r><w:fldChar w:fldCharType="begin"/></w:r>'
    end = '<w:r><w:fldChar w:fldCharType="end"/></w:r>'
    tracked = (
        f'<w:p><w:ins w:id="1" w:author="A">{begin}<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>{end}</w:ins></w:p>'
        f'<w:p><w:del w:id="2" w:author="A">{begin}<w:r><w:delInstrText xml:space="preserve"> REF x </w:delInstrText></w:r>{end}</w:del></w:p>'
        f'<w:p><w:ins w:id="3" w:author="A"><w:del w:id="4" w:author="B">{begin}<w:r><w:delInstrText xml:space="preserve"> DATE </w:delInstrText></w:r>{end}</w:del></w:ins></w:p>'
        f'<w:p>{begin}<w:moveFrom w:id="5" w:author="A"><w:r><w:delInstrText>SEQ x</w:delInstrText></w:r></w:moveFrom>'
        f'<w:moveTo w:id="6" w:author="A"><w:r><w:instrText>PAGE</w:instrText></w:r></w:moveTo>{end}</w:p>'
    )
    misplaced = (
        f'<w:p>{begin}<w:r><w:rPr><w:instrText>DATE </w:instrText></w:rPr><w:delInstrText>TIME </w:delInstrText><w:instrText>PAGE</w:instrText></w:r>{end}</w:p>'
        '<w:p><w:fldSimple w:instr=" HYPERLINK \\l &quot;x&quot; "><w:r><w:t>Link</w:t></w:r></w:fldSimple></w:p>'
    )
    split = (
        f'<w:p>{begin}<w:r><w:instrText xml:space="preserve">IF </w:instrText></w:r>'
        '<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wps:txbx><w:txbxContent><w:p><w:r><w:instrText>PAGE</w:instrText></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></mc:Choice>'
        f'<mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent><w:p>{end}</w:p></w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>'
        f'{end}</w:p>'
    )
    return [part(tracked), part(misplaced), part(split)]


def container_variants() -> List[bytes]:
    """Whole packages for the safety check's container rules (LAB-002), written field by field from the smallest of the documents with valid checksums, so that mutation starts from structures that bayan-opc accepts and the check refuses: bytes in front of the first entry (beginning with PK, so that lab_scan takes the input as a package), bytes between the first entry and the second, a fake local header whose name runs over hidden bytes up to the first entry's data, data descriptors with their signature, and comments; and one with ZIP64 information in every header, ZIP64 end records and data descriptors with 4-byte sizes, which the check refuses too, so that mutation reaches its rules for ZIP extra fields, ZIP64 end records and the width of data descriptors with it (the documents bring Office's padding and extra fields of other kinds)."""
    document = min(sorted(DOCUMENTS.glob("*.docx")), key=lambda path: path.stat().st_size)
    # A test file of this repository, not hostile input.
    with zipfile.ZipFile(document) as archive:
        members = [(info.filename.encode(), archive.read(info)) for info in archive.infolist() if not info.filename.endswith("/")]

    def package(prefix: bytes = b"", between: bytes = b"", descriptors: bool = False, entry_comment: bytes = b"", comment: bytes = b"", zip64: bool = False) -> bytes:
        out = bytearray(prefix)
        central = bytearray()
        for index, (name, data) in enumerate(members):
            deflate = zlib.compressobj(9, zlib.DEFLATED, -15)
            stored = deflate.compress(data) + deflate.flush()
            crc = zlib.crc32(data)
            flags = 0x0008 if descriptors else 0
            offset = len(out)
            # With zip64, the local header's sizes and the central directory header's offset hold the marker, and their ZIP64 information the values (APPNOTE 4.5.3), which the check refuses.
            local_sizes = (0xFFFFFFFF, 0xFFFFFFFF) if zip64 else (len(stored), len(data))
            local_extra = struct.pack("<HHQQ", 1, 16, len(data), len(stored)) if zip64 else b""
            out += struct.pack("<IHHHHHIIIHH", 0x04034B50, 20, flags, 8, 0, 0x21, crc, *local_sizes, len(name), len(local_extra)) + name + local_extra + stored
            if descriptors:
                out += struct.pack("<IIII", 0x08074B50, crc, len(stored), len(data))
            if index == 0:
                out += between
            note = entry_comment if index == 0 else b""
            central_extra = struct.pack("<HHQ", 1, 8, offset) if zip64 else b""
            central += struct.pack("<IHHHHHHIIIHHHHHII", 0x02014B50, 20, 20, flags, 8, 0, 0x21, crc, len(stored), len(data), len(name), len(central_extra), len(note), 0, 0, 0, 0xFFFFFFFF if zip64 else offset) + name + central_extra + note
        directory = len(out)
        out += central
        if zip64:
            # A ZIP64 end record and its locator (APPNOTE 4.3.14 and 4.3.15), and the markers in the end record that send readers to them.
            record = len(out)
            out += struct.pack("<IQHHIIQQQQ", 0x06064B50, 44, 45, 45, 0, 0, len(members), len(members), len(central), directory)
            out += struct.pack("<IIQI", 0x07064B50, 0, record, 1)
            out += struct.pack("<IHHHHIIH", 0x06054B50, 0, 0, 0xFFFF, 0xFFFF, 0xFFFFFFFF, 0xFFFFFFFF, len(comment)) + comment
        else:
            out += struct.pack("<IHHHHIIH", 0x06054B50, 0, 0, len(members), len(members), len(central), directory, len(comment)) + comment
        return bytes(out)

    first_name = members[0][0]
    hidden = b"{\\rtf1 hidden bytes} " * 4
    fake = struct.pack("<IHHHHHIIIHH", 0x04034B50, 20, 0, 0, 0, 0x21, 0, 0, 0, len(hidden) + 30 + len(first_name), 0)
    return [
        package(prefix=b"PK, then bytes in front of the first entry\n"),
        package(between=b"bytes between the first entry and the second"),
        package(prefix=fake + hidden),
        package(descriptors=True),
        package(entry_comment=b"an entry comment", comment=b"an archive comment"),
        package(zip64=True, descriptors=True),
    ]


def jsonl(*messages: object) -> bytes:
    """The messages of one input of engine_messages: as compact JSON, one per line, and texts that are not JSON as they are."""
    return b"\n".join(message if isinstance(message, bytes) else json.dumps(message, ensure_ascii=False, separators=(",", ":")).encode() for message in messages)


def request(id_: int, kind: str, payload: object = None) -> Dict[str, object]:
    """A request envelope (engine protocol §4); without a payload, the message has none."""
    message: Dict[str, object] = {"v": 1, "id": id_, "type": kind}
    if payload is not None:
        message["payload"] = payload
    return message


def session(pasted: bytes, messages: bytes) -> bytes:
    """One input of engine_messages: the bytes of blob 5, the text that input.paste pastes, after their length as a little-endian 16-bit number, then the messages (fuzz/src/engine.rs)."""
    return struct.pack("<H", len(pasted)) + pasted + messages


# The text to paste of most sessions: a byte that is not UTF-8, a line feed and a character outside the Basic Multilingual Plane.
PASTED = b"pasted \xff text\n\xf0\x9f\x98\x80"
# Clipboard bytes that are not UTF-8 in other ways, which the engine replaces with U+FFFD (spec §14.5): an overlong encoding, an encoded surrogate, a code point beyond U+10FFFF, a sequence cut short and a lone continuation byte; and characters that it removes from typed text: NUL, a carriage return, a line feed and the line separator.
NOT_UTF8 = b"\xc0\xaf \xed\xa0\x80 \xf4\x90\x80\x80 \xe2\x82 \x80 a\x00b\r\n\xe2\x80\xa8c"


# The whole of a page of the mock document, in BLU (US Letter at 1,905 BLU a point, as bayan-engine's tests ask for it).
PAGE = {"x": 0, "y": 0, "width": 15_544_800, "height": 20_116_800}


def engine_sessions() -> List[bytes]:
    """Inputs of engine_messages, each a session of messages, one per line, after the text to paste (session): every message a shell sends, a recording and its replay, the refusals of the envelope and of the handshake, the limits of the engine and of the mock document, and pastes of bytes that are not UTF-8. Blob 1 is empty, blob 3 is a recording and blob 5 holds the text to paste that the input gives (fuzz/src/engine.rs); document 1 is the first that doc.open opens."""
    tile = {"doc_id": 1, "page": 0, "rect": PAGE, "width": 64, "height": 83, "zoom": 1.5, "device_scale": 2, "mode": "interactive"}
    document = jsonl(
        request(2, "doc.open", {"blob": 1}),
        request(3, "view.set", {"doc_id": 1, "viewport": {"x": 0, "y": -20.5, "width": 1024, "height": 768}, "zoom": 1.25, "device_scale": 2, "mode": "print"}),
        request(4, "render.tile", tile),
        request(5, "input.text", {"doc_id": 1, "text": "Grüße, שלום 😀"}),
        request(6, "input.composition", {"doc_id": 1, "phase": "start"}),
        request(7, "input.composition", {"doc_id": 1, "phase": "update", "text": "かな", "selection": {"start": 0, "end": 1}}),
        request(8, "input.composition", {"doc_id": 1, "phase": "end"}),
        request(9, "input.key", {"doc_id": 1, "key": "ArrowLeft", "modifiers": {"shift": True}}),
        request(10, "input.pointer", {"doc_id": 1, "kind": "down", "x": 150.25, "y": 222, "button": 0, "clicks": 2}),
        request(11, "query.a11y", {"doc_id": 1}),
        request(12, "query.a11y", {"doc_id": 1, "node": 5}),
        request(13, "ui.manifest", {"locale": "ar"}),
        {"v": 1, "type": "input.key", "payload": {"doc_id": 1, "key": "Backspace"}},
        request(14, "doc.close", {"doc_id": 1}),
    )
    recording = jsonl(
        request(2, "doc.open", {"blob": 1}),
        request(3, "diag.record.start"),
        request(4, "render.tile", {"doc_id": 1, "page": 2, "rect": {"x": -100, "y": 50, "width": 4000, "height": 3000}, "width": 16, "height": 12}),
        request(5, "input.text", {"doc_id": 1, "text": "recorded"}),
        request(6, "diag.replay", {"blob": 3}),
        request(7, "diag.record.stop"),
        request(8, "diag.replay", {"blob": 3}),
        request(9, "diag.replay", {"blob": 1}),
        request(10, "diag.record.stop"),
    )
    refusals = jsonl(
        b"not json",
        b"[]",
        b"{\"v\":0,\"id\":2,\"type\":\"ui.manifest\",\"type\":\"ui.manifest\"}",
        {"v": 0, "id": 3, "type": "ui.manifest"},
        {"v": 1, "id": 0, "type": "ui.manifest"},
        {"v": 1, "id": 9007199254740992, "type": "ui.manifest"},
        {"v": 1, "type": "no.such.message"},
        request(4, "hello", {"protocol_versions": [0, 2]}),
        request(5, "diag.panic"),
        request(6, "render.tile", tile),
        request(7, "doc.open", {"blob": 99}),
        request(8, "doc.open", {"blob": 0}),
        request(9, "doc.open"),
        request(10, "view.set", {"doc_id": 1, "viewport": {"x": 0, "y": 0, "width": 1, "height": 1}, "zoom": 0, "device_scale": 1}),
        request(11, "hello", {"protocol_versions": [1], "shell": {"name": "x", "version": "1", "platform": "p", "runtime": "r"}}),
        request(12, "query.a11y", {"doc_id": 1}),
    )
    limits = jsonl(
        *[request(2 + number, "doc.open", {"blob": 1}) for number in range(17)],
        request(20, "input.text", {"doc_id": 1, "text": "x" * 1025}),
        request(21, "input.composition", {"doc_id": 1, "phase": "update", "text": "y" * 257, "selection": {"start": 0, "end": 0}}),
        request(22, "render.tile", dict(tile, width=4097)),
        request(23, "render.tile", dict(tile, rect={"x": 1 << 40, "y": 0, "width": 1, "height": 1}, width=4096, height=1)),
        request(24, "render.tile", dict(tile, page=3)),
        request(25, "input.pointer", {"doc_id": 1, "kind": "move", "x": 1e9, "y": -1e9, "button": 0}),
    )
    # Protocol v1 (CORE-013): hello read whatever its v, the platform and runtime, the keys they resolve, the view modes that invalidate, and ranges of an accessibility node's children.
    version_1 = jsonl(
        {"v": 0, "id": 2, "type": "hello", "payload": {"protocol_versions": [0, 1], "shell": {"platform": "macos", "runtime": "browser"}}},
        {"v": 2, "id": 3, "type": "ui.manifest"},
        request(4, "ui.manifest", {"locale": "en"}),
        request(5, "doc.open", {"blob": 1}),
        request(6, "view.set", {"doc_id": 1, "viewport": {"x": 0, "y": 0, "width": 640, "height": 480}, "zoom": 2, "device_scale": 1, "mode": "web", "show_formatting_marks": True}),
        request(7, "view.set", {"doc_id": 1, "viewport": {"x": 0, "y": 0, "width": 800, "height": 480}, "zoom": 1, "device_scale": 1, "mode": "focus"}),
        request(8, "input.text", {"doc_id": 1, "text": "ab"}),
        request(9, "input.key", {"doc_id": 1, "key": "b", "code": "KeyB", "modifiers": {"meta": True}}),
        request(10, "input.key", {"doc_id": 1, "key": "PageDown", "code": "PageDown", "modifiers": {"ctrl": True}}),
        request(11, "input.key", {"doc_id": 1, "key": "и", "code": "KeyB", "modifiers": {"ctrl": True, "alt": True}}),
        request(12, "input.key", {"doc_id": 1, "key": "ArrowLeft", "code": "ArrowLeft", "modifiers": {"shift": True}, "composing": True}),
        request(13, "query.a11y", {"doc_id": 1, "children": {"start": 2, "count": 3}}),
        request(14, "query.a11y", {"doc_id": 1, "node": 1, "children": {"start": 4294967295, "count": 4294967295}}),
        request(15, "query.a11y", {"doc_id": 1, "children": {"start": 0, "count": 0}}),
        request(16, "render.tile", tile),
        request(17, "hello", {"protocol_versions": [1], "shell": {"platform": "windows", "runtime": "native"}}),
    )
    # Protocol v1, part 2 (CORE-014): ranges of text to replace, the selection, hit-testing, the clipboard, and the Arabic paragraph's node. Blob 5 holds PASTED; node 5 is the editable line, node 2 a heading, node 35 the Arabic paragraph.
    version_1_text = jsonl(
        request(2, "doc.open", {"blob": 1}),
        request(3, "view.set", {"doc_id": 1, "viewport": {"x": 0, "y": 0, "width": 816, "height": 1056}, "zoom": 1, "device_scale": 1, "mode": "print"}),
        request(4, "input.text", {"doc_id": 1, "text": "a😀b"}),
        request(5, "input.text", {"doc_id": 1, "text": "x", "replace": {"node": 5, "start": 1, "end": 3}}),
        request(6, "input.text", {"doc_id": 1, "text": "y", "replace": {"node": 5, "start": 2, "end": 1}}),
        request(7, "input.text", {"doc_id": 1, "text": "z", "replace": {"node": 2, "start": 0, "end": 0}}),
        request(8, "input.select", {"doc_id": 1, "anchor": {"node": 5, "offset": 3}, "focus": {"node": 5, "offset": 0}}),
        request(9, "input.key", {"doc_id": 1, "key": "End", "code": "End", "modifiers": {"shift": True}}),
        request(10, "clipboard.copy", {"doc_id": 1}),
        request(11, "clipboard.copy", {"doc_id": 1, "cut": True}),
        request(12, "input.paste", {"doc_id": 1, "items": [{"mime": "image/png", "blob": 3}, {"mime": "text/plain", "blob": 5}]}),
        request(13, "input.paste", {"doc_id": 1, "items": [{"mime": "text/plain", "blob": 3}]}),
        request(14, "query.hit", {"doc_id": 1, "x": 100.5, "y": 100}),
        request(15, "query.hit", {"doc_id": 1, "x": 600, "y": 2300}),
        request(16, "query.hit", {"doc_id": 1, "x": -1e9, "y": 1e9}),
        request(17, "query.a11y", {"doc_id": 1, "node": 35}),
        request(18, "input.composition", {"doc_id": 1, "phase": "update", "text": "かな"}),
        request(19, "input.select", {"doc_id": 1, "anchor": {"node": 5, "offset": 0}, "focus": {"node": 999, "offset": 0}}),
    )
    # Pasting NOT_UTF8 over a selection, with a second text/plain item that the engine skips.
    pasting = jsonl(
        request(2, "doc.open", {"blob": 1}),
        request(3, "input.paste", {"doc_id": 1, "items": [{"mime": "text/plain", "blob": 5}]}),
        request(4, "input.select", {"doc_id": 1, "anchor": {"node": 5, "offset": 0}, "focus": {"node": 5, "offset": 2}}),
        request(5, "input.paste", {"doc_id": 1, "items": [{"mime": "text/plain", "blob": 5}, {"mime": "text/plain", "blob": 3}]}),
        request(6, "query.a11y", {"doc_id": 1, "node": 5}),
    )
    sessions = [document, recording, refusals, limits, version_1, version_1_text]
    return [session(PASTED, messages) for messages in sessions] + [session(NOT_UTF8, pasting)]


def tile_requests() -> List[bytes]:
    """Inputs of engine_tile: a flags byte (bit 0 records the call), the tile's width and height as little-endian 16-bit numbers, and a request of bayan_render_tile, for document 1, which is open (fuzz/src/engine.rs)."""
    def tile(flags: int, width: int, height: int, request_: object) -> bytes:
        text = request_ if isinstance(request_, bytes) else json.dumps(request_, separators=(",", ":")).encode()
        return bytes([flags]) + width.to_bytes(2, "little") + height.to_bytes(2, "little") + text

    whole = {"doc_id": 1, "page": 0, "rect": PAGE}
    return [
        tile(0, 32, 41, whole),
        tile(1, 32, 41, whole),
        tile(0, 64, 48, {"doc_id": 1, "page": 1, "rect": {"x": 5_000_000, "y": -1_000, "width": 3_000_000, "height": 2_000_000}, "width": 64, "height": 48, "zoom": 2, "device_scale": 1.5, "mode": "reference"}),
        tile(1, 7, 3, {"doc_id": 1, "page": 2, "rect": {"x": -(1 << 40), "y": (1 << 40) - 1, "width": 1 << 40, "height": 1}}),
        tile(0, 4096, 1, dict(whole, mode="draft")),
        tile(0, 4097, 1, whole),
        tile(0, 0, 0, whole),
        tile(1, 8, 8, dict(whole, page=3)),
        tile(0, 8, 8, dict(whole, doc_id=2)),
        tile(0, 8, 9, dict(whole, width=8, height=8)),
        tile(1, 8, 8, b"{\"doc_id\":1,\"page\":0,\"rect\":{\"x\":0,\"y\":0,\"width\":1,\"height\":1},\"zoom\":\"\xff\"}"),
    ]


def configurations() -> List[bytes]:
    """Inputs of engine_config: the configurations that engine protocol §3.3 accepts and those it refuses."""
    return [
        b"",
        b"{}",
        b'{"test":null}',
        b'{"test":{}}',
        b'{"test":{"allow_panic":false}}',
        b'{"test":{"allow_panic":true}}',
        b'{"later":{"anything":[1,2.5,null]},"test":{"allow_panic":false}}',
        b'{"test":{"allow_panics":true}}',
        b'{"test":{"allow_panic":"yes"}}',
        b'{"test":true}',
        b"[]",
        b"null",
        b"{",
    ]


# The bounds of an i64, which the measurement readers of bayan-units return.
I64_MAX = 2**63 - 1
I64_MIN = -(2**63)

# How many units of its result one unit of each integer reader's text is (fuzz_targets/ooxml_measures.rs): the BLU of a twip, an EMU, a half-point and an eighth of a point, and the thousandths of a percent in a fiftieth of a percent.
MEASURE_SCALES = (1_270, 2, 12_700, 3_175, 20)

# The units of a universal measure (ST_UniversalMeasure), with their size in BLU.
UNIVERSAL_UNITS = {"mm": 72_000, "cm": 720_000, "in": 1_828_800, "pt": 25_400, "pc": 304_800, "pi": 304_800}


def measure_texts() -> List[bytes]:
    """Texts for ooxml_measures: integers with signs, leading zeros and the white space that XML allows around them; the bounds of an i64 and one beyond them, also of 128 bits; for each integer reader the largest and smallest values whose scaled value fits and one beyond; every unit of a universal measure, negative values, many decimals and halves to round; for each unit the largest whole measure that fits and the next; and the near misses that the readers refuse."""
    texts = ["720", "+720", "-720", "000720", "+000720", "-0", "+0", "0", " 720", "720 ", "\t720\n", "\r\n 720 \t", "1", "5000", "100000", "-21600000"]
    texts += [str(value) for value in (I64_MAX, I64_MIN, I64_MAX + 1, I64_MIN - 1, 2**127 - 1, 2**127, -(2**127), -(2**127) - 1)]
    for scale in MEASURE_SCALES:
        largest, smallest = I64_MAX // scale, -(-I64_MIN // scale)
        texts += [str(largest), str(largest + 1), str(smallest), str(smallest - 1)]
    for unit, size in UNIVERSAL_UNITS.items():
        largest = (I64_MAX - 1) // size
        texts += [f"1{unit}", f"-2.5{unit}", f"0.5{unit}", f"1.5{unit}", f"{largest}{unit}", f"{largest + 1}{unit}", f"-{largest}.999{unit}"]
    texts += ["0.0001mm", "12.345678901234567890123456789012345in", "1.50000000000000000000000000000000000000000pt", "0000000000000000000000000000000000000001.25cm", "-0.0pt", "72.000001pt"]
    texts += ["1e3", "0x10", ".5in", "5.in", "1 pt", "+1pt", "", "1PT", "1.5.5pt", "--1pt", "-pt", "pt", " 1pt", "1pt ", "+", "-", "7 20", "1_000", "1,000", "\uff11\uff12", "\u0663\u0662", "720\u00a0", "\u2003720"]
    return [text.encode() for text in texts]


# A layout JSON as json.loads reads it, or as the functions below write it.
LayoutJson = Dict[str, Any]


def compact(value: object) -> bytes:
    """A value as compact JSON, in UTF-8."""
    return json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()


def points(millis: int) -> float:
    """A length of `millis` thousandths of a point as the layout JSON writes it: a number of points with at most three decimals (Python writes the shortest decimal that reads back as the same double)."""
    return millis / 1000


def blu(millis: int) -> int:
    """The BLU of a length of `millis` thousandths of a point, a multiple of 5 so that it is a whole number (a thousandth of a point is 25.4 BLU)."""
    assert millis % 5 == 0
    return millis * 127 // 5


# Hebrew and Arabic, whose lines are right to left.
RIGHT_TO_LEFT = re.compile("[\u0590-\u08ff]")


def line_glyphs(text: str, baseline: int, font: int) -> List[Dict[str, object]]:
    """A glyph of 11 points for each character of `text`, in display order from left to right, 6 points apart from x = 72: in a right-to-left line the first glyph shows the last character."""
    count = len(text)
    reverse = bool(RIGHT_TO_LEFT.search(text))
    return [
        {"offset": count - 1 - position if reverse else position, "length": 1, "x": points(72_000 + 6_000 * position), "y": points(baseline), "advance": points(6_000), "font": font, "size": points(11_000)}
        for position in range(count)
    ]


def engine_layout(pages: Sequence[Sequence[str]]) -> LayoutJson:
    """The layout JSON that BayanDocs' engine would write for pages of these lines (lab/schema/layout-json.md): offsets in the document that count each line and a line feed after it, a baseline every 14.4 points from 86.4, and a glyph for each character, in Carlito or, in a right-to-left line, Noto Sans Hebrew."""
    offset = 0
    out = []
    for lines in pages:
        page: LayoutJson = {"width": 612.0, "height": 792.0, "start": offset}
        page_lines = []
        for index, text in enumerate(lines):
            baseline = 86_400 + 14_400 * index
            reverse = bool(RIGHT_TO_LEFT.search(text))
            page_lines.append({"start": offset, "end": offset + len(text), "text": text, "direction": "rtl" if reverse else "ltr", "baseline": points(baseline), "glyphs": line_glyphs(text, baseline, 1 if reverse else 0)})
            offset += len(text) + 1
        page["lines"] = page_lines
        out.append(page)
    fonts = [{"name": "Carlito", "family": "Carlito"}, {"name": "NotoSansHebrew-Regular", "family": "Noto Sans Hebrew"}]
    return {"schema": "urn:bayandocs:lab:layout:v1", "source": "engine", "producer": "fuzz/ci.py seeds", "text_offsets": "document", "line_coverage": "all", "page_count": len(out), "fonts": fonts, "pages": out}


def pdf_layout(pages: Sequence[Sequence[str]]) -> LayoutJson:
    """The layout JSON that the PDF extractor would write for pages of these lines: the same offsets, which in its own text stream (text_offsets `lines`) count each line and a line feed after it too, and on every page a rule and its count of skipped glyphs."""
    layout = engine_layout(pages)
    layout.update(source="pdf", producer="bayan-lab pdf-extract 1", text_offsets="lines")
    for page in layout["pages"]:
        page["elements"] = [{"kind": "rule", "x0": 72.0, "y0": 700.0, "x1": 540.0, "y1": 700.5}]
        page["skipped_glyphs"] = 0
    return layout


def every_field(layout: LayoutJson) -> LayoutJson:
    """`layout` (of engine_layout) with every field that the engine can give: the BLU of every length, glyph identifiers, an element of each kind and a count of skipped glyphs."""
    layout = copy.deepcopy(layout)
    for page in layout["pages"]:
        page.update(width_blu=blu(612_000), height_blu=blu(792_000), skipped_glyphs=0)
        page["elements"] = [
            {"kind": kind, "x0": points(x0), "y0": points(y0), "x1": points(x1), "y1": points(y1), "x0_blu": blu(x0), "y0_blu": blu(y0), "x1_blu": blu(x1), "y1_blu": blu(y1)}
            for kind, x0, y0, x1, y1 in (("image", 72_000, 400_000, 272_000, 550_000), ("rule", 72_000, 700_000, 540_000, 700_500), ("cell", 300_000, 400_000, 540_000, 420_000))
        ]
        for line in page["lines"]:
            line["baseline_blu"] = blu(round(line["baseline"] * 1000))
            for glyph in line["glyphs"]:
                glyph.update(gid=36 + glyph["offset"], x_blu=blu(round(glyph["x"] * 1000)), y_blu=blu(round(glyph["y"] * 1000)), advance_blu=blu(6_000), size_blu=blu(11_000))
    return layout


def zeros(layout: LayoutJson) -> LayoutJson:
    """`layout` (of every_field) with the optional numbers that may be zero at zero, in points and in BLU: the first glyph of each line the font's glyph 0 (`.notdef`) at the page's origin with no advance, the first line of each page on the page's top edge, and the top left corner of each element at the page's origin; so that a writer that drops a zero from an optional field fails the round trip of layout_json."""
    layout = copy.deepcopy(layout)
    for page in layout["pages"]:
        page["lines"][0].update(baseline=0.0, baseline_blu=0)
        for line in page["lines"]:
            line["glyphs"][0].update(gid=0, x=0.0, x_blu=0, y=0.0, y_blu=0, advance=0.0, advance_blu=0)
        for element in page["elements"]:
            element.update(x0=0.0, x0_blu=0, y0=0.0, y0_blu=0)
    return layout


def clustered(layout: LayoutJson) -> LayoutJson:
    """`layout` with a last line on its first page whose glyphs show a ligature (one glyph, three characters), a cluster (two glyphs of a letter and its combining accent, which share their two characters) and a glyph that shows no character."""
    layout = copy.deepcopy(layout)
    page = layout["pages"][0]
    text = "office cafe\u0301"
    baseline = 86_400 + 14_400 * len(page["lines"])
    glyphs = line_glyphs(text, baseline, 0)
    # "ffi" as one glyph, and the "e" and its accent as two glyphs of one cluster.
    glyphs[1].update(length=3)
    del glyphs[2:4]
    glyphs[-2].update(length=2)
    glyphs[-1].update(offset=glyphs[-2]["offset"], length=2)
    glyphs.append(dict(glyphs[0], offset=len(text), length=0, x=points(140_000)))
    end = page["lines"][-1]["end"] + 1 if page["lines"] else page["start"]
    page["lines"].append({"start": end, "end": end + len(text), "text": text, "direction": "ltr", "baseline": points(baseline), "glyphs": glyphs})
    # The offsets of the lines after it move by the new line.
    for later in layout["pages"][1:]:
        later["start"] += len(text) + 1
        for line in later["lines"]:
            line["start"] += len(text) + 1
            line["end"] += len(text) + 1
    return layout


def without_glyphs(layout: LayoutJson) -> LayoutJson:
    """`layout` without the glyphs of its lines, which the engine's layouts may leave out."""
    layout = copy.deepcopy(layout)
    for page in layout["pages"]:
        for line in page["lines"]:
            line.pop("glyphs", None)
    return layout


def word_layout() -> LayoutJson:
    """The layout JSON that Word's object model would give through the harness of LAB-002: page sizes and the positions where pages and sampled lines start, no glyphs and no fonts."""
    pages = [{"width": 612.0, "height": 792.0, "start": start, "lines": [{"start": start}, {"start": start + 64}]} for start in (0, 2311)]
    return {"schema": "urn:bayandocs:lab:layout:v1", "source": "word", "producer": "Word ground-truth harness", "text_offsets": "document", "line_coverage": "sampled", "page_count": 2, "fonts": [], "pages": pages}


def shortened(layout: LayoutJson, lines: int, elements: int) -> LayoutJson:
    """`layout` with at most `lines` lines and `elements` elements on each page, and its offsets counted again where they count its own lines."""
    layout = copy.deepcopy(layout)
    stream = 0
    for page in layout["pages"]:
        page["lines"] = page["lines"][:lines]
        if page.get("elements") is not None:
            page["elements"] = page["elements"][:elements]
        if layout["text_offsets"] == "lines":
            if "start" in page:
                page["start"] = stream
            for line in page["lines"]:
                line["start"] = stream
                line["end"] = stream + len(line["text"])
                stream = line["end"] + 1
    return layout


# The text of the synthetic layouts of layout_json and layout_compare: two pages, with a right-to-left line.
LAYOUT_PAGES = (
    ("Heading of the page", "The quick brown fox jumps over", "the lazy dog, and runs away.", "שלום עולם, שורה מימין לשמאל"),
    ("Second page, its first line", "and its last line"),
)


def layout_samples() -> List[LayoutJson]:
    """The sample layout JSON files of lab/schema/samples/, in the order of their names."""
    return [json.loads(sample.read_bytes()) for sample in sorted(LAYOUT_SAMPLES.glob("*.json"))]


def layouts() -> List[bytes]:
    """Inputs of layout_json: the samples of lab/schema/samples/ as compact JSON, whose committed form can be longer than an input; small layouts of every producer with every kind of field, a ligature, a cluster and a glyph that shows no character, an empty one, and one whose optional numbers are zero where they may be (`zeros`); and copies of them that each break one rule of Layout::check or of the JSON (lab/schema/layout-json.md)."""
    engine = every_field(engine_layout(LAYOUT_PAGES))
    pdf = clustered(pdf_layout(LAYOUT_PAGES))
    word = word_layout()
    empty = dict(engine_layout([]), producer="an empty layout")
    kept = [compact(sample) for sample in layout_samples()] + [compact(layout) for layout in (engine, pdf, word, empty, engine_layout(LAYOUT_PAGES), zeros(engine))]

    def broken(base: LayoutJson, change: Callable[[LayoutJson], object]) -> bytes:
        layout = copy.deepcopy(base)
        change(layout)
        return compact(layout)

    def first(layout: LayoutJson) -> LayoutJson:
        return layout["pages"][0]["lines"][0]

    def first_glyph(layout: LayoutJson) -> LayoutJson:
        return first(layout)["glyphs"][0]

    changes: List[Tuple[LayoutJson, Callable[[LayoutJson], object]]] = [
        (engine, lambda layout: layout.update(producer="")),
        (engine, lambda layout: layout.update(producer="p" * 257)),
        (engine, lambda layout: layout.update(producer="a\u0007b")),
        (engine, lambda layout: layout.update(page_count=layout["page_count"] + 1)),
        (engine, lambda layout: layout["fonts"][0].update(name="")),
        (engine, lambda layout: layout["fonts"][1].update(family="f" * 257)),
        (pdf, lambda layout: layout.update(text_offsets="document")),
        (pdf, lambda layout: layout["pages"][0].pop("elements")),
        (pdf, lambda layout: layout["pages"][1].pop("skipped_glyphs")),
        (pdf, lambda layout: first(layout).pop("direction")),
        (pdf, lambda layout: first(layout).pop("baseline")),
        (pdf, lambda layout: first(layout).pop("glyphs")),
        (word, lambda layout: layout.update(text_offsets="lines")),
        (engine, lambda layout: layout["pages"][0].update(width=0.0)),
        (engine, lambda layout: layout["pages"][1].update(height=-1.0)),
        # 13 BLU more is half a thousandth of a point more, which rounds to the next thousandth.
        (engine, lambda layout: layout["pages"][0].update(width_blu=layout["pages"][0]["width_blu"] + 13)),
        (pdf, lambda layout: layout["pages"][1].update(start=layout["pages"][1]["start"] + 1)),
        (pdf, lambda layout: first(layout).update(start=1)),
        (pdf, lambda layout: first(layout).update(end=first(layout)["end"] + 1)),
        (pdf, lambda layout: first(layout).pop("text")),
        (engine, lambda layout: layout["pages"][1]["lines"][0].update(start=0)),
        (engine, lambda layout: first(layout).update(start=5, end=0)),
        (engine, lambda layout: first(layout).pop("baseline")),
        (engine, lambda layout: first(layout).pop("text")),
        (engine, lambda layout: first_glyph(layout).update(offset=1000)),
        (engine, lambda layout: first_glyph(layout).update(font=7)),
        (engine, lambda layout: first_glyph(layout).update(size=0.0)),
        (engine, lambda layout: first_glyph(layout).update(x_blu=first_glyph(layout)["x_blu"] + 13)),
        (engine, lambda layout: first(layout)["glyphs"][1].update(offset=0, length=2)),
        (engine, lambda layout: layout["pages"][0]["elements"][0].update(x1=-1.0)),
        (engine, lambda layout: layout["pages"][0]["elements"][1].update(y0_blu=0)),
        (engine, lambda layout: first(layout).update(text="Heading\u0001of the page")),
        (engine, lambda layout: first(layout).update(text="Heading\ufffeof the page")),
        (engine, lambda layout: first(layout).update(text="Heading\ufdd0of the page")),
        (engine, lambda layout: layout.update(extra=1)),
        (engine, lambda layout: layout.pop("fonts")),
        (engine, lambda layout: layout.update(schema="urn:bayandocs:lab:layout:v2")),
        (engine, lambda layout: first(layout).update(baseline=86.4001)),
        (engine, lambda layout: layout["pages"][0].update(width=1e10)),
        (engine, lambda layout: layout["pages"][0].update(width="612")),
    ]
    return kept + [broken(base, change) for base, change in changes] + [b"{", compact(engine) + b"x"]


def layout_pairs() -> List[bytes]:
    """Inputs of layout_compare: the reference's layout JSON and the candidate's, each compact, with a NUL byte between them. The same layout twice; a page break and a line break that moved; a glyph that moved; a line that the candidate lacks, and a label that it has more; a right-to-left line whose glyphs differ; a long paragraph with a word more, long enough for the alignment's anchors; and the samples of lab/schema/samples/, the two from PDFs cut to their first lines so that two fit in an input of 64 KiB."""
    base = engine_layout(LAYOUT_PAGES)
    first, second = (list(page) for page in LAYOUT_PAGES)
    moved_glyph = copy.deepcopy(base)
    moved_glyph["pages"][0]["lines"][1]["glyphs"][3]["x"] += 1.5
    ligature = copy.deepcopy(base)
    rtl = ligature["pages"][0]["lines"][3]["glyphs"]
    rtl[0].update(offset=rtl[1]["offset"], length=2)
    del rtl[1]
    paragraph = " ".join(f"word{number} of a long paragraph that wraps" for number in range(40))
    changed = paragraph.replace("word0 ", "First ").replace("word20 ", "word20 and one more ").replace("word39 ", "last ")
    wrapped, rewrapped = (without_glyphs(engine_layout([[text[start : start + 60] for start in range(0, len(text), 60)]])) for text in (paragraph, changed))
    samples = {sample.name: json.loads(sample.read_bytes()) for sample in sorted(LAYOUT_SAMPLES.glob("*.json"))}
    chromium = shortened(samples["pdf-chromium.json"], 4, 3)
    libreoffice = shortened(samples["pdf-libreoffice.json"], 4, 3)
    pairs = [
        (base, base),
        (base, engine_layout([first + second[:1], second[1:]])),
        (base, engine_layout([[first[0], "The quick brown fox jumps", "over the lazy dog, and runs away.", first[3]], second])),
        (base, moved_glyph),
        (base, engine_layout([first[1:], second])),
        (base, engine_layout([["1. " + first[0]] + first[1:], second])),
        (base, ligature),
        (pdf_layout(LAYOUT_PAGES), base),
        (wrapped, rewrapped),
        (samples["engine.json"], samples["engine.json"]),
        (samples["word.json"], samples["engine.json"]),
        (libreoffice, samples["engine.json"]),
        (chromium, libreoffice),
    ]
    return [compact(reference) + b"\0" + compact(candidate) for reference, candidate in pairs]


def seeds(output: Path) -> Dict[str, int]:
    """Writes the seeds of every target into output/<target>/, each named by the SHA-1 of its content, as libFuzzer names its inputs, and returns how many each target has."""
    kinds: Dict[str, List[bytes]] = {"documents": [], "content_types": [], "relationships": [], "core_properties": [], "xml_parts": []}
    for document in sorted(DOCUMENTS.glob("*.docx")):
        kinds["documents"].append(document.read_bytes())
        # Test files of this repository, not hostile input.
        with zipfile.ZipFile(document) as archive:
            for info in sorted(archive.infolist(), key=lambda info: info.filename):
                name = info.filename
                part = archive.read(info)
                if name == "[Content_Types].xml":
                    kinds["content_types"].append(part)
                elif name.endswith(".rels"):
                    kinds["relationships"].append(part)
                elif name == "docProps/core.xml":
                    kinds["core_properties"].append(part)
                if name.endswith((".xml", ".rels")) and len(part) <= XML_SEED_LIMIT:
                    kinds["xml_parts"].append(part)
    kinds["xml_parts"] += [sample.read_bytes() for sample in sorted(XML_SAMPLES.glob("*.xml"))]
    kinds["configured_xml_parts"] = [bytes([configuration]) + part for part in kinds["xml_parts"] for configuration in MC_CONFIGURATIONS]
    kinds["pdfs"] = [pdf.read_bytes() for pdf in sorted(PDFS.glob("*.pdf"))] + synthetic_pdfs()
    # The hint reader reads a whole package or, for any other input, a main document part.
    main_parts = []
    for document in sorted(DOCUMENTS.glob("*.docx")):
        with zipfile.ZipFile(document) as archive:
            part = archive.read("word/document.xml")
            if len(part) <= TARGETS["docx_hints"].max_len:
                main_parts.append(part)
    kinds["hint_documents"] = kinds["documents"] + main_parts + synthetic_hint_parts()
    # The scanner reads a whole package or, for any other input, one part that the target puts into a package: the documents and the container variants of the safety check, and each part of the documents that the tagger reads, after its number in SCAN_PARTS, with the synthetic main document parts of docx_hints and of the safety check.
    scan_parts = []
    for document in sorted(DOCUMENTS.glob("*.docx")):
        with zipfile.ZipFile(document) as archive:
            for info in sorted(archive.infolist(), key=lambda info: info.filename):
                number = scan_part(info.filename)
                part = archive.read(info)
                if number is not None and 1 + len(part) <= TARGETS["lab_scan"].max_len:
                    scan_parts.append(bytes([number]) + part)
    kinds["scan_inputs"] = kinds["documents"] + container_variants() + scan_parts + [bytes([0]) + part for part in synthetic_hint_parts() + synthetic_vetting_parts()]
    kinds["engine_sessions"] = engine_sessions()
    kinds["tile_requests"] = tile_requests()
    kinds["configurations"] = configurations()
    kinds["recordings"] = [recording.read_bytes() for recording in sorted(RECORDINGS.glob("*.json"))]
    kinds["measures"] = measure_texts()
    kinds["layouts"] = layouts()
    kinds["layout_pairs"] = layout_pairs()
    counts = {}
    for name, target in TARGETS.items():
        folder = output / name
        folder.mkdir(parents=True, exist_ok=True)
        for data in kinds[target.seeds] if target.seeds else []:
            (folder / hashlib.sha1(data).hexdigest()).write_bytes(data)
        counts[name] = sum(1 for _ in folder.iterdir())
    return counts


@dataclasses.dataclass
class Result:
    """What fuzzing or minimizing one target gave."""

    target: str
    # How long the target ran, measured: one that fails stops before its time is up.
    seconds: int = 0
    status: str = "passed"
    problems: List[str] = dataclasses.field(default_factory=list)
    stats: Dict[str, int] = dataclasses.field(default_factory=dict)
    corpus: str = ""
    log: Optional[Path] = None
    # The folder where libFuzzer keeps the inputs that fail.
    artifacts: Optional[Path] = None


def parse_log(text: str) -> Dict[str, int]:
    """The figures of a libFuzzer log: the executions, coverage (edges and features) and corpus size of its last status line, and the final statistics (-print_final_stats=1)."""
    stats: Dict[str, int] = {}
    lines = STATUS_LINE.findall(text)
    if lines:
        runs, edges, features, inputs, _ = lines[-1]
        stats.update(runs=int(runs), edges=int(edges), features=int(features), inputs=int(inputs))
    for name, value in FINAL_STAT.findall(text):
        stats[name] = int(value)
    return stats


def last_corpus_size(text: str) -> str:
    """The corpus size of the last status line, as libFuzzer writes it (for example 469/8922Kb)."""
    lines = STATUS_LINE.findall(text)
    return f"{lines[-1][3]}/{lines[-1][4]}" if lines else ""


def failures(artifacts: Path) -> List[str]:
    """The inputs that libFuzzer kept in `artifacts` because they crashed, timed out, ran out of memory or leaked."""
    if not artifacts.is_dir():
        return []
    return sorted(path.name for path in artifacts.iterdir() if path.name.startswith(tuple(FAILURE_PREFIXES)))


def kinds(inputs: Sequence[str]) -> List[str]:
    """The kinds of failure that the names of the inputs libFuzzer kept give, in the order of FAILURE_PREFIXES. libFuzzer chooses the start of a name by what went wrong; the rest is the input's SHA-1, which is not shown."""
    return [kind for prefix, kind in FAILURE_PREFIXES.items() if any(name.startswith(prefix) for name in inputs)]


def environment() -> Dict[str, str]:
    """The environment of a target: this one, with cargo-fuzz's options for AddressSanitizer first, so that options the caller set still win."""
    env = dict(os.environ)
    env["ASAN_OPTIONS"] = ":".join(option for option in (ASAN_OPTIONS, env.get("ASAN_OPTIONS")) if option)
    return env


def binary(name: str, binaries: Path) -> Path:
    path = binaries / name
    if not path.is_file():
        raise SystemExit(f"ci.py: {path} does not exist; build the targets first: cargo +nightly-2026-12-23 fuzz build --target x86_64-unknown-linux-gnu")
    return path


def fuzz_command(name: str, seconds: int, seeds_dir: Path, work: Path, binaries: Path) -> List[str]:
    """The command that fuzzes one target with its settings in TARGETS."""
    target = TARGETS[name]
    command = [
        str(binary(name, binaries)),
        f"-max_total_time={seconds * target.share}",
        f"-max_len={target.max_len}",
        f"-timeout={target.timeout}",
        f"-rss_limit_mb={RSS_LIMIT_MB}",
        "-print_final_stats=1",
        f"-artifact_prefix={work / 'artifacts' / name}/",
    ]
    if target.long_inputs:
        command.append("-len_control=0")
    if target.dictionary:
        command.append(f"-dict={FUZZ / 'dictionaries' / target.dictionary}")
    # libFuzzer adds what it finds to the first folder; the seeds are only read.
    command += [str(work / "corpus" / name), str(seeds_dir / name)]
    return command


def merge_command(name: str, work: Path, binaries: Path) -> List[str]:
    """The command that copies the inputs of a target's corpus that its coverage needs into WORK/minimized/<target>."""
    target = TARGETS[name]
    return [
        str(binary(name, binaries)),
        "-merge=1",
        f"-max_len={target.max_len}",
        f"-timeout={target.timeout}",
        f"-rss_limit_mb={RSS_LIMIT_MB}",
        f"-artifact_prefix={work / 'artifacts' / name}/",
        str(work / "minimized" / name),
        str(work / "corpus" / name),
    ]


def run_one(command: List[str], log: Path) -> Tuple[int, float]:
    """Runs a command with its output in `log`, and returns its exit code and the seconds it took."""
    start = time.monotonic()
    with log.open("wb") as output:
        code = subprocess.run(command, stdout=output, stderr=subprocess.STDOUT, env=environment(), check=False).returncode
    return code, time.monotonic() - start


def in_github_actions() -> bool:
    return os.environ.get("GITHUB_ACTIONS") == "true"


def show(result: Result, line: str) -> None:
    """Prints a target's result, which for a failure is the kind of failure and nothing else; in GitHub Actions a failure also becomes an annotation of the run, and elsewhere ci.py says where its log and inputs are. It never prints a log, because the job log of GitHub Actions is public: libFuzzer writes the input that failed into the log (in hex, as text and in Base64, if it has at most 256 bytes), and an input that ran slowly too (in Base64)."""
    print(line, flush=True)
    if result.status in ("passed", "empty", "parked"):
        return
    if in_github_actions():
        # Nothing in it comes from the target's output, so it needs no protection from workflow commands.
        print(f"::error title=Fuzzing {result.target}::{'; '.join(result.problems)}", flush=True)
    else:
        print(f"  the log is {result.log}, the inputs that failed are in {result.artifacts}/", flush=True)


def run(names: Sequence[str], seconds: int, jobs: int, seeds_dir: Path, work: Path, binaries: Path) -> List[Result]:
    """Fuzzes each target for its share of `seconds`, `jobs` at a time and the longest first, and returns the results in the order of TARGETS."""
    (work / "logs").mkdir(parents=True, exist_ok=True)
    for name in names:
        (work / "corpus" / name).mkdir(parents=True, exist_ok=True)
        (work / "artifacts" / name).mkdir(parents=True, exist_ok=True)
        (seeds_dir / name).mkdir(parents=True, exist_ok=True)
    commands = {name: fuzz_command(name, seconds, seeds_dir, work, binaries) for name in names}
    order = sorted(names, key=lambda name: -TARGETS[name].share)
    results = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
        running = {pool.submit(run_one, commands[name], work / "logs" / f"{name}.log"): name for name in order}
        for future in concurrent.futures.as_completed(running):
            name = running[future]
            code, elapsed = future.result()
            result = Result(name, round(elapsed), log=work / "logs" / f"{name}.log", artifacts=work / "artifacts" / name)
            kept = failures(result.artifacts)
            if code != 0 or kept:
                # The log of a target that failed is not even read: libFuzzer wrote the input into it.
                result.status = "failed"
                result.problems = kinds(kept) or [f"libFuzzer exited with {code} and kept no input"]
                show(result, f"{name}: {status_of(result)}")
            else:
                text = result.log.read_text(errors="replace")
                result.stats = parse_log(text)
                result.corpus = last_corpus_size(text)
                show(result, f"{name}: {result.status} after {result.seconds} s, {result.stats.get('runs', 0):,} runs, coverage {result.stats.get('edges', 0):,} edges and {result.stats.get('features', 0):,} features")
            results[name] = result
    return [results[name] for name in TARGETS if name in results]


def minimize(names: Sequence[str], jobs: int, work: Path, binaries: Path) -> List[Result]:
    """Minimizes the corpus of each target in place, `jobs` at a time, and returns the results in the order of TARGETS."""
    (work / "logs").mkdir(parents=True, exist_ok=True)
    results = {}
    pending = {}
    # The inputs that had failed before, such as in this job's fuzzing: only those that merging keeps are its own.
    failed_before: Dict[str, Set[str]] = {}
    for name in names:
        corpus = work / "corpus" / name
        result = Result(name, log=work / "logs" / f"{name}-minimize.log", artifacts=work / "artifacts" / name)
        if not corpus.is_dir() or not any(corpus.iterdir()):
            result.status = "empty"
            results[name] = result
            continue
        result.stats["before"] = sum(1 for _ in corpus.iterdir())
        minimized = work / "minimized" / name
        shutil.rmtree(minimized, ignore_errors=True)
        minimized.mkdir(parents=True)
        result.artifacts.mkdir(parents=True, exist_ok=True)
        failed_before[name] = set(failures(result.artifacts))
        pending[name] = result
    with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
        running = {pool.submit(run_one, merge_command(name, work, binaries), result.log): name for name, result in pending.items()}
        for future in concurrent.futures.as_completed(running):
            name = running[future]
            result = pending[name]
            text = result.log.read_text(errors="replace")
            merged = MERGE_RESULT.findall(text)
            code, _ = future.result()
            kept = [input_name for input_name in failures(result.artifacts) if input_name not in failed_before[name]]
            # Merging runs the inputs in a process that it restarts after a crash, so a report in its log is a failure too. The report is never shown: libFuzzer writes the input that caused it next to it.
            reported = any("ERROR: libFuzzer" in line or "==ERROR:" in line for line in text.splitlines())
            if code != 0 or not merged or reported or kept:
                result.status = "failed"
                problems = [f"merging exited with {code}"] if code != 0 else []
                problems += [] if merged else ["merging printed no MERGE-OUTER summary"]
                problems += ["merging reported a failure"] if reported else []
                result.problems = kinds(kept) or problems
            else:
                inputs, features, edges = (int(value) for value in merged[-1])
                result.stats.update(after=inputs, features=features, edges=edges)
                corpus = work / "corpus" / name
                shutil.rmtree(corpus)
                (work / "minimized" / name).rename(corpus)
            results[name] = result
            if result.status == "failed":
                show(result, f"{name}: minimizing {status_of(result)}")
            else:
                show(result, f"{name}: corpus {result.status}, {result.stats.get('before', 0):,} inputs before and {result.stats.get('after', 0):,} after, coverage without the seeds {result.stats.get('edges', 0):,} edges and {result.stats.get('features', 0):,} features")
    return [results[name] for name in TARGETS if name in results]


def status_of(result: Result) -> str:
    return result.status if not result.problems else f"{result.status}: {'; '.join(result.problems)}"


def run_table(results: Sequence[Result]) -> str:
    rows = [
        "| Target | Result | Time | Executions | Per second | Coverage (edges / features) | Corpus at the end | Peak memory | Inputs up to |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for result in results:
        if result.status in ("failed", "parked"):
            # Of a failure, only the target and the kind (README.md, "When a run fails"); a parked target did not run.
            rows.append(f"| `{result.target}` | {status_of(result)} |" + " |" * 7)
            continue
        stats = result.stats
        rows.append(
            f"| `{result.target}` | {status_of(result)} | {result.seconds} s | {stats.get('number_of_executed_units', stats.get('runs', 0)):,} | {stats.get('average_exec_per_sec', 0):,} "
            f"| {stats.get('edges', 0):,} / {stats.get('features', 0):,} | {result.corpus} | {stats.get('peak_rss_mb', 0):,} MB | {TARGETS[result.target].max_len >> 10} KiB |"
        )
    return "\n".join(rows)


def minimize_table(results: Sequence[Result]) -> str:
    # libFuzzer never copies the seeds into the corpus, and every run reads them again, so a minimized corpus can reach less than the run that fuzzed with the seeds.
    rows = ["| Target | Result | Inputs before | Inputs after | Coverage without the seeds (edges / features) |", "|---|---|---|---|---|"]
    for result in results:
        if result.status in ("failed", "parked"):
            rows.append(f"| `{result.target}` | {status_of(result)} |" + " |" * 3)
            continue
        stats = result.stats
        rows.append(f"| `{result.target}` | {status_of(result)} | {stats.get('before', 0):,} | {stats.get('after', 0):,} | {stats.get('edges', 0):,} / {stats.get('features', 0):,} |")
    return "\n".join(rows)


# Below the table of a run in GitHub Actions in which a target failed.
KEPT_PRIVATE = (
    "Of a target that failed, only the kind of failure is shown. Its input and its log, which holds the input, can disclose a vulnerability, "
    "so they are neither uploaded nor printed, and GitHub deletes them with the runner after the job. "
    'Reproduce the failure privately and report it as fuzz/README.md explains ("When a run fails").'
)


def summarize(title: str, table: str, failed: bool) -> None:
    """Prints the table, and adds it to the job summary in GitHub Actions, with KEPT_PRIVATE if a target failed."""
    text = f"### {title}\n\n{table}\n"
    if failed and in_github_actions():
        text += f"\n{KEPT_PRIVATE}\n"
    print(text, flush=True)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as file:
            file.write(text + "\n")


def parked_results(names: Sequence[str]) -> List[Result]:
    """The results of parked targets, which an automatic run leaves out: each listed as parked, and shown as such."""
    results = []
    for name in names:
        result = Result(name, status="parked")
        show(result, f"{name}: parked, not fuzzed by the automatic runs (fuzz/ci.py, TARGETS)")
        results.append(result)
    return results


def in_order(results: Sequence[Result]) -> List[Result]:
    """Results in the order of TARGETS."""
    by_name = {result.target: result for result in results}
    return [by_name[name] for name in TARGETS if name in by_name]


def selected(arguments: argparse.Namespace) -> List[str]:
    """The targets that the command line names, in the order of TARGETS; with --all, every target, after checking that TARGETS matches Cargo.toml."""
    if arguments.all:
        problems = check_targets(fuzz_targets_in_manifest())
        if problems:
            raise SystemExit("ci.py: " + "; ".join(problems))
        return list(TARGETS)
    unknown = [name for name in arguments.targets if name not in TARGETS]
    if unknown or not arguments.targets:
        raise SystemExit(f"ci.py: name targets or give --all; unknown: {', '.join(unknown) or 'none'}; known: {', '.join(TARGETS)}")
    return [name for name in TARGETS if name in arguments.targets]


# The paths that can change what the fuzz targets build, read or run (CORE-015). `decide` fuzzes a pull request or a merge group only if it changes one of them, or if it cannot tell; scheduled and manual runs always fuzz. A folder ends with a slash and holds everything below it; any other entry is one file. test_ci.py keeps the list complete: every crate that the targets build from a folder of this repository, directly or through another, every folder from which `seeds` reads, every file that the gate's DATA_FILES lists for those crates and every file that this workspace compiles in from elsewhere must lie in it.
FUZZED_PATHS = (
    # The crates that the targets build from folders of this repository.
    "crates/bayan-crdt/",
    "crates/bayan-engine/",
    "crates/bayan-opc/",
    "crates/bayan-units/",
    "crates/bayan-xml/",
    "lab/bayan-lab/",
    "lab/bayan-lab-compare/",
    "lab/bayan-lab-layout/",
    # The sample layouts, which the seeds of layout_json and layout_compare come from and bayan-lab-layout's tests compile in.
    "lab/schema/samples/",
    # This workspace: the targets, their harness, ci.py, the dictionaries, Cargo.lock and deny.toml.
    "fuzz/",
    # The crates take their dependencies' versions, their lints and their settings from the root manifest, and Cargo reads .cargo/config.toml when it builds them.
    "Cargo.toml",
    ".cargo/",
    # Clippy lints this workspace with the stable toolchain that rustup chooses from the root's rust-toolchain.toml, or from a rust-toolchain, which rustup prefers, and with the settings of the root's clippy.toml, or of a .clippy.toml, which Clippy prefers. The gate refuses both other spellings; listing them keeps the list right without relying on that.
    "clippy.toml",
    ".clippy.toml",
    "rust-toolchain.toml",
    "rust-toolchain",
    # The workflow that runs all of this.
    ".github/workflows/fuzz.yml",
    # The bytes that a checkout writes for the files below the folder of a .gitattributes, the seeds among them; one in a folder above a fuzzed path counts too (fuzzed_entry).
    ".gitattributes",
)

# What `decide` writes as its step output `fuzz` when nothing is to be fuzzed; any other value, or none, fuzzes (the workflow's conditions are `steps.decide.outputs.fuzz != 'false'`).
NOTHING_TO_FUZZ = "false"

# A Git object ID: a SHA-1 or a SHA-256, in lowercase hexadecimal.
OBJECT_ID = re.compile(r"[0-9a-f]{40}|[0-9a-f]{64}")


def fuzzed_entry(name: bytes) -> Optional[str]:
    """The entry of FUZZED_PATHS that a path changes, given as Git writes it (from the root, with a slash between folders), if any; a `.gitattributes` in a folder above a fuzzed path gives `.gitattributes`."""
    for entry in FUZZED_PATHS:
        path = entry.encode()
        if name == path or (path.endswith(b"/") and name.startswith(path)):
            return entry
    folder, _, file = name.rpartition(b"/")
    if file == b".gitattributes" and any(entry.encode().startswith(folder + b"/") for entry in FUZZED_PATHS):
        return ".gitattributes"
    return None


class UnhandledEvent(Exception):
    """An event that the fuzzing workflow does not handle, which fails the job."""


class Unsure(Exception):
    """Why `decide` cannot tell whether a fuzzed path changed: a sentence that names commit IDs and Git's commands at most, never a file name or anything else that Git or the event wrote."""


@dataclasses.dataclass
class Decision:
    """What `decide` found: whether to fuzz, and the sentences that say what it compared and why, which name commit IDs, counts and entries of FUZZED_PATHS only."""

    fuzz: bool
    lines: List[str]


def git(repository: Path, *arguments: str) -> Tuple[int, bytes]:
    """Runs `git <arguments>` in `repository` and returns its exit code and its standard output. Both of its outputs are captured and never shown: Git writes file names, which a pull request chooses and which can hold a line feed and a workflow command that the runner would obey."""
    command = ["git", "-C", str(repository), *arguments]
    try:
        process = subprocess.run(command, capture_output=True, check=False, env=dict(os.environ, GIT_TERMINAL_PROMPT="0", LC_ALL="C"))
    except OSError as error:
        raise Unsure(f"`git {arguments[0]}` could not be started") from error
    return process.returncode, process.stdout


def git_output(repository: Path, *arguments: str) -> bytes:
    """The standard output of a Git command that must succeed."""
    code, output = git(repository, *arguments)
    if code != 0:
        raise Unsure(f"`git {arguments[0]}` failed with exit code {code}")
    return output


def commit_ids(output: bytes) -> List[str]:
    """The object IDs that a Git command wrote, separated by white space, each checked."""
    ids = output.decode("ascii", errors="replace").split()
    if not ids or not all(OBJECT_ID.fullmatch(value) for value in ids):
        raise Unsure("Git wrote something that is not an object ID")
    return ids


def event_id(event: object, *keys: str) -> str:
    """The object ID at `keys` in the event, checked."""
    value = event
    for key in keys:
        value = value.get(key) if isinstance(value, dict) else None
    field = ".".join(keys)
    if not isinstance(value, str) or not OBJECT_ID.fullmatch(value):
        raise Unsure(f"the event's {field} is not an object ID")
    return value


def require_commit(repository: Path, commit: str) -> None:
    """Fails unless the checkout holds `commit` (an object ID already checked)."""
    code, output = git(repository, "cat-file", "-t", commit)
    if code != 0 or output.strip() != b"commit":
        raise Unsure(f"the checkout does not hold the commit {commit} (`git cat-file` failed or found no commit)")


def require_ancestor(repository: Path, ancestor: str, descendant: str, what: str) -> None:
    """Fails unless `ancestor` is an ancestor of `descendant`, or the same commit."""
    code, _ = git(repository, "merge-base", "--is-ancestor", ancestor, descendant)
    if code == 1:
        raise Unsure(what)
    if code != 0:
        raise Unsure(f"`git merge-base` failed with exit code {code}")


def compared(repository: Path, event_name: str, event: object) -> Tuple[str, str, str]:
    """The two commits whose difference decides, with a sentence that says what they are, after checking that the checkout and the event agree: for a pull request, the merge base of its head and its base and its head, in a checkout that is GitHub's merge commit of the two; for a merge group, its base commit and its head, which the checkout must be."""
    if event_name == "pull_request":
        base = event_id(event, "pull_request", "base", "sha")
        head = event_id(event, "pull_request", "head", "sha")
    else:
        base = event_id(event, "merge_group", "base_sha")
        head = event_id(event, "merge_group", "head_sha")
    for commit in (base, head):
        require_commit(repository, commit)
    # The commit that the job checked out, with its parents.
    head_commit = commit_ids(git_output(repository, "rev-list", "--parents", "--max-count=1", "HEAD"))
    if event_name == "pull_request":
        # GitHub's merge commit of the pull request: the base branch first, the pull request's head second.
        if len(head_commit) != 3 or head_commit[2] != head:
            raise Unsure(f"the checkout {head_commit[0]} is not a merge commit whose second parent is the pull request's head {head}")
        # The event's base must lie on the base branch's side of the merge, the first parent: a base that is an ancestor of the checkout only through its head would be the merge base itself, and the comparison would leave out every change that the head made before it.
        require_ancestor(repository, base, head_commit[1], f"the pull request's base {base} is not an ancestor of the checkout's first parent {head_commit[1]}, the base branch's side of the merge")
        code, output = git(repository, "merge-base", base, head)
        if code == 1:
            raise Unsure(f"the pull request's base {base} and head {head} have no common ancestor")
        if code != 0:
            raise Unsure(f"`git merge-base` failed with exit code {code}")
        merge_base = commit_ids(output)[0]
        return merge_base, head, f"the pull request's head {head} with the merge base {merge_base} of its head and its base {base}"
    if head_commit[0] != head:
        raise Unsure(f"the checkout {head_commit[0]} is not the merge group's head {head}")
    require_ancestor(repository, base, head, f"the merge group's base {base} is not an ancestor of its head {head}")
    return base, head, f"the merge group's head {head} with its base {base}"


def decide(event_name: Optional[str], event_path: Optional[str], repository: Path = REPOSITORY) -> Decision:
    """Whether this run of the fuzzing workflow fuzzes (CORE-015). Scheduled and manual runs always do. A pull request or a merge group does when it changes a fuzzed path (FUZZED_PATHS), and also whenever this cannot be told for certain, which it says with the reason ("fail closed"): only a comparison that ran to its end and found no fuzzed path among the changed files gives "nothing to fuzz". Raises UnhandledEvent for an event that the workflow does not handle."""
    if event_name in ("schedule", "workflow_dispatch"):
        kind = "scheduled" if event_name == "schedule" else "manual"
        return Decision(True, [f"A {kind} run fuzzes every target that is not parked, whatever changed."])
    if event_name not in ("pull_request", "merge_group"):
        raise UnhandledEvent
    unsure = "Could not tell whether a fuzzed path changed, so every target that is not parked is fuzzed: "
    try:
        try:
            if not event_path:
                raise Unsure("GITHUB_EVENT_PATH names no event file")
            event = json.loads(Path(event_path).read_bytes())
        except (OSError, ValueError) as error:
            raise Unsure("the event file could not be read") from error
        old, new, what = compared(repository, event_name, event)
        # Every path that differs, each as Git writes it, without quoting (-z); a rename or a copy counts as the paths on both sides (--no-renames), and no driver of .gitattributes runs.
        names = [name for name in git_output(repository, "diff", "--no-renames", "--no-ext-diff", "--no-textconv", "--name-only", "-z", old, new, "--").split(b"\0") if name]
    except Unsure as reason:
        return Decision(True, [unsure + str(reason) + "."])
    except Exception as error:
        # Any other failure fuzzes too, and only its type is shown: its message could quote a file name.
        return Decision(True, [unsure + f"ci.py failed unexpectedly ({type(error).__name__})."])
    matched = sorted({entry for entry in map(fuzzed_entry, names) if entry})
    changed = f"{len(names):,} {'path differs' if len(names) == 1 else 'paths differ'}"
    lines = [f"Compared {what}: {changed}."]
    if matched:
        lines.append(f"Fuzzing every target that is not parked, because the change reaches the fuzzed paths {', '.join(f'`{entry}`' for entry in matched)} (FUZZED_PATHS in fuzz/ci.py).")
        return Decision(True, lines)
    lines.append("Nothing to fuzz: none of them is a fuzzed path (FUZZED_PATHS in fuzz/ci.py), so the later steps are skipped and the job passes.")
    return Decision(False, lines)


def report_decision(decision: Decision) -> None:
    """Prints the decision, adds it to the job summary, and writes the step output `fuzz` (`true`, or NOTHING_TO_FUZZ) in GitHub Actions."""
    text = "### Whether to fuzz\n\n" + "\n\n".join(decision.lines) + "\n"
    print(text, flush=True)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as file:
            file.write(text + "\n")
    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a", encoding="utf-8") as file:
            file.write(f"fuzz={'true' if decision.fuzz else NOTHING_TO_FUZZ}\n")


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    seeds_parser = commands.add_parser("seeds", help="write the seed corpora")
    seeds_parser.add_argument("output", type=Path)
    decide_parser = commands.add_parser("decide", help="decide whether this run fuzzes, from the event that GitHub Actions describes in GITHUB_EVENT_NAME and GITHUB_EVENT_PATH")
    decide_parser.add_argument("--repository", type=Path, default=REPOSITORY, help="the checkout whose history decides (default: the repository that holds this file)")
    for name in ("run", "minimize"):
        command = commands.add_parser(name, help=f"{name} the targets")
        command.add_argument("targets", nargs="*")
        command.add_argument("--all", action="store_true", help="every target")
        command.add_argument("--work", type=Path, default=FUZZ, help="the folder of corpus/, artifacts/ and logs/ (default: this folder, as cargo-fuzz uses it)")
        command.add_argument("--jobs", type=int, default=JOBS, help=f"how many targets run at the same time (default {JOBS})")
        command.add_argument("--binaries", type=Path, default=BINARIES, help="where cargo-fuzz built the targets")
        if name == "run":
            command.add_argument("--seconds", type=int, required=True, help="how long a target with a share of 1 runs")
            command.add_argument("--seeds", type=Path, required=True, help="the folder that `seeds` wrote")
    arguments = parser.parse_args(argv)
    if arguments.command == "seeds":
        for name, count in seeds(arguments.output).items():
            print(f"{name}: {count} seeds")
        return 0
    if arguments.command == "decide":
        event = os.environ.get("GITHUB_EVENT_NAME")
        try:
            decision = decide(event, os.environ.get("GITHUB_EVENT_PATH"), arguments.repository)
        except UnhandledEvent:
            shown = event if event and re.fullmatch(r"[a-z_]{1,64}", event) else "that GITHUB_EVENT_NAME names"
            print(f"ci.py decide: .github/workflows/fuzz.yml does not handle the event {shown}: teach `decide` in fuzz/ci.py how to compare it, or remove it from the workflow's triggers", flush=True)
            return 1
        report_decision(decision)
        return 0
    names = selected(arguments)
    # Only --all leaves parked targets out; a target named on the command line runs, parked or not.
    parked = [name for name in names if arguments.all and TARGETS[name].parked]
    names = [name for name in names if name not in parked]
    if arguments.jobs < 1:
        raise SystemExit("ci.py: --jobs must be at least 1")
    if arguments.command == "run":
        if arguments.seconds < 1:
            raise SystemExit("ci.py: --seconds must be at least 1")
        results = in_order(run(names, arguments.seconds, arguments.jobs, arguments.seeds, arguments.work, arguments.binaries) + parked_results(parked))
        table = run_table(results)
    else:
        results = in_order(minimize(names, arguments.jobs, arguments.work, arguments.binaries) + parked_results(parked))
        table = minimize_table(results)
    passed = all(result.status in ("passed", "empty", "parked") for result in results)
    summarize("Fuzzing" if arguments.command == "run" else "Corpora, minimized", table, not passed)
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
