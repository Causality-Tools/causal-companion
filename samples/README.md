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

`pdf/` holds four small PDFs the PDF reader is tested on, written by macOS's own Quartz so the reader meets
another engine's output: `terms.pdf` (three pages of text), `locked.pdf` (a password to open it: `secret`),
`scan.pdf` (two pages with no text layer) and `part-scan.pdf` (a page of text, a scanned page and a blank one).
Every word in them is invented. Regenerate them from this folder with:

```sh
swift pdf.sources/make-pdfs.swift
```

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
