# The document safety check

Microsoft Word on the Fidelity Lab's reference machine opens only vetted documents ([ADR-0031](https://github.com/BayanDocs/docs/blob/HEAD/adr/0031-agent-operated-reference-machine.md), Decision 2): T0 probes, T1 documents that pass the **document safety check**, and files that BayanDocs saves for round-trip checks, each on the **approved list** that CI produces. The harness on the machine refuses every file whose SHA-256 is not on the approved list of a reviewed commit of `main` (work package LAB-002). This page describes the check, the two lists it writes, and how to run and change it. The code is in [`lab/bayan-lab/src/vet/`](../bayan-lab/src/vet/), whose module documentation gives every rule with its sources in ECMA-376 and Microsoft's open specifications.

The check looks for what makes Word fetch something from elsewhere, run something, or read content that the check cannot see: it is not a virus scanner and cannot find every flaw in Word's own readers (ADR-0031, residual risk 1). Word's own hardening stays as a second line of defence (macros disabled, external content blocked, links and fields not updated, File Block), and so do the machine's network restrictions.

## Running it

```sh
cargo build --release -p bayan-lab
lab/corpus/public/import.sh ~/bayandocs-corpus/sources ~/bayandocs-corpus/store
target/release/bayan-lab corpus vet \
  --manifest lab/corpus/public/manifest.json \
  --store ~/bayandocs-corpus/store \
  --samples lab/corpus/public/samples.tsv \
  --approved lab/corpus/approved.tsv \
  --rejected lab/corpus/public/rejected.tsv
```

`corpus vet` reads every document of the manifest from the store, checks it against its SHA-256, and judges it; then it writes both lists and prints how many documents it approved and how many it rejected for each reason. If a document is missing from the store or does not match its SHA-256, it writes neither list and exits with 1: a list that left a document out would be wrong in silence. Its messages name documents by SHA-256 only and give reasons from a fixed list of messages, never anything a document contains.

The job "Document safety check (public corpus)" of [`.github/workflows/fidelity.yml`](../../.github/workflows/fidelity.yml) builds the public corpus from its pinned sources, runs `corpus vet`, and fails unless both lists come out equal to the committed files, byte for byte. So a change to the check, to its lists or to the corpus regenerates the lists in the same pull request, and nobody edits them by hand. The job runs on pull requests that change the lab, the package and XML readers or the workspace's build settings, on pushes to `main`, weekly (a source that disappears or changes is noticed), and on demand.

## The two lists

Both are tab-separated text files with a header line, sorted, one entry per line, written deterministically; GitHub shows them as tables.

- [`approved.tsv`](approved.tsv): `sha256` and `tier` of every accepted document, sorted by SHA-256. It is in `lab/corpus/` rather than in `public/` because probes (LAB-005) and saved files (LAB-108) will join it.
- [`public/rejected.tsv`](public/rejected.tsv): `sha256` and `reason`, one line for every reason of every rejected document, sorted by SHA-256 and then in the order of the reasons below. A rejected document gets every reason the check finds, not only the first, so that the report says everything that keeps it out.

The public corpus v1 gives 1,038 approved and 215 rejected documents of 1,253.

## How it reads a document

The check is built on the scanner ([tagging-rules.md](tagging-rules.md)) and reads documents exactly as strictly: it runs the scanner first, with the same limits (`scan::Limits::DEFAULT`), and refuses whatever the scanner refuses; then it opens the package with bayan-opc and reads its XML with bayan-xml, the engine's own readers, within the same limits. It reads every XML part of the package, not only the parts that the tagger needs, and every element in them: unlike the tagger, which takes the branch of Markup Compatibility that Word would take, the check cannot know which branch Word takes, so it refuses whatever any branch holds, and whatever an element of an unknown namespace holds. It never fetches, runs or decodes anything a document contains.

