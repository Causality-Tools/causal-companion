//! Formatting changed as tracked changes (S087): on a file built from the standard's own parts, and on
//! the invented file that carries another party's tracked changes and comment. Each change is read back
//! under the agent's name and the time, nobody else's markup is altered, and every part the change does
//! not need is kept byte for byte.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};
use std::path::Path;

use cc_catalogue::Catalogued;
use cc_office::{
    EvidenceRef, Explanation, Formatting, MarkupItem, MarkupKind, OfficeError, ParagraphTarget,
    Revision, format_paragraph_tracked, read_blocks_of, read_markup, replace_paragraph_tracked,
};
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

const WHEN: &str = "2026-11-10T08:30:00Z";
const AGENT: &str = "Causal Companion";
const THEM: &str = "Other Side (invented)";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

const STYLES: &str = r#"<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Sub"><w:name w:val="Sub Heading"/><w:basedOn w:val="Heading1"/></w:style><w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/></w:rPr></w:style>"#;

const BODY: &str = concat!(
    // 0: a plain run, a run already bold, a run with properties of its own.
    r#"<w:p><w:r><w:t xml:space="preserve">Plain words, </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">bold words, </w:t></w:r><w:r><w:rPr><w:i/><w:sz w:val="28"/></w:rPr><w:t>sized words.</w:t></w:r></w:p>"#,
    // 1: a heading, bold by its style.
    r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>A heading</w:t></w:r></w:p>"#,
    // 2: properties of its own, and a run in a character style.
    r#"<w:p><w:pPr><w:keepNext/><w:jc w:val="center"/><w:rPr><w:i/></w:rPr></w:pPr><w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>Strong words</w:t></w:r><w:r><w:t xml:space="preserve"> and a tab</w:t><w:tab/></w:r></w:p>"#,
    // 3: empty.
    r#"<w:p/>"#,
);

/// A Word file from the parts the standard asks for, and a styles part.
fn docx(body: &str) -> Vec<u8> {
    let parts = [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#.to_string(),
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string(),
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#.to_string(),
        ),
        (
            "word/styles.xml",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}">{STYLES}</w:styles>"#),
        ),
        (
            "word/document.xml",
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{body}<w:sectPr/></w:body></w:document>"#),
        ),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(text.as_bytes()).expect("writes");
    }
    zip.finish().expect("finishes").into_inner()
}

fn marked() -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/docx/editor-spike/structured-marked.docx");
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn parts(docx: &[u8]) -> BTreeMap<String, String> {
    let mut zip = ZipArchive::new(Cursor::new(docx)).expect("a zip");
    let mut out = BTreeMap::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let mut s = String::new();
        f.read_to_string(&mut s).expect("text");
        out.insert(f.name().expect("a name").into_owned(), s);
    }
    out
}

/// The part parses, and no numeric `w:id` of a tracked change or comment mark is used twice.
fn well_formed(xml: &str) {
    let mut r = Reader::from_str(xml);
    let mut ids = BTreeSet::new();
    loop {
        match r.read_event().expect("the XML parses") {
            Event::Start(e) | Event::Empty(e)
                if matches!(
                    e.name().into_inner(),
                    "w:ins" | "w:del" | "w:rPrChange" | "w:pPrChange" | "w:commentRangeStart"
                ) =>
            {
                let id = e
                    .attributes()
                    .flatten()
                    .find(|a| a.key.into_inner() == "w:id")
                    .map(|a| a.value.to_string())
                    .expect("an id");
                assert!(ids.insert(id.clone()), "id {id} is used twice");
            }
            Event::Eof => break,
            _ => {}
        }
    }
}

fn bold() -> Formatting {
    Formatting {
        bold: Some(true),
        ..Formatting::default()
    }
}

fn style(name: &str) -> Formatting {
    Formatting {
        style: Some(name.into()),
        ..Formatting::default()
    }
}

fn why() -> Explanation {
    Explanation {
        why: "The heading levels follow the brief.".into(),
        sources: vec![EvidenceRef {
            doc: "brief.pdf".into(),
            start: 40,
            end: 90,
            snippet_hash: "ab".into(),
        }],
    }
}

fn format(docx: &[u8], at: usize, f: &Formatting) -> Result<cc_office::Formatted, OfficeError> {
    format_paragraph_tracked(
        docx,
        &ParagraphTarget::Index(at),
        f,
        &Revision::agent(WHEN),
        None,
    )
}

