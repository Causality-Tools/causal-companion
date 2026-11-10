//! Charts as SVG (S091): every number is drawn under its anchor, a number without one is refused, the
//! file parses as XML, ticks fall on round numbers and are labelled as them, a number below 1 keeps its
//! figures, labels are escaped and a pie's slices make the whole.

use std::collections::BTreeMap;

use cc_office::{
    Anchor, CHART_WIDTH, ChartKind, ChartPoint, ChartSeries, ChartSpec, EvidenceRef, OfficeError,
    render_chart_svg,
};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

fn anchor(id: &str) -> Anchor {
    Anchor {
        id: id.into(),
        evidence: vec![EvidenceRef {
            doc: "figures.xlsx".into(),
            start: 10,
            end: 40,
            snippet_hash: format!("hash-of-{id}"),
        }],
    }
}

fn point(label: &str, value: f64, id: &str) -> ChartPoint {
    ChartPoint {
        label: label.into(),
        value,
        approximate: false,
        low: None,
        high: None,
        anchor: Some(anchor(id)),
    }
}

fn series(label: &str, points: Vec<ChartPoint>) -> ChartSeries {
    ChartSeries {
        label: label.into(),
        points,
    }
}

fn chart(kind: ChartKind, series: Vec<ChartSeries>) -> ChartSpec {
    ChartSpec {
        kind,
        title: Some("Units by region".into()),
        x_label: None,
        y_label: None,
        unit: None,
        series,
    }
}

fn regions() -> ChartSpec {
    chart(
        ChartKind::Bar,
        vec![series(
            "Units",
            vec![
                point("North", 87.0, "n1"),
                point("South", 42.0, "n2"),
                point("East", 1234.5, "n3"),
            ],
        )],
    )
}

/// One element of a drawn chart: its name, its attributes, its own text, and the anchor it sits under
/// (its own, or its nearest ancestor's).
#[derive(Debug, Clone)]
struct El {
    name: String,
    attrs: BTreeMap<String, String>,
    text: String,
    under: Option<String>,
    /// The index of its parent in the list.
    parent: Option<usize>,
}

/// Parses the SVG, failing the test if it is not well-formed XML, and lists its elements in order.
fn elements(svg: &str) -> Vec<El> {
    fn open(e: &BytesStart<'_>, els: &[El], stack: &[usize]) -> El {
        let attrs: BTreeMap<String, String> = e
            .attributes()
            .map(|a| {
                let a = a.expect("an attribute");
                (
                    a.key.into_inner().to_string(),
                    a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .expect("a value")
                        .into_owned(),
                )
            })
            .collect();
        let parent = stack.last().copied();
        let under = attrs
            .get("data-cc-anchor")
            .cloned()
            .or_else(|| parent.and_then(|p| els[p].under.clone()));
        El {
            name: e.name().into_inner().to_string(),
            attrs,
            text: String::new(),
            under,
            parent,
        }
    }
    let mut r = Reader::from_str(svg);
    let (mut els, mut stack): (Vec<El>, Vec<usize>) = (Vec::new(), Vec::new());
    loop {
        match r.read_event().expect("the chart is well-formed XML") {
            Event::Start(e) => {
                let el = open(&e, &els, &stack);
                stack.push(els.len());
                els.push(el);
            }
            Event::Empty(e) => {
                let el = open(&e, &els, &stack);
                els.push(el);
            }
            Event::End(_) => {
                stack.pop().expect("an end tag closes an open element");
            }
            Event::Text(t) => {
                let at = *stack.last().expect("text sits in an element");
                els[at].text.push_str(&t.xml10_content());
            }
            Event::GeneralRef(g) => {
                let at = *stack.last().expect("a reference sits in an element");
                let name = g.into_inner();
                els[at].text.push_str(
                    quick_xml::escape::resolve_predefined_entity(&name).expect("a known entity"),
                );
            }
            Event::Eof => break,
            _ => {}
        }
    }
    assert!(stack.is_empty(), "every element is closed");
    assert_eq!(els[0].name, "svg");
    assert_eq!(
        els[0].attrs.get("xmlns").map(String::as_str),
        Some("http://www.w3.org/2000/svg")
    );
    els
}

fn draw(spec: &ChartSpec) -> Vec<El> {
    elements(
        &render_chart_svg(spec, None)
            .expect("the chart is drawn")
            .svg,
    )
}

