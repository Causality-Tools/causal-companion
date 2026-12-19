# Samples

`demo-folder/` is the folder the prototype demo maps and asks about:

```sh
cargo run -p cc-cli -- project new "Demo" --folder ./samples/demo-folder
cargo run -p cc-cli -- map Demo
cargo run -p cc-cli -- ask Demo "What led to the delay, and who decided it?"
```

It holds 13 short documents in five formats (`.md`, `.txt`, `.eml`, `.docx`, `.pdf`) telling one story: a small
maritime museum postpones the opening of its lighthouse exhibition. A slipped delivery of display cases, a failed
fire safety inspection, a missing conservator and a storm combine; the Director decides the delay at a named
meeting; a volunteers' newsletter gets the decision wrong and is corrected; a cafe delay is a red herring.

**Every person, organisation, place, event and email address is invented.** Email domains use the reserved
`.example` top-level domain.

`demo-folder.key.md` is the answer key: the expected answer and the verbatim quotes behind each sentence. Rows
that share a sentence number are alternatives (the primary document, or the minutes and the Director's correction
that restate it). Its line `public: true` marks it a public sample, with nothing private in it, which `harness eval`
runs from inside the repository; a key without it is refused there (S094). Score answers against it with:

```sh
cargo run -p cc-cli -- eval Demo --key ./samples/demo-folder.key.md --runs 3
```

## The public sample sets

Three sets of invented tasks anyone can run with `harness eval --set`, each a folder of `*.key.md` files that name
their mapped project in `## Project` and are marked `public: true` (S096). Every name, organisation, place and
email address in them is invented, the email domains `.example` ones.

- **`research-set/`**, three questions over the demo folder, project `Demo`: what the fire safety inspection found
  and when the gallery passed; why the Harbour Cafe reopened late (the delay the demo key calls a red herring); and
  why the lens could not be installed in time. Each has its expected answer, the verbatim quotes behind each line,
  and trap phrases.