It is an allowlist: a part, a relationship, a content type or a field type that it does not know to be inert is refused, so that a kind of active content that nobody listed cannot slip through.

## The rules

Each rule gives one of the reasons of the rejection report.

### The container

| Reason | What it refuses |
|---|---|
| bytes outside the ZIP package: before the first entry, between entries or after the end records | The file must be a ZIP package from its first byte to its last: the first local file header at offset 0, each entry (local header, data, data descriptor) right after the previous one and each local header exactly where its central directory header says it is, the central directory right after the last entry, and the end records right after the central directory, ending the file. bayan-opc finds a package from its end, so it accepts bytes in front of it, such as another format's header (an RTF or PDF file that is also a ZIP package), and between entries; the check does not, and a local header that no central directory header points to, such as a fake one whose name runs over hidden bytes up to a real entry's data, is never taken for an entry. |
| a ZIP comment, a central directory signature or ZIP64 extensible data: bytes that a .docx never needs | Structures inside the ZIP format that hold arbitrary bytes. |
| a ZIP entry that is not a part of the package | An entry whose name is not a part name, which bayan-opc ignores (ECMA-376 Part 2 §7.2.5.5), so that the check would never read it while another program might. Folder entries and `[Content_Types].xml` are fine. |
| bayan-opc refuses the package, or one of its entries does not decompress to its size and checksum | Also every entry that the check does not otherwise read, such as a picture, must decompress to its declared size and CRC-32. |

### What the scanner refuses

Larger than the scanner's limit; an OLE compound file (an encrypted document or a binary `.doc`); a package that bayan-opc refuses or that lacks a part every package needs; a template (`.dotx`, `.dotm`); a macro-enabled document (`.docm`); a main part that is not WordprocessingML; an XML part that bayan-xml refuses (a document type declaration among other things); more parts than the scanner's limit.

### Parts and relationships

Every part needs a content type that the check knows ([`kinds.rs`](../bayan-lab/src/vet/kinds.rs)): the XML parts of a WordprocessingML document (the main document, styles, numbering, settings, web settings, the font table, headers, footers, footnotes, endnotes, comments and their extensions, the glossary document, people), DrawingML charts and SmartArt with their Microsoft extensions, themes, custom XML data and its properties, the document properties, and pictures in GIF, JPEG, PNG and JPEG XR. Metafiles (EMF and WMF) are refused, because their records can name files outside the document (below). BMP and TIFF, which Word reads too, are refused as unknown kinds: no approved document uses them, and fewer formats leave fewer of Word's decoders within a crafted picture's reach (ADR-0031, residual risk 1). Content types are compared without regard to the case of ASCII letters, as media types are (ECMA-376 Part 2 §10.1.2.2), and must otherwise match exactly.