/// The chart's points: each group marked as one, in order.
fn point_groups(els: &[El]) -> Vec<&El> {
    els.iter()
        .filter(|e| e.attrs.get("class").map(String::as_str) == Some("cc-point"))
        .collect()
}

/// The `<title>` of the mark under each anchor.
fn titles(els: &[El]) -> BTreeMap<String, String> {
    els.iter()
        .filter(|e| e.name == "title")
        .map(|e| {
            (
                e.under.clone().expect("a title sits under an anchor"),
                e.text.clone(),
            )
        })
        .collect()
}

fn texts_of_class<'a>(els: &'a [El], class: &str) -> Vec<&'a El> {
    els.iter()
        .filter(|e| e.name == "text" && e.attrs.get("class").map(String::as_str) == Some(class))
        .collect()
}

#[test]
fn every_number_of_a_bar_chart_is_drawn_once_under_its_anchor() {
    let spec = regions();
    let drawn = render_chart_svg(&spec, None).expect("drawn");
    assert_eq!(drawn.width, CHART_WIDTH);
    let els = elements(&drawn.svg);
    assert_eq!(
        els[0].attrs["viewBox"],
        format!("0 0 {} {}", drawn.width, drawn.height)
    );

    // One group per point, in reading order, each with a bar and a title giving the number in full.
    let groups = point_groups(&els);
    let ids: Vec<&str> = groups
        .iter()
        .map(|g| g.attrs["data-cc-anchor"].as_str())
        .collect();
    assert_eq!(ids, ["n1", "n2", "n3"]);
    assert_eq!(
        spec.anchors().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ids
    );
    let titles = titles(&els);
    assert_eq!(titles["n1"], "Units · North: 87");
    assert_eq!(titles["n2"], "Units · South: 42");
    assert_eq!(titles["n3"], "Units · East: 1234.5");
    let bars: Vec<&El> = els.iter().filter(|e| e.name == "rect").collect();
    assert_eq!(bars.len(), 3);
    assert!(bars.iter().all(|b| b.under.is_some()));

    // The number written on each bar sits under the same anchor, shortened where it is long.
    let values: Vec<(&str, &str)> = texts_of_class(&els, "cc-value")
        .iter()
        .map(|t| {
            (
                t.under.as_deref().expect("under an anchor"),
                t.text.as_str(),
            )
        })
        .collect();
    assert_eq!(values, [("n1", "87"), ("n2", "42"), ("n3", "1.2k")]);

    // Nothing else in the drawing that names a point's number is outside an anchor: the only numbers
    // outside are the scale's ticks.
    for e in els.iter().filter(|e| e.name == "text" && e.under.is_none()) {
        let is_tick = e.attrs.get("class").map(String::as_str) == Some("cc-tick");
        assert!(
            is_tick || !e.text.chars().any(|c| c.is_ascii_digit()),
            "a number outside an anchor: {e:?}"
        );
    }
}

#[test]
fn a_number_without_an_anchor_is_refused_and_nothing_is_drawn() {
    let mut spec = regions();
    spec.series[0].points[1].anchor = None;
    let refused = OfficeError::ChartNumberUnanchored {
        series: "Units".into(),
        point: "South".into(),
    };
    assert_eq!(spec.validate(), Err(refused.clone()));
    assert_eq!(render_chart_svg(&spec, None), Err(refused));

    // A chart written as JSON with no anchor on a number reads, and is refused the same way.
    let json = r#"{"kind":"line","series":[{"label":"Units","points":[
        {"label":"Q1","value":3},{"label":"Q2","value":5}]}]}"#;
    let spec: ChartSpec = serde_json::from_str(json).expect("the chart reads");
    assert_eq!(spec.kind, ChartKind::Line);
    assert_eq!(
        render_chart_svg(&spec, None),
        Err(OfficeError::ChartNumberUnanchored {
            series: "Units".into(),
            point: "Q1".into(),
        })
    );
}

