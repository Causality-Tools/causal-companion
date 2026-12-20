//! The living Wiki, extracted (S477, arc F1, ADR 0153): the project's Wiki pages a map writes by code
//! from the documents' cards and topics, with no model. Every line is a document's own words, quoted, or
//! a link to the document or page it comes from.
//!
//! - **The pages**: `overview.md`, the folder at a glance; `themes/<topic>.md`, a page per topic;
//!   `entities/<name>.md`, a page per person or organisation named in more than one document or
//!   writing or receiving email; `timeline.md`, every dated sentence in date order; and
//!   `documents/<id>/card.md`, each document's card.
//! - **What a question found joins them later** (S480): a page here is the start of what the folder is
//!   known to hold, not the end of it.
//! - **A page orients and is never evidence** (ADR 0105, 0123): a question still reads the documents.

use cc_extract::card::{Card, LABEL_LINE, Labels};
use cc_extract::topics::Topic;
use std::collections::BTreeMap;

/// One document as its pages are written from it.
#[derive(Debug, Clone, Copy)]
pub struct Doc<'a> {
    pub id: &'a str,
    pub card: &'a Card,
    pub labels: Option<&'a Labels>,
}

/// One page to write: its path in the Wiki, title, one line saying what it holds, and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub path: String,
    pub title: String,
    pub description: String,
    pub body: String,
}

pub const OVERVIEW: &str = "overview.md";
pub const TIMELINE: &str = "timeline.md";

/// The Wiki path of a document's card.
pub fn card_path(id: &str) -> String {
    format!("documents/{id}/card.md")
}

/// A name as a page's file name: lowercase letters and digits, words joined by `-`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.chars().count() >= 60 {
            break;
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "page".into() } else { out }
}

/// `../` as many times as `path` lies folders deep in the Wiki.
fn up(path: &str) -> String {
    "../".repeat(path.matches('/').count())
}

/// A link from the page at `from` to the Wiki page at `to`.
fn link(from: &str, to: &str, words: &str) -> String {
    format!("[{}]({}{})", words.replace(['[', ']'], ""), up(from), to)
}

/// A link from the page at `from` to a document in the Working Folder, which holds the Wiki's folder.
fn source(from: &str, path: &str) -> String {
    format!("[{}]({}../{})", path, up(from), path.replace(' ', "%20"))
}

/// The people and organisations worth a page: named in two documents or more, or on an email's
/// headers; by how many documents name them, then by name.
fn entities(docs: &[Doc<'_>]) -> Vec<(String, Vec<usize>)> {
    let mut by: BTreeMap<String, (String, Vec<usize>, bool)> = BTreeMap::new();
    for (i, d) in docs.iter().enumerate() {
        let headed = d.card.from.iter().chain(&d.card.to);
        let named = d.card.names.iter();
        for (n, header) in named.map(|n| (n, false)).chain(headed.map(|n| (n, true))) {
            if n.contains('@') {
                continue;
            }
            let e = by
                .entry(n.to_lowercase())
                .or_insert_with(|| (n.clone(), Vec::new(), false));
            if !e.1.contains(&i) {
                e.1.push(i);
            }
            e.2 |= header;
        }
    }
    let mut out: Vec<(String, Vec<usize>)> = by
        .into_values()
        .filter(|(_, ds, header)| ds.len() >= 2 || *header)
        .map(|(n, ds, _)| (n, ds))
        .collect();
    out.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    out
}

/// A date's place in time, for the timeline: (year, month, day), each 0 where it is not given. None
/// for words that are no date this can place.
pub fn when(date: &str, year_of_document: Option<i32>) -> Option<(i32, u32, u32)> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let mut year = 0;
    let mut month = 0;
    let mut day = 0;
    // ISO first: 2026-02-24.
    let parts: Vec<&str> = date.trim().split('-').collect();
    if parts.len() == 3 && parts[0].len() == 4 {
        let y = parts[0].parse().ok()?;
        let m = parts[1].parse().ok()?;
        let d = parts[2].get(..2).unwrap_or(parts[2]).parse().ok()?;
        return Some((y, m, d));
    }
    for w in date.split(|c: char| !c.is_alphanumeric()) {
        let lw = w.to_lowercase();
        if let Some(m) = MONTHS
            .iter()
            .position(|m| lw.len() >= 3 && lw.starts_with(m))
        {
            month = m as u32 + 1;
        } else if let Ok(n) = w
            .trim_end_matches(|c: char| c.is_alphabetic())
            .parse::<u32>()
        {
            if (1000..3000).contains(&n) {
                year = n as i32;
            } else if (1..=31).contains(&n) && day == 0 {
                day = n;
            }
        }
    }
    if month == 0 && year == 0 {
        return None;
    }
    if year == 0 {
        year = year_of_document.unwrap_or(0);
    }
    Some((year, month, day))
}