Every relationship, in every relationships part, those of parts that the package does not have included, must be internal (`TargetMode="External"` is refused whatever the relationship's type), of a type that the check knows, and must name a part. Relationship types are compared exactly, as Part 2 §6.5.3 says. A target that is not a part name at all (a path to another computer, a drive letter) is refused.

Word finds a part by the relationship that leads to it, not by its content type, so the check does not let the content type alone decide what it reads. A relationship of a kind that Word reads as XML (every accepted kind but pictures: `image`, `hdphoto` and the thumbnail) must lead to a part that the check reads as XML; one that leads to a picture, to a part of another kind or to a part that the package lacks is refused. A picture's relationship (`image`, `hdphoto` and the thumbnail) must lead to a picture, a part whose content type is a picture's (`image/…`), which the rules for parts then judge, so that no part that the check reads as XML, such as SVG markup in an `application/xml` part, reaches Word as a picture; one to a part that the package lacks is harmless (Word finds nothing there) and is accepted. And every part that the check does not read must hold a picture by its own bytes, which must begin with the signature of the format that its content type declares (a picture of another format, even an accepted one, is refused); none of these signatures can begin an XML document.

| Reason | What it refuses |
|---|---|
| a part of a kind that the check does not know to be inert | Every other content type, and a part without one. |
| a part that the check does not read whose bytes do not begin like a picture of the format that its content type declares | A part declared as a picture whose bytes do not begin with the declared format's signature: a header disguised as a picture, SVG markup, a metafile, or a picture of another format. |
| a relationship of a type that the check does not know to be inert | Every other relationship type, and a hyperlink or attached template that points into the package (valid documents have those only to outside addresses). |
| a relationship to a target outside the package (TargetMode="External") | Links to addresses outside the document, attached templates, linked pictures, frames, subdocuments, mail-merge data sources, linked objects, whatever the type. |
| an internal relationship whose target is not a part name | A target that names no part. |
| a relationship of a kind that Word reads as XML whose target is not an XML part that the check reads | A header, style, setting or other XML relationship that leads to a picture, to a part of another kind or to a missing part. |
| a picture relationship (an image, a photo or a thumbnail) whose target is a part that is not a picture | An `image`, `hdphoto` or thumbnail relationship that leads to an XML part, or to a part of any other kind but a picture. |
| an XML part that writes a namespace under both its Transitional and its Strict name, which the check reads as one and Word may not | ISO/IEC 29500 names WordprocessingML, DrawingML, the relationships' attributes and the other namespaces of Office Open XML twice, once for Transitional documents and once for Strict ones (under `http://purl.oclc.org/ooxml/`). The check reads both names as one vocabulary; Word may read only the one that the part uses, so that markup under the other name, such as instruction text, would be markup that the check reads and Word does not. Each part must write each of these namespaces, in its elements and its attributes, under one of its names. |
| macros: a VBA project or its data, or customizations that bind keys, toolbars, ribbon controls or form fields to macros | VBA project and VBA data parts, by relationship or by content type; key-binding, toolbar and ribbon customizations; `w:entryMacro` and `w:exitMacro` of legacy form fields. |
| an embedded or linked OLE object, or an embedded package (a chart's data workbook included) | OLE object parts and relationships, embedded packages and other documents, and `w:object`, `w:objectEmbed`, `w:objectLink` and `o:OLEObject` in the markup. |
| an ActiveX control | `w:control`, control relationships and ActiveX parts. |
| an altChunk: content that Word converts from another format when it opens the document | `w:altChunk`, its relationships, and HTML, XHTML and RTF parts. |
| a content control that Word fills in from custom XML data when it opens the document, data that can hold a whole document (Word 2013's data binding) | `w15:dataBinding`: Word fills a rich text content control with a flattened document kept, escaped, in a custom XML part ([MS-DOCX] §2.5.1.6), where the check cannot see it. |
| a content control of a kind that Word fills in from custom XML data with more than plain text when it opens the document, such as a picture control | The older `w:dataBinding` gives the content of every kind of content control (ECMA-376 Part 1 §17.5.2.6), so it is accepted only beside the properties that the data does not change and on the kinds that Word fills in with plain text: plain text, date, combo box and drop-down list controls, and rich text controls (a control of no stated kind is one) and building-block galleries, which Word reverts to plain text ([MS-OI29500] §2.1.193 a); and on check boxes, whose state the data gives. Beside a picture, whose picture the data gives where no rule sees its format, an equation, a citation or anything else, it is refused. A binding counts wherever it stands within the properties, also in a branch of alternate content or in an element whose content Word processes (`mc:ProcessContent`), because Word applies Markup Compatibility first; such a wrapper is not one of the properties that may stand beside a binding, so a wrapped binding is refused. |
| a content control with more than one block of properties, which the specification does not say how to read | A content control has one block of properties (`w:sdtPr`). With two, also when one comes from a branch of Markup Compatibility, which Word removes before it reads the markup, a binding in one block and the kind of control in the other would escape the rule above, so a control with more than one is refused; so is one with a block in each branch, because the check does not guess which branch Word takes. |
| embedded fonts, or the setting that makes Word embed fonts when it saves | Font parts and relationships, `w:embedRegular`, `w:embedBold`, `w:embedItalic` and `w:embedBoldItalic`, and `w:embedTrueTypeFonts` switched on, which would put Microsoft's fonts into the re-saved copy (a `val` written without the `w` prefix, alone or beside `w:val`, counts as on, because it leaves open which value Word reads). |
| a digital signature or a signature line | Signature parts and relationships (Word checks a signature's certificate and may fetch revocation data), and VML signature lines. |
| an SVG picture, which can refer to resources outside the document | SVG parts; the check does not read pictures. |
| an EMF or WMF picture, whose records can name files outside the document | EMF and WMF parts, a thumbnail included. Their records can name files outside the document: EMF records that set or create colour profiles ([MS-EMF] `EMR_SETICMPROFILEA` and `W`, `EMR_CREATECOLORSPACE` and `W`, `EMR_COLORMATCHTOTARGETW`) name a profile's path, such as one on another computer, which Windows' graphics layer may open when it plays the picture, and a WMF can carry an EMF in its escape records. Word's settings are a second line of defence, not part of the check, so metafiles stay refused until a later work package reads their records. |
| an Office add-in (a web extension or a task pane) | Web extension parts and relationships. |
| printer settings: binary data that Word hands to the printer driver | Printer settings parts and relationships. |
| mail-merge settings or recipient data: a data source and a query that Word runs | `w:mailMerge`, mail-merge relationships and recipient data. |
| a subdocument or a frame set, which loads other files | `w:subDoc`, `w:frameset` and their relationships. |
| an attached template or an XSL transform for saving: files outside the document that Word may load | `w:attachedTemplate` and `w:saveThroughXslt` in the settings, whatever relationship their `r:id` names (an attached template's relationship, which points outside the package, is refused too). |
| an XML schema library, which names files that Word may load | `sl:schemaLibrary`. |
| an online video | `wp15:webVideoPr` and video relationships. |
| a link to an address outside the document: a HYPERLINK field, a VML href or src, or a DrawingML hyperlink action | Links written in the markup rather than as relationships: a non-empty `href` or `src` on a VML element, `o:href` and `o:althref`, a non-empty `action` on a DrawingML hyperlink, and `HYPERLINK` fields that are not links within the document (below). |

### Fields

A field is an instruction that Word evaluates to produce a result, written as a simple field (`w:fldSimple`) or as a complex field (runs with `w:fldChar` begin, separate and end, and the instruction in `w:instrText`, split over any number of runs). The check classifies every field of every part by its type, the instruction's first word, compared without regard to case ([`fields.rs`](../bayan-lab/src/vet/fields.rs)):

- **Accepted** are the 78 types that only compute a result from the document, its properties, the machine's date and user, or what Word itself holds, or that hold data for programs that are not run (`ADDIN`, `PRIVATE`), and formulas (`=`): the types that ECMA-376 Part 1 §17.16.5 and Part 4 §14.10.4 define and the further ones that Word uses ([MS-OI29500] §2.1.453 and §3.1.3.2, [MS-DOC] §2.9.90 `flt`), less the active ones.
- **Refused** ("a field that fetches content from outside the document or runs something", with the type): `INCLUDETEXT`, `INCLUDEPICTURE`, `INCLUDE`, `IMPORT`, `LINK`, `DDE`, `DDEAUTO`, `DATABASE`, `DATA`, `RD` and `SUBSCRIBER` fetch from other files or programs; `MACROBUTTON` runs a macro or a Word command, `PRINT` sends commands to the printer, and `EMBED`, `CONTROL` and `HTMLCONTROL` hold embedded objects and controls.
- **Any other type** is refused ("a field whose type the check does not recognize"), and so is a field without a type; this includes a bookmark's name on its own, which Word reads as a `REF` field.
- **A type that another field produces** is refused ("a field whose type another field produces"): Word evaluates a field at the start of an instruction and uses its result as the type, which is a known way of hiding `DDE` behind a `QUOTE` field that spells it out. Any field nested before the type's first word has ended counts.
- **`HYPERLINK`** is accepted only for a link within the document (`\l`, with `\o`, `\t`, `\m`, `\n` and the formatting switches); an address, a switch the check does not know, or a nested field anywhere in its instruction is "a link to an address outside the document".

Where fields are followed:

- **In every version of tracked changes.** Each field is read three times: as the document reads with its tracked changes accepted (insertions in, deletions out), as it read before them (deletions in, insertions out), and with every change shown, as Word shows it with all markup (insertions and deletions in), so that neither accepting nor rejecting the changes, nor showing them, can turn a refused instruction into an accepted one. The third reading also has the text that one change inserted and another then deleted, which neither of the others has.
- **Within one story, and within markup that Word reads as the check does.** A field must begin and end in the same story (ECMA-376 Part 1 §17.16.18): a text box, a footnote, an endnote, a comment and a building block of the glossary are stories of their own. It must also not run across an element that Word may leave out or replace: a branch of Markup Compatibility (Word reads one, the check all of them), an element of a namespace Word may ignore, a content control (whose content Word may replace with bound data), a table cell (whose row a tracked change can insert or delete as a whole), or a simple field's result. A field that runs across one of these is refused ("a field that runs across a story, alternative content (Markup Compatibility), a simple field's result or other markup that Word may leave out or replace").
- **With instruction text and field characters only where Word reads them.** Instruction text counts only as a run's content, `w:instrText` outside deletions and `w:delInstrText` inside one (ECMA-376 Part 1 §17.16.23 and §17.16.13), and so do field characters (`w:fldChar`, §17.16.18); a run counts only where runs stand, not in run properties, a field character, instruction text or another run (neither a run's content nor its properties include runs, §17.3.2 and §17.3.3), unless a barrier such as a text box stands between; and field markup counts only in a run that is part of a paragraph's content (§17.3), with nothing between the run and its paragraph but hyperlinks, smart tags, custom XML, content controls and their content, simple fields, tracked insertions, deletions and moves, bidirectional elements and branches of Markup Compatibility, so that a run directly in the body, or in an unknown element, cannot hold part of a field; a tracked change counts the same way, so field markup inside an insertion, deletion or move that stands outside a paragraph's content, such as a deletion directly in the body around a paragraph or a table, is refused, because Word may not read such a change as one while the check would. Anywhere else, such as in run properties or outside a run, they are refused, because the check would read a type, or a field's beginning or end, there that Word does not, or the reverse.
- **With a type written in instruction text only.** Until the type's first word has ended, and in the whole instruction of a `HYPERLINK` field, the check allows nothing but instruction text, field characters, run properties, tracked changes and markers that hold no characters (bookmarks, proofing and permission marks, comment ranges): ordinary text, tabs, symbols, drawings, a new paragraph or any other element there would be read by Word in a way that the specification does not settle. Elements inside instruction text, field characters of no known kind, simple fields without an instruction and fields nested more than 64 deep are refused too ("a field whose markup the check cannot read").

A field that is never ended is classified as it stands when its part ends; one that begins in a footnote, an endnote, a comment, a text box, a building block or a table cell and does not end there is refused.

### Policy

Some documents are refused for where they were found, whatever their content ([`policy.rs`](../bayan-lab/src/vet/policy.rs)):

| Reason | What it refuses |
|---|---|
| found at a path that contains "crash" or "fuzz" | Any document with such a path in any place where it was found, in any letter case. |
| found where its source's test suite keeps exploit, crash or fuzzer samples | Any document found at a path that the reviewed list [`public/samples.tsv`](public/samples.tsv) covers. |
| a private (T2) document, which the reference machine never opens | T2 is postponed and never processed on the reference machine. |

`samples.tsv` names a source, a pattern (`*` stands for any characters, `/` included; letters compare without regard to case) and what the samples there are. The review of the seven sources' test suites found such samples only in Apache POI and Apache Tika:

- **Apache POI:** `test-data/document/clusterfuzz-testcase-minimized-*` (OSS-Fuzz findings), `test-data/document/crash-*` (fuzzer crashes), `test-data/document/truncated*` (truncated files kept as regression tests) and `test-data/integration/stress*` (documents collected for the stress tests, many of them damaged). None of them is in the public corpus: the scanner refuses most of them and the license review excluded the rest; the rules keep them out of any later import.
- **Apache Tika:** `testWORD_truncated.docx`, a truncated document kept as a regression test, which the scanner refuses too.
- **Open XML SDK, Open-XML-PowerTools, docx4j, python-docx and mammoth.js** keep no fuzzer or crash samples. Their files named "Invalid…" or "Bad…" (Open-XML-PowerTools' DocumentAssembler templates with invalid template instructions, the Open XML SDK's documents with invalid properties) are valid packages with deliberately wrong content for the projects' own validation tests, which the content rules judge like any other document. The Open XML SDK's `test/DocumentFormat.OpenXml.Tests.Assets/assets/TestDataStorage/v2FxTestFiles/bugregression/` folder holds one document, `680607.HelloO14.docx`, a small document saved by Word 2010 (its properties give version 14) and named, like the folder, for the regression test of one of the SDK's own bugs: nothing marks it as a crash or fuzzer sample, so it is not on the sample list, and the content rules judge it like the source's other test documents (it passes them). Open-XML-PowerTools' `DA235-Crashes.docx` and Apache POI's `51921-Word-Crash067.docx` are refused by the path rule.

A new source, or a new revision of one, gets the same review: look through its test suite's folders and file names for fuzzer findings, crash and exploit samples and deliberately damaged files, and add a rule for each such place, even when the scanner refuses the files today.

## What the check does not do

- **It does not decode pictures or check every flaw of Word's readers.** It refuses the kinds of content that make Word fetch or run something, and the formats it does not know, but a crafted picture, chart or other part that it accepts could still trigger a flaw in Word (ADR-0031, residual risk 1). It accepts only GIF, JPEG, PNG and JPEG XR pictures, checks that each begins like the format it declares, and refuses metafiles (EMF and WMF), whose records it does not read, and BMP and TIFF.
- **It follows the specifications, not observations of Word.** Its rules come from ECMA-376 and Microsoft's open specifications (bayan-core never decompiles or debugs Microsoft software). Where they leave Word's behaviour open, the check refuses (a field type written with anything but instruction text, a field across a story), so that what it accepts does not depend on how Word settles the question.
- **It leaves field updates to Word's settings.** The fields it accepts compute their results from the document and from Word itself; LAB-002's per-user Word settings keep Word from updating links and fields when a document opens or prints, and set the Office user name to a neutral one.

## Changing the check

ADR-0031 lets the check become stricter, for example by refusing what it cannot classify, but never looser. A change that accepts more (a new content type, relationship type or field type, a narrower rule) needs a reason from the specifications in the pull request and a security review, like every change under `lab/bayan-lab/` ([`.github/CODEOWNERS`](../../.github/CODEOWNERS)). Every rule has a crafted package in [`tests/lab/vetting.rs`](../bayan-lab/tests/lab/vetting.rs) that it refuses, built in code so that no hostile file is committed; add one with every new rule. Then run the check over the public corpus as above and commit both lists with the change; review the difference of the approved list document by document.

[MS-DOC]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/
[MS-EMF]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-emf/
[MS-DOCX]: https://learn.microsoft.com/en-us/openspecs/office_standards/ms-docx/
[MS-OI29500]: https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/