#[test]
fn an_anchor_a_citation_map_could_not_hold_is_refused() {
    let bad = |change: fn(&mut ChartSpec)| {
        let mut spec = regions();
        change(&mut spec);
        render_chart_svg(&spec, None)
    };
    // The refusal is a chart's own, naming the number: no document was being written.
    let id_of = |r: Result<_, OfficeError>| match r {
        Err(OfficeError::ChartAnchorMalformed { series, point, id }) => {
            assert_eq!(series, "Units");
            assert!(["North", "East"].contains(&point.as_str()), "{point}");
            id
        }
        other => panic!("expected a chart's malformed anchor, got {other:?}"),
    };
    // Two numbers under one anchor could not be told apart: the second is the one named.
    assert_eq!(
        bad(|s| s.series[0].points[2].anchor = Some(anchor("n1"))),
        Err(OfficeError::ChartAnchorMalformed {
            series: "Units".into(),
            point: "East".into(),
            id: "n1".into(),
        })
    );
    assert_eq!(
        id_of(bad(|s| s.series[0].points[0].anchor = Some(anchor(" ")))),
        " "
    );
    assert_eq!(
        id_of(bad(|s| s.series[0].points[0].anchor = Some(anchor("a\nb")))),
        "a\nb"
    );
    assert_eq!(
        id_of(bad(|s| {
            s.series[0].points[0]
                .anchor
                .as_mut()
                .expect("an anchor")
                .evidence
                .clear();
        })),
        "n1"
    );
    assert_eq!(
        id_of(bad(|s| {
            let a = s.series[0].points[0].anchor.as_mut().expect("an anchor");
            a.evidence[0].end = 5;
        })),
        "n1"
    );
}

#[test]
fn a_chart_that_cannot_be_drawn_is_refused_with_its_reason() {
    let reason = |spec: &ChartSpec| match render_chart_svg(spec, None) {
        Err(OfficeError::BadChart { reason }) => reason,
        other => panic!("expected a refused chart, got {other:?}"),
    };
    let mut spec = regions();
    spec.series.clear();
    assert_eq!(reason(&spec), "it has a series with no numbers");
    let mut spec = regions();
    spec.series.push(series("Empty", vec![]));
    assert_eq!(reason(&spec), "it has a series with no numbers");

    let mut spec = regions();
    spec.series[0].points[0].value = f64::NAN;
    assert_eq!(reason(&spec), "one of its numbers is not a number");
    let mut spec = regions();
    spec.series[0].points[0].high = Some(f64::INFINITY);
    assert_eq!(reason(&spec), "one of its numbers is not a number");

    // Numbers each finite but too far apart for a scale that is: no coordinate could be worked out.
    let mut spec = regions();
    spec.series[0].points[0].value = 1e308;
    spec.series[0].points[1].value = -1e308;
    assert_eq!(
        reason(&spec),
        "its numbers are too large to be drawn together"
    );
    let mut spec = regions();
    spec.kind = ChartKind::Pie;
    spec.series[0].points[0].value = 1e308;
    spec.series[0].points[1].value = 1e308;
    assert_eq!(
        reason(&spec),
        "its numbers are too large to be drawn together"
    );
    // The largest numbers that do share a scale are drawn, with no coordinate that is not a number.
    let mut spec = regions();
    spec.series[0].points[0].value = 8e307;
    spec.series[0].points[1].value = -8e307;
    let svg = render_chart_svg(&spec, None).expect("drawn").svg;
    assert!(!svg.contains("NaN") && !svg.contains("inf"), "{svg}");

    // Half a range, or one the wrong way round, would be a number not drawn or drawn wrongly.
    let mut spec = regions();
    spec.series[0].points[0].low = Some(80.0);
    assert_eq!(
        reason(&spec),
        "a range in it does not have both its ends in order"
    );
    spec.series[0].points[0].high = Some(70.0);
    assert_eq!(
        reason(&spec),
        "a range in it does not have both its ends in order"
    );

    // A second series whose points are not the first's would be drawn under the wrong labels.
    let mut spec = regions();
    spec.series.push(series(
        "Returns",
        vec![
            point("North", 1.0, "r1"),
            point("West", 2.0, "r2"),
            point("East", 3.0, "r3"),
        ],
    ));
    assert_eq!(reason(&spec), "its series do not list the same points");
    spec.series[1].points.pop();
    assert_eq!(reason(&spec), "its series do not list the same points");

    let mut spec = regions();
    spec.kind = ChartKind::Pie;
    spec.series.push(series(
        "Returns",
        vec![
            point("North", 1.0, "r1"),
            point("South", 2.0, "r2"),
            point("East", 3.0, "r3"),
        ],
    ));
    assert_eq!(reason(&spec), "a pie shows one series");
    let mut spec = regions();
    spec.kind = ChartKind::Pie;
    spec.series[0].points[0].value = -1.0;
    assert_eq!(
        reason(&spec),
        "a pie shows shares of a whole, and its numbers are below zero or all zero"
    );
    for pt in &mut spec.series[0].points {
        pt.value = 0.0;
    }
    assert_eq!(
        reason(&spec),
        "a pie shows shares of a whole, and its numbers are below zero or all zero"
    );
    // A slice has nowhere to show a range, and a range is never dropped silently.
    let mut spec = regions();
    spec.kind = ChartKind::Pie;
    spec.series[0].points[0].low = Some(80.0);
    spec.series[0].points[0].high = Some(90.0);
    assert_eq!(
        reason(&spec),
        "a pie cannot show a number's range, which bars can"
    );
}

