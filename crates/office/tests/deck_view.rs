//! A deck read for the app to show (S090): each slide's title, text, pictures, notes and sources, on
//! the reader's sample deck and on a deck the app wrote.

mod support;

use std::io::{Cursor, Read, Write};

use cc_office::{
    Anchor, AnchorState, DeckDraft, DeckSlide, EvidenceRef, OfficeError, Paragraph, SlideClaim,
    SlideDraft, SlidePicture, Span, deck_view, write_pptx,
};
use support::edited;
use zip::ZipArchive;
use zip::write::SimpleFileOptions;

fn sample() -> Vec<u8> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pptx/deck.pptx");
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn cite(id: &str, doc: &str, start: u64) -> Anchor {
    Anchor {
        id: id.into(),
        evidence: vec![EvidenceRef {
            doc: doc.into(),
            start,
            end: start + 30,
            snippet_hash: "ab".into(),
        }],
    }
}

fn written() -> Vec<u8> {
    let deck = DeckDraft {
        title: "What led to the delay".into(),
        slides: vec![
            SlideDraft {
                title: "Cause".into(),
                bullets: vec![
                    Paragraph::claim(
                        "The supplier missed the March delivery.",
                        cite("c1", "notes.docx", 10),
                    ),
                    Paragraph {
                        spans: vec![
                            Span::Claim {
                                text: "The board decided to wait".into(),
                                anchor: cite("c2", "minutes.pdf", 70),
                            },
                            Span::Plain(", as costs were under budget.".into()),
                        ],
                    },
                ],
                notes: Some("Say who was in the room.".into()),
            },
            SlideDraft {
                title: "Next steps".into(),
                bullets: vec![
                    Paragraph::plain("Agree a new date."),
                    Paragraph::claim("The venue is free in May.", cite("c3", "venue.md", 5)),
                ],
                notes: None,
            },
        ],
        run: Some("run-3".into()),
        harness: Some("h-9".into()),
    };
    write_pptx(&deck, None).expect("writes")
}

/// The file with parts added or replaced, bytes as they are (a picture is not text).
fn with_parts(file: &[u8], put: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = ZipArchive::new(Cursor::new(file)).expect("a zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("an entry");
        let name = f.name().expect("a name").into_owned();
        if put.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).expect("read");
        out.start_file(name.as_str(), SimpleFileOptions::default())
            .expect("starts");
        out.write_all(&bytes).expect("writes");
    }
    for (name, bytes) in put {
        out.start_file(*name, SimpleFileOptions::default())
            .expect("starts");
        out.write_all(bytes).expect("writes");
    }
    out.finish().expect("finishes").into_inner()
}

fn part(file: &[u8], name: &str) -> String {
    support::parts(file)[name].clone()
}

/// An invented picture's bytes: the PNG signature and a few more, enough to tell it from another.
fn png(tail: u8) -> Vec<u8> {
    vec![
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0xff, tail,
    ]
}

const IMAGE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

fn pic(id: u32, description: &str, blip: &str) -> String {
    format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Picture {id}" descr="{description}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip {blip}/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr/></p:pic>"#
    )
}