fn year_of(card: &Card) -> Option<i32> {
    card.when
        .as_deref()
        .and_then(|w| when(w, None))
        .map(|w| w.0)
        .filter(|y| *y > 0)
}

/// Every page of the extracted Wiki, from the documents' cards and the folder's topics.
pub fn pages(docs: &[Doc<'_>], topics: &[Topic]) -> Vec<Written> {
    let mut out = Vec::new();
    let topic_of: BTreeMap<usize, usize> = topics
        .iter()
        .enumerate()
        .flat_map(|(t, topic)| topic.members.iter().map(move |m| (*m, t)))
        .collect();
    let topic_path = |t: usize| format!("themes/{}.md", slug(&topics[t].name));
    let people = entities(docs);
    let person_path = |name: &str| format!("entities/{}.md", slug(name));
    // Each document's card.
    for (i, d) in docs.iter().enumerate() {
        let path = card_path(d.id);
        let c = d.card;
        let mut b = format!("# {}\n\n", c.title);
        b.push_str(&format!("- Document: {}\n", source(&path, &c.path)));
        b.push_str(&format!("- Kind: {}\n", c.kind));
        if let Some(w) = &c.when {
            b.push_str(&format!("- Date: {w}\n"));
        }
        if let Some(t) = topic_of.get(&i) {
            b.push_str(&format!(
                "- Topic: {}\n",
                link(&path, &topic_path(*t), &topics[*t].name)
            ));
        }
        if let Some(l) = d.labels {
            let w = l.words();
            if !w.is_empty() {
                b.push_str(&format!("- Holds, System One says: {}\n", w.join(", ")));
            }
        }
        if !c.from.is_empty() {
            b.push_str(&format!("- From: {}\n", c.from.join(", ")));
        }
        if !c.to.is_empty() {
            b.push_str(&format!("- To: {}\n", c.to.join(", ")));
        }
        let names: Vec<String> = c
            .names
            .iter()
            .map(
                |n| match people.iter().find(|(p, _)| p.eq_ignore_ascii_case(n)) {
                    Some((p, _)) => link(&path, &person_path(p), n),
                    None => n.clone(),
                },
            )
            .collect();
        for (label, list) in [
            ("Names", names),
            ("Dates", c.dates.clone()),
            ("Amounts", c.amounts.clone()),
            ("Files named", c.files.clone()),
            ("Key phrases", c.phrases.clone()),
            ("Headings", c.headings.clone()),
        ] {
            if !list.is_empty() {
                b.push_str(&format!("- {label}: {}\n", list.join(", ")));
            }
        }
        if !c.sentences.is_empty() {
            b.push_str("\n## Key sentences\n\n");
            for s in &c.sentences {
                b.push_str(&format!("> {s}\n\n"));
            }
        }
        out.push(Written {
            path,
            title: c.title.clone(),
            description: format!("The card of {}, made by code", c.path),
            body: b,
        });
    }
    // A page per topic.
    for (t, topic) in topics.iter().enumerate() {
        let path = topic_path(t);
        let mut b = format!(
            "# {}\n\n{} documents, grouped by meaning.\n\n",
            topic.name,
            topic.members.len()
        );
        for &m in &topic.members {
            let Some(d) = docs.get(m) else { continue };
            b.push_str(&format!(
                "## {}\n\n{} · {}{}\n\n",
                link(&path, &card_path(d.id), &d.card.title),
                d.card.kind,
                source(&path, &d.card.path),
                d.card
                    .when
                    .as_deref()
                    .map(|w| format!(" · {w}"))
                    .unwrap_or_default()
            ));
            for s in d.card.sentences.iter().take(2) {
                b.push_str(&format!("> {s}\n\n"));
            }
        }
        out.push(Written {
            path,
            title: topic.name.clone(),
            description: format!("A topic of {} documents", topic.members.len()),
            body: b,
        });
    }
    // A page per person or organisation.
    for (name, ds) in &people {
        let path = person_path(name);
        let mut b = format!("# {name}\n\nNamed in {} documents.\n\n", ds.len());
        for &i in ds {
            let d = &docs[i];
            let role = if d.card.from.iter().any(|f| f == name) {
                " (sent it)"
            } else if d.card.to.iter().any(|f| f == name) {
                " (sent to)"
            } else {
                ""
            };
            b.push_str(&format!(
                "- {}{role} · {}\n",
                link(&path, &card_path(d.id), &d.card.title),
                source(&path, &d.card.path)
            ));
            let lower = name.to_lowercase();
            for s in d
                .card
                .sentences
                .iter()
                .chain(d.card.dated.iter().map(|(_, s)| s))
                .filter(|s| s.to_lowercase().contains(&lower))
                .take(2)
            {
                b.push_str(&format!("  > {s}\n"));
            }
        }
        out.push(Written {
            path,
            title: name.clone(),
            description: format!("Named in {} documents", ds.len()),
            body: b,
        });
    }
    // The timeline.
    // Each dated sentence: its place in time, its document, the date and the sentence.
    type Dated<'d> = ((i32, u32, u32), usize, &'d str, &'d str);
    let mut dated: Vec<Dated<'_>> = Vec::new();
    for (i, d) in docs.iter().enumerate() {
        let year = year_of(d.card);
        for (date, sentence) in &d.card.dated {
            if let Some(w) = when(date, year) {
                dated.push((w, i, date.as_str(), sentence.as_str()));
            }
        }
    }
    dated.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    dated.dedup_by(|a, b| a.3 == b.3);
    let mut b = String::from(
        "# Timeline\n\nEvery sentence of the folder that names a date, in date order.\n\n",
    );
    for (_, i, date, sentence) in &dated {
        let d = &docs[*i];
        b.push_str(&format!(
            "- **{date}** · {}\n  > {sentence}\n",
            link(TIMELINE, &card_path(d.id), &d.card.title)
        ));
    }
    out.push(Written {
        path: TIMELINE.into(),
        title: "Timeline".into(),
        description: format!("{} dated sentences in date order", dated.len()),
        body: b,
    });
    // The overview.
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for d in docs {
        *kinds.entry(d.card.kind.as_str()).or_default() += 1;
    }
    let mut b = format!(
        "# The folder at a glance\n\n{} documents: {}. Written by code from each document's own words; a question still reads the documents.\n\n",
        docs.len(),
        kinds
            .iter()
            .map(|(k, n)| format!("{n} {k}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !topics.is_empty() {
        b.push_str("## Topics\n\n");
        for (t, topic) in topics.iter().enumerate() {
            b.push_str(&format!(
                "- {} ({} documents)\n",
                link(OVERVIEW, &topic_path(t), &topic.name),
                topic.members.len()
            ));
        }
        b.push('\n');
    }
    if !people.is_empty() {
        b.push_str("## People and organisations\n\n");
        for (name, ds) in people.iter().take(30) {
            b.push_str(&format!(
                "- {} ({} documents)\n",
                link(OVERVIEW, &person_path(name), name),
                ds.len()
            ));
        }
        b.push('\n');
    }
    let holding = |f: fn(&Labels) -> f64| -> Vec<String> {
        docs.iter()
            .filter(|d| d.labels.is_some_and(|l| f(l) >= LABEL_LINE))
            .map(|d| link(OVERVIEW, &card_path(d.id), &d.card.title))
            .collect()
    };
    for (head, f) in [
        (
            "Decisions",
            (|l: &Labels| l.decisions) as fn(&Labels) -> f64,
        ),
        ("Actions", |l: &Labels| l.actions),
        ("Problems", |l: &Labels| l.problems),
    ] {
        let list = holding(f);
        if !list.is_empty() {
            b.push_str(&format!(
                "## Where the {} are, System One says\n\n",
                head.to_lowercase()
            ));
            for l in list {
                b.push_str(&format!("- {l}\n"));
            }
            b.push('\n');
        }
    }
    b.push_str(&format!(
        "See the {}.\n",
        link(OVERVIEW, TIMELINE, "timeline")
    ));
    out.push(Written {
        path: OVERVIEW.into(),
        title: "The folder at a glance".into(),
        description: format!(
            "{} documents, their topics, people and timeline",
            docs.len()
        ),
        body: b,
    });
    out
}

/// What reading one document in depth found (S480): its summary's sentences, where one was
/// written, and the links the graph cites it for, each "from · kind · to".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub summary: Vec<String>,
    pub links: Vec<String>,
}

/// The most links a page lists from what was found in depth.
const FOUND_MOST: usize = 12;

/// What was found in depth, written back into the pages (S480): each document's card says what it
/// was found to state; a person's or organisation's page, what was found of them; a topic's page,
/// what its documents were found to state; and the overview, how much is read in depth so far.
pub fn write_back(pages: &mut [Written], found: &BTreeMap<String, Found>, documents: usize) {
    for p in pages.iter_mut() {
        if let Some(f) = p
            .path
            .strip_prefix("documents/")
            .and_then(|r| r.strip_suffix("/card.md"))
            .and_then(|id| found.get(id))
        {
            p.body.push_str("\n## Read in depth\n\n");
            for s in &f.summary {
                p.body.push_str(&format!("> {s}\n\n"));
            }
            if !f.links.is_empty() {
                p.body
                    .push_str("What it states, as the graph holds it:\n\n");
                for l in f.links.iter().take(FOUND_MOST) {
                    p.body.push_str(&format!("- {l}\n"));
                }
            }
            continue;
        }
        let lines: Vec<&String> = if p.path.starts_with("entities/") {
            let name = p.title.to_lowercase();
            found
                .values()
                .flat_map(|f| &f.links)
                .filter(|l| l.to_lowercase().contains(&name))
                .collect()
        } else if p.path.starts_with("themes/") {
            found
                .iter()
                .filter(|(id, _)| p.body.contains(&card_path(id)))
                .flat_map(|(_, f)| f.links.iter().take(3))
                .collect()
        } else {
            Vec::new()
        };
        let mut lines = lines;
        lines.sort();
        lines.dedup();
        if !lines.is_empty() {
            p.body.push_str("\n## Found in depth\n\n");
            for l in lines.into_iter().take(FOUND_MOST) {
                p.body.push_str(&format!("- {l}\n"));
            }
        }
        if p.path == OVERVIEW && !found.is_empty() {
            p.body.push_str(&format!(
                "\n{} of the {documents} documents are read in depth so far, by the questions asked.\n",
                found.len()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_extract::card::{Source, cards};

    #[test]
    fn the_living_wiki_is_written_by_code_from_the_documents_own_words() {
        let texts = [
            (
                "minutes.md",
                "# Steering Group minutes, 24 February 2026\n\nTom Reyes to reorder the display cases from Northwood Glass by 3 March.\nThe fit-out handover moved to 12 March because the furnace failed.\n",
            ),
            (
                "cases.eml",
                "From: Tom Reyes <t@example.org>\nTo: Helen Price <h@example.org>\nSubject: Display cases\nDate: 26 February 2026\n\nThe display cases from Northwood Glass are late: the furnace failure stopped them on 20 February.\n",
            ),
        ];
        let made = cards(
            &texts
                .iter()
                .map(|(p, t)| Source { path: p, text: t })
                .collect::<Vec<_>>(),
        );
        let labels = Labels {
            decisions: 0.9,
            actions: 0.8,
            ..Labels::default()
        };
        let docs = [
            Doc {
                id: "d1",
                card: &made[0],
                labels: Some(&labels),
            },
            Doc {
                id: "d2",
                card: &made[1],
                labels: None,
            },
        ];
        let topics = [Topic {
            name: "display cases".into(),
            phrases: vec!["display cases".into()],
            members: vec![0, 1],
        }];
        let p = pages(&docs, &topics);
        let page = |path: &str| {
            p.iter()
                .find(|w| w.path == path)
                .unwrap_or_else(|| panic!("{path}"))
        };
        let card = page("documents/d1/card.md");
        assert!(
            card.body.contains("[minutes.md](../../../minutes.md)"),
            "{}",
            card.body
        );
        assert!(
            card.body
                .contains("Holds, System One says: decisions, actions")
        );
        assert!(
            card.body
                .contains("[display cases](../../themes/display-cases.md)")
        );
        // Tom Reyes is named in both, so has a page, linked from the card.
        assert!(
            card.body
                .contains("[Tom Reyes](../../entities/tom-reyes.md)"),
            "{}",
            card.body
        );
        let tom = page("entities/tom-reyes.md");
        assert!(tom.body.contains("Named in 2 documents"));
        assert!(tom.body.contains("(sent it)"));
        // Helen Price is on an email's header only: a page of her own.
        page("entities/helen-price.md");
        let timeline = page(TIMELINE);
        let feb20 = timeline.body.find("20 February").unwrap();
        let mar12 = timeline.body.find("12 March").unwrap();
        assert!(feb20 < mar12, "{}", timeline.body);
        let overview = page(OVERVIEW);
        assert!(
            overview.body.contains("2 documents: 1 email, 1 minutes"),
            "{}",
            overview.body
        );
        assert!(
            overview
                .body
                .contains("## Where the decisions are, System One says")
        );
        // Every quoted line is a document's own words.
        for w in &p {
            for line in w.body.lines().filter_map(|l| l.trim().strip_prefix("> ")) {
                let line = line.trim_end_matches('…');
                assert!(texts.iter().any(|(_, t)| t.contains(line)), "{line}");
            }
        }
    }

    #[test]
    fn what_was_found_in_depth_is_written_back_to_the_card_the_people_and_the_topic() {
        let w = |path: &str, title: &str, body: &str| Written {
            path: path.into(),
            title: title.into(),
            description: String::new(),
            body: body.into(),
        };
        let mut pages = vec![
            w("documents/d1/card.md", "Minutes", "# Minutes\n"),
            w("entities/tom-reyes.md", "Tom Reyes", "# Tom Reyes\n"),
            w("entities/ana-diaz.md", "Ana Diaz", "# Ana Diaz\n"),
            w(
                "themes/cases.md",
                "cases",
                "[Minutes](../documents/d1/card.md)\n",
            ),
            w(OVERVIEW, "The folder at a glance", "# The folder\n"),
        ];
        let found = BTreeMap::from([(
            "d1".to_string(),
            Found {
                summary: vec!["The cases were reordered.".into()],
                links: vec!["Tom Reyes · decided · reorder the cases".into()],
            },
        )]);
        write_back(&mut pages, &found, 4);
        assert!(
            pages[0]
                .body
                .contains("## Read in depth\n\n> The cases were reordered.")
        );
        assert!(
            pages[0]
                .body
                .contains("- Tom Reyes · decided · reorder the cases")
        );
        assert!(
            pages[1]
                .body
                .contains("## Found in depth\n\n- Tom Reyes · decided")
        );
        assert!(
            !pages[2].body.contains("Found in depth"),
            "Ana Diaz is in no link"
        );
        assert!(pages[3].body.contains("## Found in depth"));
        assert!(
            pages[4]
                .body
                .contains("1 of the 4 documents are read in depth so far")
        );
    }

    #[test]
    fn a_date_is_placed_in_time_with_its_documents_year() {
        assert_eq!(when("24 February", Some(2026)), Some((2026, 2, 24)));
        assert_eq!(when("2026-03-12", None), Some((2026, 3, 12)));
        assert_eq!(when("March 2025", None), Some((2025, 3, 0)));
        assert_eq!(when("soon", None), None);
        assert_eq!(slug("Northwood Glass Ltd."), "northwood-glass-ltd");
    }
}