#[test]
fn the_scale_is_marked_at_round_numbers_and_its_ticks_are_not_claims() {
    let mut spec = regions();
    spec.series[0].points[2].value = 61.0;
    let els = draw(&spec);
    let ticks = texts_of_class(&els, "cc-tick");
    let labels: Vec<&str> = ticks.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(labels, ["0", "20", "40", "60", "80"]);
    assert!(ticks.iter().all(|t| t.under.is_none()));

    // Below zero the scale runs both ways from zero, and thousands are shortened.
    spec.series[0].points[0].value = -3000.0;
    spec.series[0].points[1].value = 6000.0;
    let els = draw(&spec);
    let labels: Vec<String> = texts_of_class(&els, "cc-tick")
        .iter()
        .map(|t| t.text.clone())
        .collect();
    assert_eq!(labels, ["-2.0k", "0", "2.0k", "4.0k", "6.0k"]);
}

#[test]
fn numbers_below_one_are_written_with_their_figures_on_the_scale_and_on_their_marks() {
    // Rates written as fractions: no bar reads 0.0 and no two ticks read alike.
    let rates = |kind: ChartKind| {
        chart(
            kind,
            vec![series(
                "Rate",
                vec![
                    point("North", 0.034, "n1"),
                    point("South", -0.04, "n2"),
                    point("East", 0.5, "n3"),
                ],
            )],
        )
    };
    let read = |els: &[El], class: &str| -> Vec<String> {
        texts_of_class(els, class)
            .iter()
            .map(|t| t.text.clone())
            .collect()
    };
    let els = draw(&rates(ChartKind::Bar));
    assert_eq!(read(&els, "cc-value"), ["0.034", "-0.04", "0.5"]);
    assert_eq!(read(&els, "cc-tick"), ["0", "0.2", "0.4"]);
    let titles = titles(&els);
    assert_eq!(titles["n1"], "Rate · North: 0.034");
    assert_eq!(titles["n2"], "Rate · South: -0.04");

    // A line's end, and bars lying down, write a number the same way.
    let els = draw(&rates(ChartKind::Line));
    assert_eq!(read(&els, "cc-value"), ["0.5"]);
    let mut spec = rates(ChartKind::Bar);
    spec.series[0].points[0].label = "Northern uplands and coast".into();
    let els = draw(&spec);
    assert_eq!(read(&els, "cc-value"), ["0.034", "-0.04", "0.5"]);
    assert_eq!(read(&els, "cc-tick"), ["0", "0.2", "0.4"]);

    // A scale that tops out at 1, at a tenth and below: evenly spaced lines, each labelled as it is.
    let scale = |top: f64| {
        let mut spec = rates(ChartKind::Bar);
        spec.series[0].points[0].value = top;
        spec.series[0].points[1].value = top / 2.0;
        spec.series[0].points[2].value = top / 4.0;
        read(&draw(&spec), "cc-tick")
    };
    assert_eq!(scale(1.0), ["0", "0.25", "0.5", "0.75", "1"]);
    assert_eq!(scale(0.1), ["0", "0.025", "0.05", "0.075", "0.1"]);
    assert_eq!(scale(0.08), ["0", "0.02", "0.04", "0.06", "0.08"]);

    // A number that rounds up to the next unit is written in it.
    let mut spec = regions();
    spec.series[0].points[0].value = 999.95;
    spec.series[0].points[2].value = 999_999.0;
    let els = draw(&spec);
    assert_eq!(read(&els, "cc-value"), ["1.0k", "42", "1.0M"]);
}

