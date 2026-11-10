//! Updating an existing deck (S088): a shape's text is replaced in place and a slide is added in the
//! deck's own layout, every other part stays as it was, each change is listed in its slide's notes
//! with why and its sources, and the claims read back.

mod support;

use std::collections::BTreeMap;

use cc_catalogue::Catalogued;
use cc_office::{
    Anchor, AnchorState, DeckDraft, DeckUpdate, EvidenceRef, Explanation, OfficeError, Paragraph,
    Revision, ShapeChange, ShapeTarget, SlideAdd, SlideDraft, Span, deck_text, read_deck_anchors,
    update_pptx, write_docx, write_pptx,
};
use support::{consistent, edited, elements, parts};

fn sample() -> Vec<u8> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pptx/deck.pptx");
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn source(doc: &str) -> EvidenceRef {
    EvidenceRef {
        doc: doc.into(),
        start: 10,
        end: 40,
        snippet_hash: "ab".into(),
    }
}

fn cite(id: &str, doc: &str) -> Anchor {
    Anchor {
        id: id.into(),
        evidence: vec![source(doc)],
    }
}

fn agent() -> Revision {
    Revision::agent("2026-11-10T09:00:00Z")
}

fn because(why: &str, doc: &str) -> Explanation {
    Explanation {
        why: why.into(),
        sources: vec![source(doc)],
    }
}

fn change(slide: usize, shape: ShapeTarget, paragraphs: Vec<Paragraph>) -> DeckUpdate {
    DeckUpdate {
        add: Vec::new(),
        replace: vec![ShapeChange {
            slide,
            shape,
            paragraphs,
            because: because("the visit moved to March", "plan.docx"),
        }],
    }
}

fn standing(id: &str) -> AnchorState {
    AnchorState::Standing { id: id.into() }
}