/// The written deck with pictures on its "Cause" slide: one embedded with a description, the same
/// file a second time inside a group with none, one linked from outside the deck, and one whose
/// file the deck does not hold.
fn with_pictures() -> Vec<u8> {
    let deck = written();
    let slide = part(&deck, "ppt/slides/slide2.xml").replace(
        "</p:spTree>",
        &format!(
            "{}<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"41\" name=\"Group\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{}</p:grpSp>{}{}</p:spTree>",
            pic(40, "The delivery note, signed &amp; dated", r#"r:embed="rIdPic1""#),
            pic(42, "", r#"r:embed="rIdPic1""#),
            pic(43, "A chart kept elsewhere", r#"r:link="rIdPic2""#),
            pic(44, "A photograph that was removed", r#"r:embed="rIdPic3""#),
        ),
    );
    let rels = part(&deck, "ppt/slides/_rels/slide2.xml.rels").replace(
        "</Relationships>",
        &format!(
            r#"<Relationship Id="rIdPic1" Type="{IMAGE_REL}" Target="../media/image1.png"/><Relationship Id="rIdPic2" Type="{IMAGE_REL}" Target="https://example.invalid/chart.png" TargetMode="External"/><Relationship Id="rIdPic3" Type="{IMAGE_REL}" Target="../media/photo.jpeg"/></Relationships>"#
        ),
    );
    let types = part(&deck, "[Content_Types].xml").replacen(
        "<Default ",
        r#"<Default Extension="png" ContentType="image/png"/><Default "#,
        1,
    );
    with_parts(
        &deck,
        &[
            ("[Content_Types].xml", types.into_bytes()),
            ("ppt/slides/slide2.xml", slide.into_bytes()),
            ("ppt/slides/_rels/slide2.xml.rels", rels.into_bytes()),
            ("ppt/media/image1.png", png(7)),
        ],
    )
}

fn lines(s: &[&str]) -> Vec<String> {
    s.iter().map(|l| l.to_string()).collect()
}

#[test]
fn the_sample_decks_slides_are_shown_in_its_order_with_title_text_notes_and_the_hidden_one_marked()
{
    let slides = deck_view(&sample()).expect("read");
    assert_eq!(
        slides,
        [
            DeckSlide {
                number: 1,
                hidden: false,
                title: Some("Mobilisation plan".into()),
                lines: lines(&[
                    "Two days on site, then a written report.",
                    "Travel & hotel are booked by the team.",
                    "Day one: interviews",
                    "Day two: workshop",
                ]),
                notes: lines(&["Say the dates aloud.", "Ask who books the room."]),
                pictures: vec![],
                claims: vec![],
            },
            DeckSlide {
                number: 2,
                hidden: false,
                title: Some("Costs".into()),
                lines: lines(&[
                    "| Item | Cost |",
                    "|---|---|",
                    "| Travel | 920 |",
                    "| Hotel \\| two nights | 960 |",
                    "| Total across both |  |",
                ]),
                notes: vec![],
                pictures: vec![],
                claims: vec![],
            },
            DeckSlide {
                number: 3,
                hidden: true,
                title: None,
                lines: lines(&["An idea set aside."]),
                notes: vec![],
                pictures: vec![],
                claims: vec![],
            },
        ],
        "a deck the app did not write has no sources of its own"
    );
}

#[test]
fn a_written_decks_slides_carry_their_claims_as_sources_with_the_notes_that_list_them() {
    let slides = deck_view(&written()).expect("read");
    assert_eq!(slides.len(), 3);
    assert_eq!(slides[0].title.as_deref(), Some("What led to the delay"));
    assert!(slides[0].claims.is_empty() && slides[0].notes.is_empty());

    let cause = &slides[1];
    assert_eq!((cause.number, cause.title.as_deref()), (2, Some("Cause")));
    assert_eq!(
        cause.lines,
        lines(&[
            "The supplier missed the March delivery.",
            "The board decided to wait, as costs were under budget.",
        ])
    );
    assert_eq!(
        cause.notes,
        lines(&[
            "Say who was in the room.",
            "Sources:",
            "The supplier missed the March delivery. (notes.docx, characters 10 to 40)",
            "The board decided to wait (minutes.pdf, characters 70 to 100)",
        ])
    );
    let source = |doc: &str, start: u64| EvidenceRef {
        doc: doc.into(),
        start,
        end: start + 30,
        snippet_hash: "ab".into(),
    };
    assert_eq!(
        cause.claims,
        [
            SlideClaim {
                state: AnchorState::Standing { id: "c1".into() },
                text: Some("The supplier missed the March delivery.".into()),
                evidence: vec![source("notes.docx", 10)],
            },
            SlideClaim {
                state: AnchorState::Standing { id: "c2".into() },
                text: Some("The board decided to wait".into()),
                evidence: vec![source("minutes.pdf", 70)],
            },
        ]
    );
    // Each claim is on the slide that holds its shape, not on every slide.
    assert_eq!(
        slides[2].claims,
        [SlideClaim {
            state: AnchorState::Standing { id: "c3".into() },
            text: Some("The venue is free in May.".into()),
            evidence: vec![source("venue.md", 5)],
        }]
    );
}

#[test]
fn a_claim_edited_in_powerpoint_shows_as_edited_and_one_whose_shape_is_deleted_is_not_listed() {
    let changed = edited(&written(), "ppt/slides/slide2.xml", |x| {
        x.replace("March", "April")
    });
    let slides = deck_view(&changed).expect("read");
    assert_eq!(
        slides[1]
            .claims
            .iter()
            .map(|c| (c.state.clone(), c.text.as_deref()))
            .collect::<Vec<_>>(),
        [
            (AnchorState::Edited { id: "c1".into() }, None),
            (
                AnchorState::Standing { id: "c2".into() },
                Some("The board decided to wait")
            ),
        ]
    );
    assert_eq!(
        slides[1].claims[0].evidence[0].doc, "notes.docx",
        "its sources are still named"
    );

    let gone = edited(&written(), "ppt/slides/slide2.xml", |x| {
        let start = x
            .find(r#"<p:sp><p:nvSpPr><p:cNvPr id="3""#)
            .expect("the shape");
        let end = start + x[start..].find("</p:sp>").expect("its end") + "</p:sp>".len();
        format!("{}{}", &x[..start], &x[end..])
    });
    let slides = deck_view(&gone).expect("read");
    assert!(slides[1].claims.is_empty(), "{:?}", slides[1].claims);
    assert_eq!(slides[2].claims.len(), 1, "the other slide keeps its own");
}

#[test]
fn a_slides_pictures_are_the_files_it_embeds_found_through_its_relationships() {
    let slides = deck_view(&with_pictures()).expect("read");
    assert!(slides[0].pictures.is_empty() && slides[2].pictures.is_empty());
    assert_eq!(
        slides[1].pictures,
        [
            SlidePicture {
                name: "image1.png".into(),
                media_type: "image/png".into(),
                description: Some("The delivery note, signed & dated".into()),
                bytes: png(7),
            },
            // The same file inside a group, with nothing said of it.
            SlidePicture {
                name: "image1.png".into(),
                media_type: "image/png".into(),
                description: None,
                bytes: png(7),
            },
            // A file the deck names and does not hold: listed, with no bytes; its type from its name.
            SlidePicture {
                name: "photo.jpeg".into(),
                media_type: "image/jpeg".into(),
                description: Some("A photograph that was removed".into()),
                bytes: vec![],
            },
        ],
        "a picture linked from outside the deck is not listed: nothing is fetched"
    );
    // The pictures change nothing else the slide shows.
    assert_eq!(slides[1].claims.len(), 2);
    assert_eq!(slides[1].lines.len(), 2);
}

#[test]
fn what_is_not_a_deck_or_is_damaged_is_refused_in_a_decks_words() {
    assert_eq!(
        deck_view(b"not a zip"),
        Err(OfficeError::NotAPowerPointFile)
    );
    assert_eq!(deck_view(b""), Err(OfficeError::NotAPowerPointFile));
    let broken = edited(&written(), "ppt/slides/slide2.xml", |x| {
        x.replace("</p:sld>", "</p:sl")
    });
    assert_eq!(
        deck_view(&broken),
        Err(OfficeError::DeckDamaged {
            part: "ppt/slides/slide2.xml".into()
        })
    );
    let map = edited(
        &written(),
        "customXml/causal-companion-citations.xml",
        |x| x.replace("</citations>", "</citation"),
    );
    assert!(
        matches!(deck_view(&map), Err(OfficeError::DeckDamaged { part }) if part.starts_with("customXml/")),
        "a damaged map is said, not read as no sources"
    );
}