#[test]
fn a_number_below_zero_is_written_clear_of_the_labels_beside_the_axis() {
    let num = |e: &El, key: &str| e.attrs[key].parse::<f64>().expect("a number");
    let bar_and_label = |els: &[El], id: &str| {
        let of = |name: &str| {
            els.iter()
                .find(|e| e.name == name && e.under.as_deref() == Some(id))
                .cloned()
                .expect("drawn")
        };
        (of("rect"), of("text"))
    };
    // Upright: the bar hangs from the zero line and its number sits above that line, not under the
    // bar where the points' labels are.
    let mut spec = regions();
    spec.series[0].points[1].value = -42.0;
    let els = draw(&spec);
    let (bar, label) = bar_and_label(&els, "n2");
    assert_eq!(label.text, "-42");
    assert!(num(&label, "y") < num(&bar, "y"));
    assert_eq!(titles(&els)["n2"], "Units · South: -42");

    // Lying down: the bar runs left from the zero line and its number sits right of that line.
    spec.series[0].points[0].label = "Northern uplands and coast".into();
    let els = draw(&spec);
    let (bar, label) = bar_and_label(&els, "n2");
    assert_eq!(label.text, "-42");
    assert!(num(&label, "x") > num(&bar, "x") + num(&bar, "width"));

    // The caption naming the measure is on a line above the plot: the tallest bar's number is below it.
    let mut spec = regions();
    spec.y_label = Some("Units".into());
    let els = draw(&spec);
    let caption = els.iter().find(|e| e.text == "Units").expect("the caption");
    let (_, tallest) = bar_and_label(&els, "n3");
    assert!(num(&tallest, "y") - 10.0 > num(caption, "y"));
}

#[test]
fn labels_are_escaped_and_read_back_as_written() {
    let mut spec = regions();
    spec.title = Some("Units <sold> & \"returned\"".into());
    spec.y_label = Some("Units & more".into());
    spec.unit = Some("<thousands>".into());
    spec.x_label = Some("Region's \"name\"".into());
    spec.series[0].label = "A&B".into();
    spec.series[0].points[0].label = "N<o>rth".into();
    // A character XML cannot carry is dropped, not written.
    spec.series[0].points[1].label = "South\u{1}".into();
    spec.series[0].points[2].anchor = Some(anchor("n\"3&<"));
    let svg = render_chart_svg(&spec, None).expect("drawn").svg;
    assert!(!svg.contains("<sold>") && !svg.contains("N<o>rth") && !svg.contains('\u{1}'));
    let els = elements(&svg);
    let texts: Vec<&str> = els
        .iter()
        .filter(|e| e.name == "text")
        .map(|e| e.text.as_str())
        .collect();
    for written in [
        "Units <sold> & \"returned\"",
        "Units & more, <thousands>",
        "Region's \"name\"",
        "N<o>rth",
        "South",
    ] {
        assert!(texts.contains(&written), "{written} is not in {texts:?}");
    }
    let titles = titles(&els);
    assert_eq!(titles["n1"], "A&B · N<o>rth: 87");
    assert_eq!(titles["n\"3&<"], "A&B · East: 1234.5");
}

#[test]
fn a_bar_chart_of_many_or_long_labelled_points_lies_down_each_label_on_a_row_of_its_own() {
    let labels = [
        "Northern uplands and coast",
        "South",
        "East",
        "West",
        "Centre",
        "Islands",
        "Border",
        "Capital",
    ];
    let points = labels
        .iter()
        .enumerate()
        .map(|(i, l)| point(l, 10.0 * (i as f64 + 1.0), &format!("p{i}")))
        .collect();
    let spec = chart(ChartKind::Bar, vec![series("Units", points)]);
    let els = draw(&spec);
    let groups = point_groups(&els);
    assert_eq!(groups.len(), 8);
    let texts: Vec<&str> = els
        .iter()
        .filter(|e| e.name == "text")
        .map(|e| e.text.as_str())
        .collect();
    // Up to 26 characters a label is whole.
    for l in labels {
        assert!(texts.contains(&l), "{l} is cut or missing in {texts:?}");
    }
    // Lying down, a bar's length is its width, and the longest bar is the largest number's.
    let width = |i: usize| -> f64 {
        let at = els
            .iter()
            .position(|e| e.name == "rect" && e.under.as_deref() == Some(&format!("p{i}")))
            .expect("a bar");
        els[at].attrs["width"].parse().expect("a width")
    };
    assert!(width(7) > width(0) * 7.9 && width(7) < width(0) * 8.1);
    let values: Vec<&str> = texts_of_class(&els, "cc-value")
        .iter()
        .map(|t| t.text.as_str())
        .collect();
    assert_eq!(values, ["10", "20", "30", "40", "50", "60", "70", "80"]);

    // A longer one is cut to 26 with an ellipsis beside its bar, and its mark's title gives it whole.
    let mut spec = spec;
    spec.series[0].points[0].label = "Northern uplands and the coast".into();
    let els = draw(&spec);
    let texts: Vec<&str> = els
        .iter()
        .filter(|e| e.name == "text")
        .map(|e| e.text.as_str())
        .collect();
    assert!(texts.contains(&"Northern uplands and the …"), "{texts:?}");
    assert!(!texts.contains(&"Northern uplands and the coast"));
    assert_eq!(
        titles(&els)["p0"],
        "Units · Northern uplands and the coast: 10"
    );
}