- **`document-set/`**, four document tasks over `bid-folder/`, project `Bid`: answer each requirement of a buyer's
  terms of reference (a `## Requirements` table, each requirement in the buyer's words with its word limit, and the
  bidder's own quotes behind each line of the expected answer); fill the buyer's response form,
  `response-form.docx`, as `harness fill` fills one; revise the completion clause of the buyer's draft contract,
  `draft-contract.docx` (paragraph 6), as a tracked change; and build a deck of the bidder's case, in no template.

- **`scoreboard/`**, ten questions over the demo folder, project `Demo` (S452): a plain fact, the chain of
  causes, who decided, a document another corrects, the red herring, timing and a list. Each expected answer is a
  frontier model's, written once, outside the app, from these invented documents, with the verbatim quotes behind
  each sentence: the reference a build's answers are measured against, with the wait to the first word and to done.
  The first references were written by the assistant that develops the app, which also wrote the questions.

`bid-folder/` holds an invented bid in three formats (`.md`, `.txt`, `.docx`): a heritage trust's terms of
reference for photographing a lighthouse's archive, and its answers to bidders' questions, which move the
completion date and keep the archive in the museum; and an imaging firm's bid brief, capability statement, case
study, team and plan and price. The superseded date and work offered off site are the traps.

```sh
cargo run -p cc-cli -- project new "Demo" --folder ./samples/demo-folder
cargo run -p cc-cli -- project new "Bid" --folder ./samples/bid-folder
cargo run -p cc-cli -- map Demo
cargo run -p cc-cli -- map Bid
cargo run -p cc-cli -- eval --set ./samples/research-set --runs 3
cargo run -p cc-cli -- eval --set ./samples/document-set --runs 3 --answers /tmp/document-set-answers
cargo run -p cc-cli -- eval --set ./samples/scoreboard --pairs 1 --arm-b direct=quick
```

The test `every_public_sample_key_loads_with_each_quote_and_requirement_placed` (`apps/cli/src/eval.rs`) loads
every key as `harness eval` does, so a quote no file holds fails it. The three Word files are written part by part
from the WordprocessingML standard, with Python's standard library only. Regenerate them from this folder with:

```sh
python3 bid-folder.sources/make-bid-documents.py
```

## The coding tasks

`coding/` holds five small repositories, each a folder `<n>-<name>/` with a Python module, its tests and a
README, and one test that fails: a word count that misses tabs, a slug that keeps punctuation, a day count one
short, CSV amounts split at their thousands separators, and settings merged too shallowly. `task.md` states the
task as an issue would; `key.md` names the test that passes once it is done (`module.Class.test`), how to run the
tests (`python3 -m unittest` in the folder, Python's standard library only), and every file the folder holds, each
marked `may change` or `stays`: the task is done when that test passes and nothing else changes. They sit outside
the Cargo workspace; running them in place leaves only Python's `__pycache__`, which git ignores.

`harness eval` cannot run them yet: an agent needs its file and shell tools (E13) to edit a file and run a test.
Until then, `every_public_coding_task_has_its_task_its_failing_test_and_its_files` (`apps/cli/src/eval.rs`) checks
their form: each task stated, its test named and defined, and its files listed.

## Regenerating the binaries

The `.docx` and `.pdf` files are built from the sources in `demo-folder.sources/` with macOS's built-in tools.
From this folder:

```sh
for f in 05-fit-out-handover 09-steering-group-minutes; do
  textutil -convert docx demo-folder.sources/$f.html -output demo-folder/$f.docx; done
for f in 07-fire-safety-inspection 13-fire-safety-reinspection; do
  /usr/sbin/cupsfilter demo-folder.sources/$f.txt > demo-folder/$f.pdf 2>/dev/null; done
```

`cupsfilter` writes a text PDF (a TrueType font with MacRoman encoding), so the text extracts. Keep the PDF sources
in plain ASCII, one `Label: value` per line with no column alignment, or PDFKit reads the header out of order.

## The PDF reader's test files

`pdf/` holds six small PDFs the PDF reader is tested on, written by macOS's own Quartz so the reader meets
another engine's output: `terms.pdf` (three pages of text), `locked.pdf` (a password to open it: `secret`),
`scan.pdf` (two pages with no text layer, a grey block drawn on each and no picture) and `part-scan.pdf` (a page
of text, such a page and a blank one). Two are scans OCR reads (S043) when cc-ingest's `ocr` feature is on, which
it is not by default (ADR 0098), each page a picture of words and no text layer: `scanned.pdf` (two pages, one stored as plain samples and one as a JPEG) and `part-read.pdf` (a page of
text, a picture of words, and a picture with no words in it, which no engine reads).
Every word in them is invented. Regenerate them from this folder with:

```sh
swift pdf.sources/make-pdfs.swift
```

The script also writes `crates/ingest/src/ocr/check.png`, the picture of one line of words the app reads once a
session to check its OCR engine answers.

## The workbook reader's test file

`xlsx/costs.xlsx` is written part by part from the Office Open XML standard, with Python's standard library
only: a sheet `Cost model` (a name with a space) with an empty row and column, a cell holding a `|`, a formula
saved with its value and a date; a hidden sheet `Rates`; and an empty sheet. Every word in it is invented.
Regenerate it from this folder with:

```sh
python3 xlsx.sources/make-workbooks.py
```

## The deck reader's test file

`pptx/deck.pptx` is written part by part from the PresentationML standard, with Python's standard library only.
It holds the parts a reader needs and no master, layout or theme, so it is a test file, not one to open in
PowerPoint. Its slide list puts `slide2.xml` first, so the deck's order is not the file names'; it holds a
centred title, a group of text boxes, a slide number, speaker notes, a table with a merged cell and a `|`, and a
hidden slide. Every word in it is invented. Regenerate it from this folder with:

```sh
python3 pptx.sources/make-decks.py
```

## The Word reader's nested-table test file

`docx/nested-tables.docx` is written part by part from the WordprocessingML standard, with Python's standard
library only: a partner table whose cells hold a table of tasks (one figure a tracked insertion) and a table of
sites with a table inside one of its cells, three deep. Every word in it is invented. Regenerate it from this
folder with:

```sh
python3 docx.sources/make-nested.py
```

## The transcript reader's test file

`vtt/meeting.vtt` is a WebVTT meeting transcript written by hand, its cues identified as Microsoft Teams writes
them: one speaker's utterance split over two cues with another's cue between, a note, a style block, cue settings,
an entity, an empty cue and a voice with a class. Every name and word in it is invented.

## The Word reader's structure test file

`docx/structured.docx` is written part by part from the WordprocessingML standard, with Python's standard library
only: a title; headings numbered by their styles' list to three levels (1, 2.1, 2.1.1); a lettered list with a
roman sublevel, and a second list that starts again; bullets; a table with a `|`; a footnote and an endnote; a
header, and the same footer on two sections. Every word in it is invented. Regenerate it from this folder with:

```sh
python3 docx.sources/make-structured.py
```

## The slot finder's test files

`docx/form.docx` is a buyer's response form with one slot of each kind the slot finder knows (S147): a numbered
question with empty paragraphs and a word limit, a placeholder, a content control showing its placeholder, a label
cell beside an empty cell, a question alone in a one-column table, a short label heading one, and empty cells under
their column headings; a guidance line, a filled sentence and a contents entry, none of them slots.
`docx/template.docx` is a template of three numbered sections under a title and a contents entry. Every word in them
is invented. Regenerate them from this folder with:

```sh
python3 docx.sources/make-forms.py
```

## The Word editor's round-trip files

`docx/editor-spike/` holds spike S4's files (S084): three invented Word files and, beside each, the saves
eigenpal's open core (`@docx-editor.dev/core` 2.35.0) made of it in the `editor_spike` window, under the app's
own content security policy: `.unedited.docx`, opened and saved, and `.edited.docx`, after one word was changed
through the editor. `drafted-answer.docx` is `harness draft` on the demo project, with seven citation anchors;
`structured.docx` is the file above; `structured-marked.docx` is that file with an invented other side's tracked
replacement and comment, written by the office crate. Word opens all nine with no repair prompt.
`crates/office/tests/editor_round_trip.rs` reads them. Make the saves again, from the repository's root, with:

```sh
F=samples/docx/editor-spike
CC_SPIKE_REPORT=/tmp/editor-spike-report.json CC_SPIKE_MARKUP_FROM=$PWD/$F/structured.docx \
  node scripts/editor-spike.mjs $F $F/structured.docx $F/drafted-answer.docx
```