/// The parts of `after` that differ from `before`, or are new.
fn differing(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<String> {
    after
        .iter()
        .filter(|(name, body)| before.get(*name) != Some(*body))
        .map(|(name, _)| name.clone())
        .collect()
}

fn page(pptx: &[u8], number: u32) -> String {
    deck_text(pptx)
        .expect("reads")
        .into_iter()
        .find(|s| s.number == number)
        .map(|s| s.text)
        .expect("the slide")
}

#[test]
fn a_shape_is_changed_in_place_and_the_change_is_listed_in_the_slides_notes() {
    let deck = sample();
    let update = change(
        1,
        ShapeTarget::Body,
        vec![
            Paragraph {
                spans: vec![
                    Span::Claim {
                        text: "The team is on site on 3 and 4 March".into(),
                        anchor: cite("u1", "plan.docx"),
                    },
                    Span::Plain(", then writes its report.".into()),
                ],
            },
            Paragraph::plain("Travel & hotel are booked by the client."),
        ],
    );
    let done = update_pptx(&deck, &update, &agent()).expect("updates");
    assert_eq!((done.added, done.changed), (Vec::new(), vec![1]));
    let (before, after) = (parts(&deck), parts(&done.bytes));
    // No part is lost, and only the slide, its notes and what names the new parts are written again.
    assert!(before.keys().all(|name| after.contains_key(name)));
    assert_eq!(
        differing(&before, &after),
        [
            "[Content_Types].xml",
            "customXml/_rels/causal-companion-citations.xml.rels",
            "customXml/causal-companion-citations.xml",
            "customXml/itemProps1.xml",
            "ppt/_rels/presentation.xml.rels",
            "ppt/notesSlides/notesSlide1.xml",
            "ppt/slides/_rels/slide2.xml.rels",
            "ppt/slides/slide2.xml",
            "ppt/tags/tag1.xml",
        ]
    );
    consistent(&after);
    // The slide's other shapes are as they were; the body says the new text.
    assert_eq!(
        page(&done.bytes, 1),
        "## Slide 1: Mobilisation plan\n\
         The team is on site on 3 and 4 March, then writes its report.\n\
         Travel & hotel are booked by the client.\n\
         Day one: interviews\n\
         Day two: workshop\n\
         \n\
         Notes: Say the dates aloud.\n\
         Ask who books the room.\n\
         Change by Causal Companion, 2026-11-10T09:00:00Z: replaced the text of the body. \
         Before: \"Two days on site, then a written report. Travel & hotel are booked by the team.\" \
         Why: the visit moved to March. It stands on plan.docx, characters 10 to 40.\n\
         Sources:\n\
         The team is on site on 3 and 4 March (plan.docx, characters 10 to 40)"
    );
    // The shape is tagged and its claim reads back; an edit to the claim is seen.
    assert_eq!(read_deck_anchors(&done.bytes), Ok(vec![standing("u1")]));
    assert!(after["ppt/tags/tag1.xml"].contains(r#"<p:tag name="CC_SHAPE" val="1"/>"#));
    let moved = edited(&done.bytes, "ppt/slides/slide2.xml", |x| {
        x.replace("3 and 4 March", "5 and 6 March")
    });
    assert_eq!(
        read_deck_anchors(&moved),
        Ok(vec![AnchorState::Edited { id: "u1".into() }])
    );

    // A second update gives its shape a key of its own, and the first claim still stands.
    let again = update_pptx(
        &done.bytes,
        &change(
            3,
            ShapeTarget::Id(2),
            vec![Paragraph::claim(
                "The idea is back in the plan.",
                cite("u2", "minutes.pdf"),
            )],
        ),
        &agent(),
    )
    .expect("updates again");
    assert_eq!(
        read_deck_anchors(&again.bytes),
        Ok(vec![standing("u1"), standing("u2")])
    );
    let twice = parts(&again.bytes);
    assert!(twice["ppt/tags/tag2.xml"].contains(r#"<p:tag name="CC_SHAPE" val="2"/>"#));
    assert_eq!(
        twice["ppt/slides/slide2.xml"],
        after["ppt/slides/slide2.xml"]
    );
    consistent(&twice);
}

#[test]
fn a_slide_with_no_notes_is_given_them_and_everything_else_on_it_stays() {
    let deck = sample();
    let done = update_pptx(
        &deck,
        &change(
            2,
            ShapeTarget::Title,
            vec![Paragraph::plain("Costs to March")],
        ),
        &agent(),
    )
    .expect("updates");
    let (before, after) = (parts(&deck), parts(&done.bytes));
    consistent(&after);
    // The table beside the title is byte for byte what it was.
    let table = |x: &str| {
        let from = x.find("<p:graphicFrame>").expect("the table");
        let to = x.find("</p:graphicFrame>").expect("its end");
        x[from..to].to_string()
    };
    assert_eq!(
        table(&after["ppt/slides/slide1.xml"]),
        table(&before["ppt/slides/slide1.xml"])
    );
    for untouched in [
        "ppt/slides/slide2.xml",
        "ppt/slides/slide3.xml",
        "ppt/notesSlides/notesSlide1.xml",
    ] {
        assert_eq!(after[untouched], before[untouched], "{untouched} changed");
    }
    let text = page(&done.bytes, 2);
    assert!(text.starts_with("## Slide 2: Costs to March\n| Item | Cost |"));
    assert!(text.ends_with(
        "Notes: Change by Causal Companion, 2026-11-10T09:00:00Z: replaced the text of the title. \
         Before: \"Costs\" Why: the visit moved to March. It stands on plan.docx, characters 10 to 40."
    ));
    // With no claim in it, nothing is tagged and no citation map is added.
    assert!(!after.keys().any(|n| n.starts_with("ppt/tags/")));
    assert_eq!(
        read_deck_anchors(&done.bytes),
        Err(OfficeError::NoAnchorMap)
    );
    // The new notes page hangs off a notes master, which this deck did not have.
    let notes_rels = &after["ppt/notesSlides/_rels/notesSlide2.xml.rels"];
    assert!(notes_rels.contains("../notesMasters/notesMaster1.xml"));
    assert!(after["ppt/presentation.xml"].contains("<p:notesMasterIdLst>"));
}

/// A deck of the person's own, with a master, two layouts named in another language, a theme and a
/// notes master; its second slide's body is indented and bold.
fn own_deck() -> Vec<u8> {
    let draft = DeckDraft {
        title: "What led to the delay".into(),
        slides: vec![
            SlideDraft {
                title: "Cause".into(),
                bullets: vec![
                    Paragraph::claim(
                        "The supplier missed the March delivery.",
                        cite("c1", "notes.docx"),
                    ),
                    Paragraph::claim("The board decided to wait.", cite("c2", "minutes.pdf")),
                ],
                notes: Some("Say who was in the room.".into()),
            },
            SlideDraft {
                title: "Next steps".into(),
                bullets: vec![Paragraph::claim(
                    "A new date is agreed.",
                    cite("c3", "minutes.pdf"),
                )],
                notes: None,
            },
        ],
        run: Some("run-3".into()),
        harness: Some("h-9".into()),
    };
    let mut deck = write_pptx(&draft, None).expect("writes");
    for (n, name) in [(1, "Titelfolie"), (2, "Titel und Inhalt")] {
        deck = edited(
            &deck,
            &format!("ppt/slideLayouts/slideLayout{n}.xml"),
            |x| {
                x.replace(r#"name="Title Slide""#, &format!(r#"name="{name}""#))
                    .replace(r#"name="Title and Content""#, &format!(r#"name="{name}""#))
            },
        );
    }
    edited(&deck, "ppt/slides/slide2.xml", |x| {
        x.replace(
            r#"<a:p><a:r><a:rPr lang="en-GB" dirty="0"/><a:t>The supplier"#,
            r#"<a:p><a:pPr lvl="1"/><a:r><a:rPr lang="en-GB" b="1" dirty="0"/><a:t>The supplier"#,
        )
    })
}

fn new_slide(after: usize, title: &str, claim: &str, id: &str) -> SlideAdd {
    SlideAdd {
        after,
        slide: SlideDraft {
            title: title.into(),
            bullets: vec![
                Paragraph::claim(claim, cite(id, "plan.docx")),
                Paragraph::plain("A line with no claim."),
            ],
            notes: Some("Pause here.".into()),
        },
        because: because("the board asked for it", "minutes.pdf"),
    }
}

#[test]
fn slides_are_added_in_the_decks_own_layout_and_nothing_of_its_look_is_touched() {
    let deck = own_deck();
    let update = DeckUpdate {
        add: vec![
            new_slide(2, "Costs", "The delay cost four weeks.", "n1"),
            new_slide(0, "In short", "The launch moved to June.", "n2"),
        ],
        replace: vec![ShapeChange {
            slide: 2,
            shape: ShapeTarget::Body,
            paragraphs: vec![
                Paragraph::claim("The supplier delivered in April.", cite("c9", "notes.docx")),
                Paragraph::plain("The board waited."),
                Paragraph::plain("Nothing else changed."),
            ],
            because: because("the delivery note came in", "notes.docx"),
        }],
    };
    let done = update_pptx(&deck, &update, &agent()).expect("updates");
    let (before, after) = (parts(&deck), parts(&done.bytes));
    consistent(&after);
    // The slides as the new deck numbers them.
    assert_eq!((done.added, done.changed), (vec![1, 4], vec![3]));
    let titles: Vec<String> = deck_text(&done.bytes)
        .expect("reads")
        .iter()
        .map(|s| s.text.lines().next().unwrap_or("").to_string())
        .collect();
    assert_eq!(
        titles,
        [
            "## Slide 1: In short",
            "## Slide 2: What led to the delay",
            "## Slide 3: Cause",
            "## Slide 4: Costs",
            "## Slide 5: Next steps",
        ]
    );
    let ids: Vec<String> = elements(&after["ppt/presentation.xml"])
        .into_iter()
        .filter(|(n, _)| n == "p:sldId")
        .map(|(_, a)| a["id"].clone())
        .collect();
    assert_eq!(ids, ["259", "256", "257", "260", "258"]);

    // The deck's look is what it was: no master, layout or theme is added or written again, and the
    // slides the update left alone are as they were.
    let look = |p: &BTreeMap<String, String>| -> Vec<String> {
        p.keys()
            .filter(|n| {
                [
                    "ppt/slideMasters/",
                    "ppt/slideLayouts/",
                    "ppt/theme/",
                    "ppt/notesMasters/",
                ]
                .iter()
                .any(|folder| n.starts_with(folder))
            })
            .cloned()
            .collect()
    };
    assert_eq!(look(&after), look(&before));
    for kept in look(&before)
        .iter()
        .map(String::as_str)
        .chain(["ppt/slides/slide1.xml", "ppt/slides/slide3.xml"])
    {
        assert_eq!(after[kept], before[kept], "{kept} changed");
    }

    // Each new slide uses the deck's own content layout, found by its type, and fills its placeholders.
    for new in ["ppt/slides/slide4.xml", "ppt/slides/slide5.xml"] {
        let rels = &after[&new
            .replace("slides/", "slides/_rels/")
            .replace(".xml", ".xml.rels")];
        assert!(
            rels.contains(
                r#"relationships/slideLayout" Target="../slideLayouts/slideLayout2.xml""#
            ),
            "{rels}"
        );
        let slide = &after[new];
        assert!(slide.contains(r#"<p:ph type="title"/>"#) && slide.contains(r#"<p:ph idx="1"/>"#));
        // Nothing of a look is written into it: no font, colour, size or position.
        for invented in ["latin", "Fill", "Clr", " sz=", "<a:xfrm", "<a:off"] {
            let shapes = slide.split("</p:grpSpPr>").nth(1).expect("its shapes");
            let shapes = shapes.split("</p:spTree>").next().expect("the tree's end");
            assert!(!shapes.contains(invented), "{new} holds {invented}");
        }
    }

    // The changed shape keeps its own paragraph and run properties, on every new paragraph.
    let cause = &after["ppt/slides/slide2.xml"];
    assert!(cause.contains(
        r#"<a:p><a:pPr lvl="1"/><a:r><a:rPr lang="en-GB" b="1" dirty="0"/><a:t>The supplier delivered in April.</a:t></a:r></a:p>"#
    ));
    assert!(cause.contains(
        r#"<a:p><a:r><a:rPr lang="en-GB" dirty="0"/><a:t>The board waited.</a:t></a:r></a:p><a:p><a:r><a:rPr lang="en-GB" dirty="0"/><a:t>Nothing else changed.</a:t></a:r></a:p></p:txBody>"#
    ));
    // It keeps the tag it had, and its title is untouched.
    assert!(cause.contains(r#"<p:custDataLst><p:tags r:id="rId3"/></p:custDataLst>"#));
    assert_eq!(cause.matches("<p:tags ").count(), 1);
    assert!(cause.contains("<a:t>Cause</a:t>"));

    // The notes: what was there, then the change with what the shape read, why and its sources.
    assert!(page(&done.bytes, 3).ends_with(
        "Notes: Say who was in the room.\n\
         Sources:\n\
         The supplier missed the March delivery. (notes.docx, characters 10 to 40)\n\
         The board decided to wait. (minutes.pdf, characters 10 to 40)\n\
         Change by Causal Companion, 2026-11-10T09:00:00Z: replaced the text of the body. \
         Before: \"The supplier missed the March delivery. The board decided to wait.\" \
         Why: the delivery note came in. It stands on notes.docx, characters 10 to 40.\n\
         Sources:\n\
         The supplier delivered in April. (notes.docx, characters 10 to 40)"
    ));
    assert_eq!(
        page(&done.bytes, 4),
        "## Slide 4: Costs\n\
         The delay cost four weeks.\n\
         A line with no claim.\n\
         \n\
         Notes: Pause here.\n\
         Change by Causal Companion, 2026-11-10T09:00:00Z: added this slide. \
         Why: the board asked for it. It stands on minutes.pdf, characters 10 to 40.\n\
         Sources:\n\
         The delay cost four weeks. (plan.docx, characters 10 to 40)"
    );

    // The map keeps the run that wrote the deck and the claims still on it; the claims the changed
    // shape held are gone from it, and the new ones stand, each in a shape with a key of its own.
    assert_eq!(
        read_deck_anchors(&done.bytes),
        Ok(vec![
            standing("c3"),
            standing("n1"),
            standing("n2"),
            standing("c9")
        ])
    );
    let map = elements(&after["customXml/causal-companion-citations.xml"]);
    assert_eq!(
        (map[0].1["run"].as_str(), map[0].1["harness"].as_str()),
        ("run-3", "h-9")
    );
    let shapes: Vec<(&str, &str)> = map
        .iter()
        .filter(|(n, _)| n == "anchor")
        .map(|(_, a)| (a["id"].as_str(), a["shape"].as_str()))
        .collect();
    assert_eq!(shapes, [("c3", "2"), ("n1", "3"), ("n2", "4"), ("c9", "1")]);
    assert_eq!(
        after.values().filter(|b| b.contains("<citations")).count(),
        1
    );
}

#[test]
fn what_cannot_be_changed_is_refused_in_plain_words_and_nothing_is_written() {
    let deck = sample();
    let plain = |slide, shape| change(slide, shape, vec![Paragraph::plain("New text.")]);
    let refused = |update: &DeckUpdate| update_pptx(&deck, update, &agent()).expect_err("refused");

    let e = refused(&plain(9, ShapeTarget::Title));
    assert_eq!(
        e,
        OfficeError::SlideNotFound {
            slide: 9,
            slides: 3
        }
    );
    assert_eq!(
        e.entry().words(),
        "The change was not made: the deck has no slide 9. It has 3 slides. The deck may have \
         changed since it was read. Ask again and the agent will read it afresh."
    );
    // Slide 3 has no title; slide 2's table is not a shape that holds text.
    let e = refused(&plain(3, ShapeTarget::Title));
    assert_eq!(e.entry().problem, "office/shape-not-found");
    assert_eq!(
        e.entry().message,
        "The change was not made: on slide 3, the title was not found, or holds no text."
    );
    assert_eq!(
        refused(&plain(2, ShapeTarget::Id(4))).entry().problem,
        "office/shape-not-found"
    );
    // The sample's shapes share an id, which PowerPoint would not write: which one is not guessed.
    let e = refused(&plain(1, ShapeTarget::Id(2)));
    assert_eq!(e.entry().problem, "office/shape-unclear");
    assert_eq!(
        e.entry().message,
        "The change was not made: slide 1 has more than one shape numbered as shape 2, so the agent \
         cannot tell which one to change."
    );
    // The sample has no layouts, and none is invented for it.
    let add = DeckUpdate {
        add: vec![new_slide(1, "Costs", "The delay cost four weeks.", "n1")],
        replace: Vec::new(),
    };
    let e = refused(&add);
    assert_eq!(e, OfficeError::DeckHasNoLayout);
    assert_eq!(e.entry().problem, "office/deck-has-no-layout");
    let e = refused(&DeckUpdate {
        add: vec![new_slide(4, "Costs", "The delay cost four weeks.", "n1")],
        replace: Vec::new(),
    });
    assert_eq!(
        e,
        OfficeError::SlideNotFound {
            slide: 4,
            slides: 3
        }
    );

    // A claim's id is used once in a deck: one already on another slide, or given twice, is refused.
    let own = own_deck();
    let taken = change(
        2,
        ShapeTarget::Body,
        vec![Paragraph::claim(
            "A new date is agreed.",
            cite("c3", "x.md"),
        )],
    );
    let e = update_pptx(&own, &taken, &agent()).expect_err("refused");
    assert_eq!(e, OfficeError::AnchorTaken { id: "c3".into() });
    assert_eq!(
        e.entry().words(),
        "The change was not made: it would put the citation \"c3\" in the deck twice, and the two \
         claims could not be told apart. Ask again: the agent will write the change afresh."
    );
    let given_twice = DeckUpdate {
        add: vec![new_slide(1, "Costs", "The delay cost four weeks.", "n1")],
        replace: vec![ShapeChange {
            slide: 2,
            shape: ShapeTarget::Body,
            paragraphs: vec![Paragraph::claim("The launch moved.", cite("n1", "x.md"))],
            because: because("the plan changed", "plan.docx"),
        }],
    };
    assert_eq!(
        update_pptx(&own, &given_twice, &agent()),
        Err(OfficeError::AnchorTaken { id: "n1".into() })
    );
    let unsourced = change(
        2,
        ShapeTarget::Body,
        vec![Paragraph::claim(
            "A claim on nothing.",
            Anchor {
                id: "c8".into(),
                evidence: Vec::new(),
            },
        )],
    );
    let e = update_pptx(&own, &unsourced, &agent()).expect_err("refused");
    assert_eq!(e, OfficeError::BadAnchor { id: "c8".into() });
    assert_eq!(e.entry().problem, "office/bad-anchor");

    // A deck that can run code is never written, and what is not a deck is not one.
    let macros = edited(&own, "[Content_Types].xml", |x| {
        x.replace(
            "presentationml.presentation.main+xml",
            "presentation.macroEnabled.main+xml",
        )
    });
    let e = update_pptx(&macros, &plain(1, ShapeTarget::Title), &agent()).expect_err("refused");
    assert_eq!(e, OfficeError::DeckCanRunCode);
    assert_eq!(
        e.entry().words(),
        "This deck holds macros, embedded controls or programs, so it was not changed: the app \
         never writes a file that can run code. Save a copy in PowerPoint as a PowerPoint \
         Presentation (.pptx) without them, and ask again."
    );
    let docx = write_docx(
        &cc_office::DocumentDraft {
            title: "T".into(),
            sections: vec![],
            run: None,
            harness: None,
        },
        None,
    )
    .expect("writes");
    for not_a_deck in [docx.as_slice(), b"no".as_slice()] {
        assert_eq!(
            update_pptx(not_a_deck, &plain(1, ShapeTarget::Title), &agent()),
            Err(OfficeError::NotAPowerPointFile)
        );
    }
    // With nothing asked, the deck comes back as it was.
    let same = update_pptx(&deck, &DeckUpdate::default(), &agent()).expect("nothing to do");
    assert_eq!(same.bytes, deck);
}

#[test]
fn a_shape_changed_twice_in_one_update_holds_the_last_change_and_its_claim() {
    // The second change gives its claim the id the first gave: only the last stands, so the id is
    // in the deck once, and the notes list both changes.
    let own = own_deck();
    let again = |text: &str| ShapeChange {
        slide: 2,
        shape: ShapeTarget::Body,
        paragraphs: vec![Paragraph::claim(text, cite("n1", "plan.docx"))],
        because: because("the plan changed", "plan.docx"),
    };
    let update = DeckUpdate {
        add: Vec::new(),
        replace: vec![
            again("The launch moved to May."),
            again("The launch moved to June."),
        ],
    };
    let done = update_pptx(&own, &update, &agent()).expect("updates");
    consistent(&parts(&done.bytes));
    assert_eq!(done.changed, [2]);
    assert_eq!(
        read_deck_anchors(&done.bytes),
        Ok(vec![standing("c3"), standing("n1")])
    );
    let text = page(&done.bytes, 2);
    assert!(text.contains("The launch moved to June."));
    assert!(text.contains("Before: \"The launch moved to May.\""));
    let body = text.split("Notes:").next().expect("the slide's text");
    assert!(!body.contains("The launch moved to May."));
}

#[test]
fn a_damaged_deck_is_called_a_deck_and_never_a_word_document() {
    let broken = edited(&own_deck(), "ppt/slides/slide2.xml", |x| {
        x.replacen("</p:txBody>", "</p:spPr>", 1)
    });
    let damaged = OfficeError::DeckDamaged {
        part: "ppt/slides/slide2.xml".into(),
    };
    let e = update_pptx(
        &broken,
        &change(2, ShapeTarget::Body, vec![Paragraph::plain("New text.")]),
        &agent(),
    )
    .expect_err("refused");
    assert_eq!(e, damaged);
    assert_eq!(
        e.entry().words(),
        "This deck is damaged and could not be read (ppt/slides/slide2.xml). \
         Open it in PowerPoint, save a copy, and try the copy."
    );
    assert_eq!(deck_text(&broken), Err(damaged.clone()));
    assert_eq!(read_deck_anchors(&broken), Err(damaged));
}

const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The presentation part written as valid files may write it: its own elements with no prefix, and
/// the relationships namespace under another one.
fn other_prefixes(deck: &[u8]) -> Vec<u8> {
    edited(deck, "ppt/presentation.xml", |x| {
        x.replace("<p:", "<")
            .replace("</p:", "</")
            .replace("xmlns:p=", "xmlns=")
            .replace(" r:id=", " rel:id=")
            .replace("xmlns:r=", "xmlns:rel=")
    })
}

/// The presentation's lists' entries in order: each one's name, the namespace it is in, its
/// relationship and the namespace that attribute is in.
fn listed(presentation: &str) -> Vec<(String, String, String, String)> {
    use quick_xml::NsReader;
    use quick_xml::events::Event;
    use quick_xml::name::ResolveResult;
    let bound = |ns: &ResolveResult<'_>| match ns {
        ResolveResult::Bound(n) => n.0.to_string(),
        _ => String::new(),
    };
    let mut reader = NsReader::from_str(presentation);
    let mut out = Vec::new();
    loop {
        let (ns, event) = reader.read_resolved_event().expect("the XML parses");
        let ns = bound(&ns);
        match &event {
            Event::Start(e) | Event::Empty(e) => {
                let local = e.local_name().into_inner().to_string();
                if !["sldId", "notesMasterId"].contains(&local.as_str()) {
                    continue;
                }
                let rel = e
                    .attributes()
                    .map(|a| a.expect("an attribute"))
                    .find(|a| a.key.prefix().is_some() && a.key.local_name().into_inner() == "id")
                    .expect("its relationship");
                let rel_ns = bound(&reader.resolver().resolve_attribute(rel.key).0);
                out.push((local, ns, rel.value.to_string(), rel_ns));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

#[test]
fn a_deck_whose_presentation_part_uses_other_prefixes_is_updated_like_any_other() {
    let in_place = |entries: &[(String, String, String, String)]| {
        assert!(
            entries
                .iter()
                .all(|(_, ns, _, rel_ns)| ns == P && rel_ns == R),
            "{entries:?}"
        );
    };
    let titles = |deck: &[u8]| -> Vec<String> {
        deck_text(deck)
            .expect("reads")
            .iter()
            .map(|s| s.text.lines().next().unwrap_or_default().to_string())
            .collect()
    };

    // A slide added to the deck's own list: the list keeps its tags and its entries as written.
    let own = other_prefixes(&own_deck());
    let add = DeckUpdate {
        add: vec![new_slide(1, "Costs", "The delay cost four weeks.", "n1")],
        replace: Vec::new(),
    };
    let done = update_pptx(&own, &add, &agent()).expect("updates");
    let after = parts(&done.bytes);
    consistent(&after);
    assert_eq!(done.added, [2]);
    assert_eq!(
        titles(&done.bytes),
        [
            "## Slide 1: What led to the delay",
            "## Slide 2: Costs",
            "## Slide 3: Cause",
            "## Slide 4: Next steps"
        ]
    );
    let entries = listed(&after["ppt/presentation.xml"]);
    in_place(&entries);
    assert_eq!(entries.iter().filter(|e| e.0 == "sldId").count(), 4);
    assert!(after["ppt/presentation.xml"].contains(r#"<sldId id="256" rel:id=""#));
    assert_eq!(
        read_deck_anchors(&done.bytes),
        Ok(vec![
            standing("c1"),
            standing("c2"),
            standing("c3"),
            standing("n1")
        ])
    );

    // A deck that lists no slides is given a list.
    let empty = edited(&own, "ppt/presentation.xml", |x| {
        let from = x.find("<sldIdLst>").expect("the list");
        let to = x.find("</sldIdLst>").expect("its end") + "</sldIdLst>".len();
        format!("{}{}", &x[..from], &x[to..])
    });
    let first = DeckUpdate {
        add: vec![new_slide(0, "Costs", "The delay cost four weeks.", "n1")],
        replace: Vec::new(),
    };
    let done = update_pptx(&empty, &first, &agent()).expect("updates");
    let after = parts(&done.bytes);
    consistent(&after);
    assert_eq!(titles(&done.bytes), ["## Slide 1: Costs"]);
    in_place(&listed(&after["ppt/presentation.xml"]));

    // A deck with no notes master is given one, entered beside the slides it lists.
    let plain = other_prefixes(&sample());
    let done = update_pptx(
        &plain,
        &change(
            2,
            ShapeTarget::Title,
            vec![Paragraph::plain("Costs to March")],
        ),
        &agent(),
    )
    .expect("updates");
    let after = parts(&done.bytes);
    consistent(&after);
    let entries = listed(&after["ppt/presentation.xml"]);
    in_place(&entries);
    let names: Vec<&str> = entries.iter().map(|e| e.0.as_str()).collect();
    assert_eq!(names, ["notesMasterId", "sldId", "sldId", "sldId"]);
    assert!(page(&done.bytes, 2).starts_with("## Slide 2: Costs to March\n"));
}