/// A coordinate of the first such element under an anchor, by the attribute named.
fn at(els: &[El], id: &str, pick: impl Fn(&El) -> bool, key: &str) -> f64 {
    els.iter()
        .find(|e| e.under.as_deref() == Some(id) && pick(e))
        .unwrap_or_else(|| panic!("nothing such under {id}"))
        .attrs[key]
        .parse()
        .expect("a number")
}

fn is_approx(e: &El) -> bool {
    e.attrs.get("class").map(String::as_str) == Some("cc-approx")
}

#[test]
fn an_approximate_number_and_a_range_sit_clear_of_their_mark_and_of_each_other() {
    // A line that ends on a number with a range: the whisker is drawn and the number is not written
    // on it (its title states it); its ≈ sits above the whisker's top.
    let mut q2 = point("Q2", 5.0, "q2");
    q2.approximate = true;
    q2.low = Some(4.0);
    q2.high = Some(7.5);
    let spec = chart(
        ChartKind::Line,
        vec![series("Units", vec![point("Q1", 3.0, "q1"), q2.clone()])],
    );
    let els = draw(&spec);
    assert!(texts_of_class(&els, "cc-value").is_empty());
    assert_eq!(titles(&els)["q2"], "Units · Q2: ≈ 5 (range 4–7.5)");
    let whisker_top = els
        .iter()
        .filter(|e| e.name == "line" && e.under.as_deref() == Some("q2"))
        .map(|e| e.attrs["y1"].parse::<f64>().expect("a y"))
        .fold(f64::MAX, f64::min);
    assert!(at(&els, "q2", is_approx, "y") < whisker_top);

    // The same on an upright bar.
    let spec = chart(
        ChartKind::Bar,
        vec![series("Units", vec![point("Q1", 3.0, "q1"), q2.clone()])],
    );
    let els = draw(&spec);
    let whisker_top = els
        .iter()
        .filter(|e| e.name == "line" && e.under.as_deref() == Some("q2"))
        .map(|e| e.attrs["y1"].parse::<f64>().expect("a y"))
        .fold(f64::MAX, f64::min);
    assert!(at(&els, "q2", is_approx, "y") < whisker_top);

    // A hedged bar below zero that carries no number (two series side by side): its ≈ is above the
    // zero line the bar hangs from, not inside the bar.
    let mut loss = point("South", -4.0, "r2");
    loss.approximate = true;
    let spec = chart(
        ChartKind::Bar,
        vec![
            series(
                "Units",
                vec![point("North", 8.0, "u1"), point("South", 4.0, "u2")],
            ),
            series("Change", vec![point("North", 1.0, "r1"), loss]),
        ],
    );
    let els = draw(&spec);
    let bar_top = at(&els, "r2", |e| e.name == "rect", "y");
    assert!(at(&els, "r2", is_approx, "y") < bar_top);

    // Lying down, the ≈ of a number with a range is past the whisker's far end.
    let mut spec = chart(
        ChartKind::Bar,
        vec![series(
            "Units",
            vec![point("Northern uplands and coast", 3.0, "q1"), q2],
        )],
    );
    spec.series[0].points[1].high = Some(9.0);
    let els = draw(&spec);
    let whisker_end = els
        .iter()
        .filter(|e| e.name == "line" && e.under.as_deref() == Some("q2"))
        .map(|e| e.attrs["x2"].parse::<f64>().expect("an x"))
        .fold(f64::MIN, f64::max);
    assert!(at(&els, "q2", is_approx, "x") > whisker_end);
}