/// The agent's formatting changes as a file reads back: the text each spans.
fn formatted_by_agent(docx: &[u8]) -> Vec<String> {
    let m = read_markup(docx).expect("reads");
    let chars: Vec<char> = m.text.chars().collect();
    m.items
        .iter()
        .filter(|i| i.kind == MarkupKind::Formatting)
        .map(|i| {
            assert_eq!(i.author.as_deref(), Some(AGENT));
            assert_eq!(i.date.as_deref(), Some(WHEN));
            let spanned: String = chars[i.start as usize..i.end as usize].iter().collect();
            // White space at the very end of the document's text is trimmed from it.
            assert!(
                spanned.trim_end().ends_with(i.text.trim_end()),
                "{spanned:?} ends {:?}",
                i.text
            );
            i.text.clone()
        })
        .collect()
}

fn stamp(id: u32) -> String {
    format!(r#"w:id="{id}" w:author="{AGENT}" w:date="{WHEN}""#)
}

#[test]
fn bold_is_a_tracked_change_on_each_run_it_changes_and_no_other() {
    let original = docx(BODY);
    let done = format(&original, 0, &bold()).expect("formats");
    assert!(done.held_by.is_empty());
    let (before, after) = (parts(&original), parts(&done.bytes));
    for (name, body) in &before {
        if name != "word/document.xml" {
            assert_eq!(&after[name], body, "{name} changed");
        }
    }
    assert_eq!(
        before.len(),
        after.len(),
        "no part is added without a comment"
    );
    let (old, new) = (&before["word/document.xml"], &after["word/document.xml"]);
    well_formed(new);
    // The plain run is bold, keeping that it had no properties; the bold run is as it was; the third
    // keeps its own properties in Word's order, and what they were.
    let expected = format!(
        concat!(
            r#"<w:p><w:r><w:rPr><w:b/><w:bCs/><w:rPrChange {a}><w:rPr/></w:rPrChange></w:rPr><w:t xml:space="preserve">Plain words, </w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">bold words, </w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/><w:bCs/><w:i/><w:sz w:val="28"/><w:rPrChange {b}><w:rPr><w:i/><w:sz w:val="28"/></w:rPr></w:rPrChange></w:rPr><w:t>sized words.</w:t></w:r></w:p>"#
        ),
        a = stamp(1),
        b = stamp(2)
    );
    let p_end = old.find("</w:p>").expect("its end") + "</w:p>".len();
    let p_start = old.find("<w:p>").expect("the paragraph");
    assert_eq!(
        *new,
        format!("{}{expected}{}", &old[..p_start], &old[p_end..]),
        "only the paragraph changed"
    );
    assert_eq!(
        formatted_by_agent(&done.bytes),
        ["Plain words, ", "sized words."]
    );
    // The text reads as it did.
    assert_eq!(
        read_markup(&done.bytes).expect("reads").text,
        read_markup(&original).expect("reads").text
    );
}

#[test]
fn a_change_with_an_explanation_carries_a_comment_on_the_paragraph() {
    let original = docx(BODY);
    let done = format_paragraph_tracked(
        &original,
        &ParagraphTarget::Index(0),
        &Formatting {
            italic: Some(true),
            underline: Some(true),
            ..Formatting::default()
        },
        &Revision::agent(WHEN),
        Some(&why()),
    )
    .expect("formats");
    let after = parts(&done.bytes);
    let doc = &after["word/document.xml"];
    well_formed(doc);
    well_formed(&after["word/comments.xml"]);
    // The comment takes the first id, the changes the ones after; it spans the paragraph's content.
    assert!(doc.contains(&format!(
        r#"<w:p><w:commentRangeStart w:id="1"/><w:r><w:rPr><w:i/><w:iCs/><w:u w:val="single"/><w:rPrChange {}><w:rPr/></w:rPrChange></w:rPr>"#,
        stamp(2)
    )));
    // The run already italic gains only the underline, after its size.
    assert!(doc.contains(&format!(
        r#"<w:r><w:rPr><w:i/><w:sz w:val="28"/><w:u w:val="single"/><w:rPrChange {}><w:rPr><w:i/><w:sz w:val="28"/></w:rPr></w:rPrChange></w:rPr><w:t>sized words.</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r></w:p>"#,
        stamp(4)
    )));
    let m = read_markup(&done.bytes).expect("reads");
    let comment = m
        .items
        .iter()
        .find(|i| i.kind == MarkupKind::Comment)
        .expect("the comment");
    assert_eq!(comment.author.as_deref(), Some(AGENT));
    assert_eq!(comment.date.as_deref(), Some(WHEN));
    assert_eq!(
        comment.text,
        "The heading levels follow the brief.\nSources: brief.pdf, characters 40 to 90"
    );
    assert_eq!((comment.start, comment.end), (0, 37), "the whole paragraph");
    assert_eq!(formatted_by_agent(&done.bytes).len(), 3);
}

#[test]
fn a_style_is_one_of_the_documents_own_and_the_change_keeps_what_the_paragraph_was() {
    let original = docx(BODY);
    // By the name Word shows, whatever its case.
    let done = format(&original, 2, &style("Heading 1")).expect("formats");
    let (before, after) = (parts(&original), parts(&done.bytes));
    assert_eq!(after["word/styles.xml"], before["word/styles.xml"]);
    let new = &after["word/document.xml"];
    well_formed(new);
    // The style goes first; the mark's own properties stay outside the change, which holds the rest.
    assert!(new.contains(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/><w:jc w:val="center"/><w:rPr><w:i/></w:rPr><w:pPrChange {}><w:pPr><w:keepNext/><w:jc w:val="center"/></w:pPr></w:pPrChange></w:pPr><w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:t>Strong words</w:t></w:r>"#,
        stamp(1)
    )));
    // It reads back as a heading now, in both readers, with the change spanning the paragraph.
    let m = read_markup(&done.bytes).expect("reads");
    assert!(m.text.contains("\n# Strong words and a tab"), "{}", m.text);
    let change: Vec<&MarkupItem> = m
        .items
        .iter()
        .filter(|i| i.kind == MarkupKind::Formatting)
        .collect();
    assert_eq!(change.len(), 1);
    assert_eq!(change[0].author.as_deref(), Some(AGENT));
    assert_eq!(change[0].date.as_deref(), Some(WHEN));
    assert_eq!(change[0].text, "Strong words and a tab\t");
    let span = m
        .paragraphs
        .iter()
        .find(|p| p.index == 2)
        .expect("its span");
    assert_eq!((change[0].start, change[0].end), (span.start, span.end));
    let blocks = read_blocks_of(&done.bytes).expect("blocks");
    assert_eq!(blocks[2].style.as_deref(), Some("Heading1"));
    assert_eq!(blocks[2].heading, Some(1));
    // By its id too; and an empty paragraph is opened to hold it.
    let by_id = format(&original, 3, &style("Sub")).expect("formats");
    assert!(parts(&by_id.bytes)["word/document.xml"].contains(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Sub"/><w:pPrChange {}><w:pPr/></w:pPrChange></w:pPr></w:p><w:sectPr/>"#,
        stamp(1)
    )));
    // A style the document does not have is refused, naming the ones it has; a character style is not
    // a paragraph's.
    for unknown in ["Heading 9", "Strong"] {
        let e = format(&original, 2, &style(unknown)).expect_err("refused");
        assert_eq!(
            e,
            OfficeError::StyleNotFound {
                style: unknown.into(),
                styles: vec!["Normal".into(), "Sub Heading".into(), "heading 1".into()],
            }
        );
        let entry = e.entry();
        assert_eq!(entry.problem, "office/style-not-found");
        assert!(entry.message.contains(unknown));
        assert!(entry.next_step.contains("Sub Heading"));
    }
}