#[test]
fn a_line_runs_through_every_number_and_a_hedged_number_and_a_range_are_drawn_as_such() {
    let mut q3 = point("Q3", 9.0, "q3");
    q3.approximate = true;
    let mut q2 = point("Q2", 5.0, "q2");
    q2.low = Some(4.0);
    q2.high = Some(7.5);
    let spec = chart(
        ChartKind::Line,
        vec![series("Units", vec![point("Q1", 3.0, "q1"), q2, q3])],
    );
    let els = draw(&spec);
    let line = els.iter().find(|e| e.name == "polyline").expect("a line");
    let on_line: Vec<&str> = line.attrs["points"].split(' ').collect();
    let dots: Vec<String> = els
        .iter()
        .filter(|e| e.name == "circle")
        .map(|e| format!("{},{}", e.attrs["cx"], e.attrs["cy"]))
        .collect();
    assert_eq!(on_line, dots);
    assert_eq!(dots.len(), 3);

    let titles = titles(&els);
    assert_eq!(titles["q1"], "Units · Q1: 3");
    assert_eq!(titles["q2"], "Units · Q2: 5 (range 4–7.5)");
    assert_eq!(titles["q3"], "Units · Q3: ≈ 9");
    // The range is a whisker of three strokes under the point's anchor; the line's end carries its
    // number, hedged as its evidence is.
    let whisker = els
        .iter()
        .filter(|e| e.name == "line" && e.under.as_deref() == Some("q2"))
        .count();
    assert_eq!(whisker, 3);
    let values: Vec<(&str, &str)> = texts_of_class(&els, "cc-value")
        .iter()
        .map(|t| {
            (
                t.under.as_deref().expect("under an anchor"),
                t.text.as_str(),
            )
        })
        .collect();
    assert_eq!(values, [("q3", "≈ 9")]);
    // The whisker's top is on the scale: 7.5 of 9 is inside the plot, above the point's dot.
    let top = els
        .iter()
        .filter(|e| e.name == "line" && e.under.as_deref() == Some("q2"))
        .map(|e| e.attrs["y1"].parse::<f64>().expect("a y"))
        .fold(f64::MAX, f64::min);
    let dot: f64 = dots[1]
        .split(',')
        .nth(1)
        .expect("a y")
        .parse()
        .expect("a y");
    assert!(top < dot);
}

#[test]
fn several_series_are_named_in_a_legend_that_states_no_number() {
    let spec = chart(
        ChartKind::Bar,
        vec![
            series(
                "Units",
                vec![point("North", 8.0, "u1"), point("South", 4.0, "u2")],
            ),
            series(
                "Returns",
                vec![point("North", 1.0, "r1"), point("South", 2.0, "r2")],
            ),
        ],
    );
    let els = draw(&spec);
    assert_eq!(point_groups(&els).len(), 4);
    let legend: Vec<&El> = els
        .iter()
        .filter(|e| e.attrs.get("class").map(String::as_str) == Some("cc-legend"))
        .collect();
    assert_eq!(legend.len(), 2);
    assert!(legend.iter().all(|l| l.under.is_none()));
    let titles = titles(&els);
    assert_eq!(titles["r2"], "Returns · South: 2");
    // Side by side, no bar carries its number: the titles do.
    assert!(texts_of_class(&els, "cc-value").is_empty());
}

/// The points a slice's path names: where it starts on the rim and where it ends.
fn rim(d: &str) -> ((f64, f64), (f64, f64)) {
    let pair = |s: &str| {
        let (x, y) = s.split_once(',').expect("a pair");
        (x.parse::<f64>().expect("x"), y.parse::<f64>().expect("y"))
    };
    let parts: Vec<&str> = d.split(' ').collect();
    // "M cx,cy" "L x1,y1" "A r,r" "0" large "1" "x2,y2" "Z"
    assert_eq!(parts.len(), 8, "{d}");
    (pair(&parts[1][1..]), pair(parts[6]))
}

#[test]
fn a_pies_slices_make_the_whole_and_each_share_is_under_its_anchor() {
    let spec = chart(
        ChartKind::Pie,
        vec![series(
            "Units",
            vec![
                point("North", 1.0, "a"),
                point("South", 1.0, "b"),
                point("East", 2.0, "c"),
            ],
        )],
    );
    let els = draw(&spec);
    let slices: Vec<&El> = els.iter().filter(|e| e.name == "path").collect();
    assert_eq!(slices.len(), 3);
    let rims: Vec<_> = slices.iter().map(|s| rim(&s.attrs["d"])).collect();
    // Each slice starts where the last ended, and the last ends where the first began.
    assert_eq!(rims[0].1, rims[1].0);
    assert_eq!(rims[1].1, rims[2].0);
    assert_eq!(rims[2].1, rims[0].0);
    // A quarter, a quarter, a half: the half's arc is not the large one (it is exactly half).
    let top = rims[0].0;
    assert_eq!(rims[0].1, (top.0 + 100.0, top.1 + 100.0));
    assert_eq!(rims[1].1, (top.0, top.1 + 200.0));

    let titles = titles(&els);
    assert_eq!(titles["a"], "North: 1 (25%)");
    assert_eq!(titles["c"], "East: 2 (50%)");
    // The legend states each share, so each entry is under that number's anchor.
    let legend: Vec<(&str, String)> = els
        .iter()
        .filter(|e| e.attrs.get("class").map(String::as_str) == Some("cc-legend"))
        .map(|g| {
            let at = els
                .iter()
                .position(|e| std::ptr::eq(e, g))
                .expect("in the list");
            let words = els
                .iter()
                .find(|e| e.name == "text" && e.parent == Some(at))
                .expect("its words");
            (g.attrs["data-cc-anchor"].as_str(), words.text.clone())
        })
        .collect();
    assert_eq!(
        legend,
        [
            ("a", "North — 25%".to_string()),
            ("b", "South — 25%".to_string()),
            ("c", "East — 50%".to_string()),
        ]
    );
    // One mark per point all the same.
    assert_eq!(point_groups(&els).len(), 3);
}

#[test]
fn a_pie_with_a_hedged_number_marks_it_and_every_share_as_hedged() {
    // One number its evidence hedges makes the whole a hedged sum, so every share of it is hedged.
    let mut north = point("North", 7.0, "a");
    north.approximate = true;
    let spec = chart(
        ChartKind::Pie,
        vec![series("Units", vec![north, point("South", 5.0, "b")])],
    );
    let els = draw(&spec);
    let titles = titles(&els);
    assert_eq!(titles["a"], "North: ≈ 7 (≈ 58%)");
    assert_eq!(titles["b"], "South: 5 (≈ 42%)");
    let legend: Vec<&str> = els
        .iter()
        .filter(|e| e.name == "text" && e.text.contains('%'))
        .map(|e| e.text.as_str())
        .collect();
    assert_eq!(legend, ["North — ≈ 58%", "South — ≈ 42%"]);
}

#[test]
fn one_slice_that_is_the_whole_pie_is_drawn_as_a_circle() {
    let spec = chart(
        ChartKind::Pie,
        vec![series(
            "Units",
            vec![point("North", 7.0, "a"), point("South", 0.0, "b")],
        )],
    );
    let els = draw(&spec);
    let whole = els.iter().find(|e| e.name == "circle").expect("a circle");
    assert_eq!(whole.under.as_deref(), Some("a"));
    assert_eq!(whole.attrs["r"], "100.0");
    let titles = titles(&els);
    assert_eq!(titles["a"], "North: 7 (100%)");
    // The number that is nothing of the whole is still there, under its anchor.
    assert_eq!(titles["b"], "South: 0 (0%)");
}

#[test]
fn a_chart_is_set_at_the_width_asked_for_and_never_narrower_than_it_can_be_read() {
    let spec = regions();
    let wide = render_chart_svg(&spec, Some(900)).expect("drawn");
    assert_eq!(wide.width, 900);
    let els = elements(&wide.svg);
    assert_eq!(els[0].attrs["width"], "900");
    // The title is centred in the width it was set at.
    let title = els
        .iter()
        .find(|e| e.text == "Units by region")
        .expect("the title");
    assert_eq!(title.attrs["x"], "450.0");

    let narrow = render_chart_svg(&spec, Some(10)).expect("drawn");
    assert_eq!(narrow.width, 240);
    for e in elements(&narrow.svg).iter().filter(|e| e.name == "rect") {
        let width: f64 = e.attrs["width"].parse().expect("a width");
        assert!(width > 0.0, "a bar of no width: {e:?}");
    }
}