#[test]
fn what_already_reads_as_asked_is_refused_and_bold_from_a_style_is_turned_off_on_the_run() {
    let original = docx(BODY);
    // The heading is bold by its style, the run in the character style by that: nothing to change.
    for (at, f) in [(1, bold()), (1, style("heading 1")), (3, bold())] {
        let e = format(&original, at, &f).expect_err("nothing to change");
        assert_eq!(
            e,
            OfficeError::FormattingUnchanged {
                target: format!("paragraph {}", at + 1)
            }
        );
        assert_eq!(e.entry().problem, "office/formatting-unchanged");
    }
    assert!(
        format(&original, 0, &Formatting::default()).is_err(),
        "nothing asked"
    );
    assert!(Formatting::default().is_empty() && !bold().is_empty());
    // Only the run not yet bold changes beside the one in the bold character style.
    let done = format(&original, 2, &bold()).expect("formats");
    assert_eq!(formatted_by_agent(&done.bytes), [" and a tab\t"]);
    // Bold taken off a heading is written on its run, since the style still gives it.
    let off = Formatting {
        bold: Some(false),
        underline: Some(false),
        ..Formatting::default()
    };
    let done = format(&original, 1, &off).expect("formats");
    assert!(parts(&done.bytes)["word/document.xml"].contains(&format!(
        r#"<w:r><w:rPr><w:b w:val="0"/><w:bCs w:val="0"/><w:rPrChange {}><w:rPr/></w:rPrChange></w:rPr><w:t>A heading</w:t></w:r>"#,
        stamp(1)
    )));
    // A paragraph moved to a bold style needs no bold of its own.
    let both = Formatting {
        bold: Some(true),
        style: Some("Sub Heading".into()),
        ..Formatting::default()
    };
    let done = format(&original, 0, &both).expect("formats");
    let new = &parts(&done.bytes)["word/document.xml"];
    assert!(new.contains(r#"<w:pStyle w:val="Sub"/>"#));
    assert!(!new.contains("w:rPrChange"));
}

#[test]
fn the_agents_own_earlier_change_keeps_what_the_text_was_first() {
    let original = docx(BODY);
    let once = format(&original, 2, &bold()).expect("formats").bytes;
    let italic = Formatting {
        italic: Some(true),
        style: Some("Sub".into()),
        ..Formatting::default()
    };
    let twice = format(&once, 2, &italic).expect("formats").bytes;
    let thrice = format(&twice, 2, &style("heading 1"))
        .expect("formats")
        .bytes;
    let new = &parts(&thrice)["word/document.xml"];
    well_formed(new);
    // One change on the paragraph and one on each run, each holding what there was before any of them.
    assert!(new.contains(&format!(
        r#"<w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/><w:jc w:val="center"/><w:rPr><w:i/></w:rPr><w:pPrChange {}><w:pPr><w:keepNext/><w:jc w:val="center"/></w:pPr></w:pPrChange></w:pPr>"#,
        stamp(2)
    )));
    assert!(new.contains(&format!(
        r#"<w:r><w:rPr><w:b/><w:bCs/><w:i/><w:iCs/><w:rPrChange {}><w:rPr/></w:rPrChange></w:rPr><w:t xml:space="preserve"> and a tab</w:t><w:tab/></w:r>"#,
        stamp(1)
    )));
    assert_eq!(new.matches("<w:pPrChange ").count(), 1);
    assert_eq!(new.matches("<w:rPrChange ").count(), 2);
    // Text the agent itself inserted can be formatted; what it deleted is left alone.
    let replaced = replace_paragraph_tracked(
        &original,
        &ParagraphTarget::Index(1),
        "A new heading",
        &Revision::agent(WHEN),
        None,
    )
    .expect("replaces");
    let underlined = Formatting {
        underline: Some(true),
        ..Formatting::default()
    };
    let done = format(&replaced, 1, &underlined).expect("formats");
    assert!(done.held_by.is_empty());
    let new = &parts(&done.bytes)["word/document.xml"];
    well_formed(new);
    assert!(new.contains(&format!(
        r#"<w:del {}><w:r><w:delText>A heading</w:delText></w:r></w:del><w:ins {}><w:r><w:rPr><w:u w:val="single"/><w:rPrChange {}><w:rPr/></w:rPrChange></w:rPr><w:t xml:space="preserve">A new heading</w:t></w:r></w:ins></w:p>"#,
        stamp(1),
        stamp(2),
        stamp(3)
    )));
}

/// The other party's changes and comment, as the file reads: kind, author, date, words and place.
fn theirs(docx: &[u8]) -> Vec<MarkupItem> {
    read_markup(docx)
        .expect("reads")
        .items
        .into_iter()
        .filter(|i| i.author.as_deref() == Some(THEM))
        .collect()
}

/// The paragraph of the invented file that the other party changed and commented on, as it is written.
fn their_paragraph(document: &str) -> &str {
    let at = document.find("<w:del w:id=\"4\"").expect("their deletion");
    let start = document[..at].rfind("<w:p>").expect("its paragraph");
    let end = at + document[at..].find("</w:p>").expect("its end") + "</w:p>".len();
    &document[start..end]
}

#[test]
fn the_other_partys_changes_and_comment_are_as_they_were_beside_the_agents() {
    let original = marked();
    let before = parts(&original);
    assert_eq!(
        theirs(&original).len(),
        3,
        "an insertion, a deletion, a comment"
    );
    let done = format_paragraph_tracked(
        &original,
        &ParagraphTarget::Index(2),
        &bold(),
        &Revision::agent(WHEN),
        Some(&why()),
    )
    .expect("formats");
    assert!(done.held_by.is_empty());
    let after = parts(&done.bytes);
    // Every part but the document and its comments is kept byte for byte, and none is added.
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    for (name, body) in &before {
        if !matches!(name.as_str(), "word/document.xml" | "word/comments.xml") {
            assert_eq!(&after[name], body, "{name} changed");
        }
    }
    let (old, new) = (&before["word/document.xml"], &after["word/document.xml"]);
    well_formed(new);
    // Their paragraph is byte for byte what it was, and their comment is kept before the agent's.
    assert_eq!(their_paragraph(new), their_paragraph(old));
    let old_comments = before["word/comments.xml"].trim_end_matches("</w:comments>");
    assert!(after["word/comments.xml"].starts_with(old_comments));
    assert_eq!(theirs(&done.bytes), theirs(&original));
    // The agent's ids go past the highest in the file (5): its comment, then its change. The run that
    // holds only the footnote's mark is not formatted.
    assert!(new.contains(&format!(
        r#"<w:p><w:commentRangeStart w:id="6"/><w:r><w:rPr><w:b/><w:bCs/><w:rPrChange {}><w:rPr/></w:rPrChange></w:rPr><w:t xml:space="preserve">Answer every requirement in order.</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:commentRangeEnd w:id="6"/><w:r><w:commentReference w:id="6"/></w:r></w:p>"#,
        stamp(7)
    )));
    assert_eq!(
        formatted_by_agent(&done.bytes),
        ["Answer every requirement in order."]
    );
    let m = read_markup(&done.bytes).expect("reads");
    let ours: Vec<&MarkupItem> = m
        .items
        .iter()
        .filter(|i| i.kind == MarkupKind::Comment && i.author.as_deref() == Some(AGENT))
        .collect();
    assert_eq!(ours.len(), 1, "the new comment is present");
    assert_eq!(ours[0].date.as_deref(), Some(WHEN));
    assert!(
        ours[0]
            .text
            .starts_with("The heading levels follow the brief.")
    );
    assert_eq!(m.text, read_markup(&original).expect("reads").text);
}

#[test]
fn text_inside_the_other_partys_changes_is_never_formatted() {
    let original = marked();
    let before = parts(&original);
    // All of the paragraph's text is their insertion and their deletion: bold is refused, naming them.
    let e = format(&original, 4, &bold()).expect_err("held");
    assert_eq!(
        e,
        OfficeError::FormattingHeld {
            target: "paragraph 5".into(),
            author: THEM.into()
        }
    );
    let entry = e.entry();
    assert_eq!(entry.problem, "office/formatting-held");
    assert!(entry.message.contains(THEM));
    // Its style can change, the paragraph's properties being nobody's change; the bold asked with it
    // is reported as left, and their markup is byte for byte what it was.
    let both = Formatting {
        bold: Some(true),
        style: Some("Heading 3".into()),
        ..Formatting::default()
    };
    let done = format(&original, 4, &both).expect("formats");
    assert_eq!(done.held_by, [THEM]);
    let after = parts(&done.bytes);
    let (old, new) = (&before["word/document.xml"], &after["word/document.xml"]);
    well_formed(new);
    let content = |p: &str| p[p.rfind("</w:pPr>").expect("its properties")..].to_string();
    assert_eq!(
        content(their_paragraph(new)),
        content(their_paragraph(old)),
        "their insertion, deletion and comment marks"
    );
    assert!(their_paragraph(new).starts_with(&format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading3"/><w:pPrChange {}><w:pPr><w:pStyle w:val="Heading2"/></w:pPr></w:pPrChange></w:pPr><w:del w:id="4""#,
        stamp(6)
    )));
    assert_eq!(after["word/comments.xml"], before["word/comments.xml"]);
    // Read back, their changes and comment say what they said, under their name and date.
    let key = |b: &[u8]| -> Vec<(MarkupKind, Option<String>, Option<String>, String)> {
        theirs(b)
            .into_iter()
            .map(|i| (i.kind, i.author, i.date, i.text))
            .collect()
    };
    assert_eq!(key(&done.bytes), key(&original));
    // A formatting change of theirs on a run is theirs too: the run is left, and they are named.
    let with_theirs = docx(&BODY.replacen(
        r#"<w:rPr><w:i/><w:sz w:val="28"/></w:rPr>"#,
        r#"<w:rPr><w:i/><w:sz w:val="28"/><w:rPrChange w:id="40" w:author="Them" w:date="2026-01-01T00:00:00Z"><w:rPr/></w:rPrChange></w:rPr>"#,
        1,
    ));
    let done = format(&with_theirs, 0, &bold()).expect("formats");
    assert_eq!(done.held_by, ["Them"]);
    let new = &parts(&done.bytes)["word/document.xml"];
    well_formed(new);
    assert!(new.contains(
        r#"<w:r><w:rPr><w:i/><w:sz w:val="28"/><w:rPrChange w:id="40" w:author="Them" w:date="2026-01-01T00:00:00Z"><w:rPr/></w:rPrChange></w:rPr><w:t>sized words.</w:t></w:r>"#
    ));
    assert!(new.contains(&format!("<w:rPrChange {}>", stamp(41))));
    // And a style change of theirs on the paragraph is not replaced by the agent's.
    let styled = docx(&BODY.replacen(
        r#"<w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#,
        r#"<w:pPr><w:pStyle w:val="Heading1"/><w:pPrChange w:id="50" w:author="Them" w:date="2026-01-01T00:00:00Z"><w:pPr/></w:pPrChange></w:pPr>"#,
        1,
    ));
    assert_eq!(
        format(&styled, 1, &style("Sub")).expect_err("held"),
        OfficeError::FormattingHeld {
            target: "paragraph 2".into(),
            author: "Them".into()
        }
    );
    // Their tracked style change reads as a formatting change of theirs, and the paragraph as the
    // style it has now.
    let m = read_markup(&styled).expect("reads");
    assert!(m.text.contains("# A heading"), "{}", m.text);
    let item = m
        .items
        .iter()
        .find(|i| i.kind == MarkupKind::Formatting)
        .expect("their change");
    assert_eq!(item.author.as_deref(), Some("Them"));
    assert_eq!(item.text, "A heading");
}

#[test]
fn a_paragraph_is_read_as_the_style_it_has_now_not_the_one_a_tracked_change_says_it_had() {
    // A body paragraph that was a heading before a tracked change: no heading mark, in either reader.
    let was_heading = docx(
        r#"<w:p><w:pPr><w:pStyle w:val="Normal"/><w:pPrChange w:id="9" w:author="Them" w:date="2026-01-01T00:00:00Z"><w:pPr><w:pStyle w:val="Heading1"/><w:outlineLvl w:val="0"/></w:pPr></w:pPrChange></w:pPr><w:r><w:t>Body now</w:t></w:r></w:p>"#,
    );
    let m = read_markup(&was_heading).expect("reads");
    assert_eq!(m.text, "Body now");
    let blocks = read_blocks_of(&was_heading).expect("blocks");
    assert_eq!(blocks[0].style.as_deref(), Some("Normal"));
    assert_eq!(blocks[0].heading, None);
    assert_eq!(blocks[0].text, "Body now");
}

#[test]
fn a_formatting_change_of_no_text_is_not_reported_and_keeps_no_mark() {
    let by = r#"w:author="Them" w:date="2026-01-01T00:00:00Z""#;
    let d = docx(&[
        // Deleted text whose formatting was changed, before words that stay.
        format!(
            r#"<w:p><w:del w:id="1" {by}><w:r><w:rPr><w:b/><w:rPrChange w:id="2" {by}><w:rPr/></w:rPrChange></w:rPr><w:delText>Gone. </w:delText></w:r></w:del><w:r><w:t>Kept words</w:t></w:r></w:p>"#
        ),
        // A run holding only a field's mark.
        format!(
            r#"<w:p><w:r><w:rPr><w:i/><w:rPrChange w:id="3" {by}/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:t>More words</w:t></w:r></w:p>"#
        ),
        // An empty paragraph made a heading.
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:pPrChange w:id="4" {by}><w:pPr/></w:pPrChange></w:pPr></w:p>"#
        ),
        r#"<w:p><w:r><w:t>Last words</w:t></w:r></w:p>"#.to_string(),
    ]
    .concat());
    let m = read_markup(&d).expect("reads");
    assert_eq!(m.text, "Kept words\nMore words\n\nLast words");
    let items: Vec<(MarkupKind, &str)> =
        m.items.iter().map(|i| (i.kind, i.text.as_str())).collect();
    assert_eq!(items, [(MarkupKind::Deletion, "Gone. ")]);
}
