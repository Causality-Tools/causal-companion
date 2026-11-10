//! Charts as SVG, every number with its anchor.
//!
//! A [`ChartSpec`] is what the agent writes: bars to compare, a line for a trend, a pie for shares. Each
//! point's number is a claim, so it carries the [`Anchor`] that ties it to its evidence, and
//! [`render_chart_svg`] draws nothing until every number has one. In the SVG each point is a group
//! marked `data-cc-anchor`, holding its mark, a `<title>` with the number in full, and whatever else is
//! drawn of it (its label, its range); a pie's legend, which states each share, carries the anchors too.
//! The scale's ticks are not claims and carry none. [`ChartSpec::anchors`] lists the anchors for a
//! citation map. A number is shortened beside its mark and on the scale, to two figures at least, so
//! a small one is never written as nothing.
//!
//! A port of causality-tools' chart renderer (`packages/report/src/render.ts`: `renderChartSvg`,
//! `axisBody`, `hBarBody`, `pieBody`, `legendBand`, `niceTicks`, `fmt`). What differs: the anchors; a
//! `<title>` gives the number in full, not shortened, and quotes no evidence; the file stands alone
//! (its own width and height, drawn swatches in the legend); one slice that is the whole pie is a circle;
//! a number below zero is written on the zero line's far side, and the axis caption has its own line,
//! so neither sits on other words; a ≈ sits clear of its mark and its whisker, and a number with a range
//! is not written on the whisker; a number below 1 keeps its figures (the source wrote 0.034 as 0.0)
//! and the unit is chosen for the number as written (never 1000.0k); a pie marks every share ≈ when a
//! number in it is hedged, and is refused a range, which it cannot show.
//!
//! Specified on the Causal Companion wiki: Product/Experience/Outputs.md ("PDF and charts").

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::docx::xml::{attribute_safe, esc, writable};
use crate::{Anchor, OfficeError};

/// The width a chart is drawn at unless another is asked for.
pub const CHART_WIDTH: u32 = 600;
/// The narrowest a chart is drawn: below this the plot has no room left.
const MIN_WIDTH: u32 = 240;
/// The plot band's height in a bar or line chart.
const PLOT_H: f64 = 230.0;
/// The left gutter, for the value axis's tick labels.
const AXIS_L: f64 = 56.0;
const AXIS_R: f64 = 18.0;

const INK: &str = "#15181d";
const MUTED: &str = "#475467";
const FAINT: &str = "#667085";
const BORDER: &str = "#e6e8ec";
const BORDER_STRONG: &str = "#c2c9d2";
const SURFACE: &str = "#ffffff";
/// The series' colours, in a fixed order.
const SERIES: [&str; 8] = [
    "#008a6e", "#4b78e8", "#a8850f", "#b42c20", "#7a4ba8", "#2a9d8f", "#e76f51", "#c2417f",
];

/// What a chart shows: bars compare, a line trends, a pie shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    /// Bars, upright; lying down when the points are many or their labels long.
    Bar,
    Line,
    /// One series, no number below zero.
    Pie,
}

/// A chart the agent writes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartSpec {
    pub kind: ChartKind,
    #[serde(default)]
    pub title: Option<String>,
    /// What the points are, under the axis that lists them.
    #[serde(default)]
    pub x_label: Option<String>,
    /// What the numbers measure, above the value axis.
    #[serde(default)]
    pub y_label: Option<String>,
    /// The numbers' unit, beside `y_label`.
    #[serde(default)]
    pub unit: Option<String>,
    pub series: Vec<ChartSeries>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartSeries {
    pub label: String,
    pub points: Vec<ChartPoint>,
}

/// One number in a chart, with the anchor that ties it to its evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartPoint {
    pub label: String,
    pub value: f64,
    /// The evidence hedges the number ("about", "roughly"): it is drawn with a ≈ beside it.
    #[serde(default)]
    pub approximate: bool,
    /// The evidence states a range: drawn as a whisker from `low` to `high`. Both, or neither.
    #[serde(default)]
    pub low: Option<f64>,
    #[serde(default)]
    pub high: Option<f64>,
    /// The number's anchor. A draft may arrive without one; such a chart is refused, never drawn.
    #[serde(default)]
    pub anchor: Option<Anchor>,
}

/// A chart as drawn: the SVG, and its size in the SVG's own units (CSS pixels).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChartDrawn {
    pub svg: String,
    pub width: u32,
    pub height: u32,
}

impl ChartSpec {
    /// Every point, with its series, in reading order.
    fn points(&self) -> impl Iterator<Item = (&ChartSeries, &ChartPoint)> {
        self.series
            .iter()
            .flat_map(|s| s.points.iter().map(move |pt| (s, pt)))
    }

    /// The anchors of the chart's numbers in reading order, for a citation map.
    pub fn anchors(&self) -> impl Iterator<Item = &Anchor> {
        self.points().filter_map(|(_, pt)| pt.anchor.as_ref())
    }

    /// Checks the chart can be drawn: it has numbers, each one finite and carrying an anchor of its own
    /// that a citation map can hold; a range has both ends in order; every series lists the first one's
    /// points; the numbers share a scale that is finite; and a pie has one series with nothing below
    /// zero and no range.
    pub fn validate(&self) -> Result<(), OfficeError> {
        let bad = |reason: &str| OfficeError::BadChart {
            reason: reason.into(),
        };
        if self.series.is_empty() || self.series.iter().any(|s| s.points.is_empty()) {
            return Err(bad("it has a series with no numbers"));
        }
        let mut seen = BTreeSet::new();
        for (s, pt) in self.points() {
            let Some(a) = &pt.anchor else {
                return Err(OfficeError::ChartNumberUnanchored {
                    series: s.label.clone(),
                    point: pt.label.clone(),
                });
            };
            if a.id.trim().is_empty()
                || !attribute_safe(&a.id)
                || !seen.insert(a.id.as_str())
                || a.evidence.is_empty()
                || a.evidence.iter().any(|e| {
                    e.end < e.start || !attribute_safe(&e.doc) || !attribute_safe(&e.snippet_hash)
                })
            {
                return Err(OfficeError::ChartAnchorMalformed {
                    series: s.label.clone(),
                    point: pt.label.clone(),
                    id: a.id.clone(),
                });
            }
            let numbers = [Some(pt.value), pt.low, pt.high];
            if numbers.iter().flatten().any(|v| !v.is_finite()) {
                return Err(bad("one of its numbers is not a number"));
            }
            match (pt.low, pt.high) {
                (None, None) => {}
                (Some(low), Some(high)) if low <= high => {}
                _ => return Err(bad("a range in it does not have both its ends in order")),
            }
        }
        let first = &self.series[0].points;
        let same_points = |s: &ChartSeries| {
            s.points.len() == first.len()
                && s.points.iter().zip(first).all(|(a, b)| a.label == b.label)
        };
        if !self.series.iter().all(same_points) {
            return Err(bad("its series do not list the same points"));
        }
        // Each number is finite, and so must be the scale they share and a pie's whole: numbers at
        // the far ends of what can be held would be drawn nowhere.
        let (low, high) = domain(self);
        let whole: f64 = first.iter().map(|pt| pt.value).sum();
        if !(high - low).is_finite() || (self.kind == ChartKind::Pie && !whole.is_finite()) {
            return Err(bad("its numbers are too large to be drawn together"));
        }
        if self.kind == ChartKind::Pie {
            if self.series.len() != 1 {
                return Err(bad("a pie shows one series"));
            }
            // A slice has nowhere to draw a range, and a number's range is never dropped silently.
            if first.iter().any(|pt| pt.low.is_some()) {
                return Err(bad("a pie cannot show a number's range, which bars can"));
            }
            if first.iter().any(|pt| pt.value < 0.0) || first.iter().all(|pt| pt.value == 0.0) {
                return Err(bad(
                    "a pie shows shares of a whole, and its numbers are below zero or all zero",
                ));
            }
        }
        Ok(())
    }
}

/// Draws a chart as an SVG file that stands alone, at `width` (or [`CHART_WIDTH`]). The chart is set at
/// that width, its ticks and labels worked out for it, never scaled into it. Refuses a chart
/// [`ChartSpec::validate`] refuses, so no number is drawn without its anchor.
pub fn render_chart_svg(spec: &ChartSpec, width: Option<u32>) -> Result<ChartDrawn, OfficeError> {
    spec.validate()?;
    let width = width.unwrap_or(CHART_WIDTH).max(MIN_WIDTH);
    let w = f64::from(width);
    let (title_h, title) = match &spec.title {
        Some(t) => (
            26.0,
            format!(
                r#"<text x="{}" y="17" text-anchor="middle" font-size="13" font-weight="600" fill="{INK}">{}</text>"#,
                c(w / 2.0),
                text(t)
            ),
        ),
        None => (10.0, String::new()),
    };
    let body = match spec.kind {
        ChartKind::Pie => pie_body(spec, title_h, w),
        ChartKind::Bar if lies_down(spec) => h_bar_body(spec, title_h, w),
        kind => axis_body(spec, kind, title_h, w),
    };
    let legend = legend_band(&legend_items(spec), title_h + body.h, w);
    // A fraction of a pixel is rounded up, so nothing is cut off; the value fits a u32 by a wide margin.
    let height = (title_h + body.h + legend.h + 6.0).ceil() as u32;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" width="{width}" height="{height}" role="img" font-family="sans-serif">{title}{}{}</svg>"#,
        body.svg, legend.svg
    );
    Ok(ChartDrawn { svg, width, height })
}

/// A part of the drawing and the height it takes.
struct Band {
    svg: String,
    h: f64,
}

/// A coordinate, to a tenth of a pixel.
fn c(v: f64) -> String {
    format!("{v:.1}")
}

/// Text as it goes into the SVG: what XML cannot carry dropped, the rest escaped.
fn text(s: &str) -> String {
    esc(&writable(s)).into_owned()
}

/// The width text will take, estimated: nothing measures type here.
fn text_w(s: &str, size: f64) -> f64 {
    s.chars().count() as f64 * size * 0.62
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        s.to_string()
    }
}

/// A number in full, as it was given.
fn exact(v: f64) -> String {
    if v == 0.0 { "0".into() } else { format!("{v}") }
}

/// A number short enough for an axis or a bar's end, to two significant figures at least: 1.2k, 3.4M,
/// 5.6B; one decimal from 1 up; below 1 the decimals its first two figures need (0.034, 0.25), so a
/// small number is never written as nothing and a tick is written as the value it stands at. The unit
/// is chosen for the number as written: 999,950 is 1.0M, never 1000.0k.
fn compact(v: f64) -> String {
    let a = v.abs();
    // To a tenth, as `{:.1}` writes it.
    let tenths = |x: f64| (x * 10.0).round() / 10.0;
    if tenths(a / 1e9) >= 1000.0 {
        format!("{v:.1e}")
    } else if tenths(a / 1e6) >= 1000.0 {
        format!("{:.1}B", v / 1e9)
    } else if tenths(a / 1e3) >= 1000.0 {
        format!("{:.1}M", v / 1e6)
    } else if tenths(a) >= 1000.0 {
        format!("{:.1}k", v / 1e3)
    } else if v.fract() == 0.0 {
        exact(v)
    } else if a >= 1.0 {
        format!("{v:.1}")
    } else if a >= 1e-4 {
        // 0.034 is two places below the point, so three decimals hold its two figures. The value
        // is between 2 and 5, so it fits.
        let decimals = (1.0 - a.log10().floor()) as usize;
        let written = format!("{v:.decimals$}");
        written
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        format!("{v:.1e}")
    }
}

/// A point's number as it is written beside its mark.
fn shown(pt: &ChartPoint) -> String {
    let approx = if pt.approximate { "≈ " } else { "" };
    format!("{approx}{}", compact(pt.value))
}

/// Round gridline values across `min..=max`: steps of 1, 2, 2.5 or 5 times a power of ten.
fn nice_ticks(min: f64, max: f64, count: u32) -> Vec<f64> {
    if max.partial_cmp(&min) != Some(std::cmp::Ordering::Greater) {
        return vec![min];
    }
    let count = f64::from(count.max(1));
    let span = max - min;
    let pow = 10f64.powf((span / count).log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|m| m * pow)
        .find(|s| span / s <= count + 0.5)
        .unwrap_or(10.0 * pow);
    let first = (min / step - 1e-9).ceil();
    let last = (max / step + 1e-9).floor();
    let mut out = Vec::new();
    let mut i = first;
    while i <= last {
        out.push(i * step);
        i += 1.0;
    }
    out
}

/// The value axis's ends: zero is always on it, and so is every range's end, so no whisker is cut off.
fn domain(spec: &ChartSpec) -> (f64, f64) {
    let all = spec
        .points()
        .flat_map(|(_, pt)| [Some(pt.value), pt.low, pt.high])
        .flatten();
    all.fold((0.0, 0.0), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

fn series_colour(i: usize) -> &'static str {
    SERIES[i % SERIES.len()]
}

fn anchor_id(pt: &ChartPoint) -> &str {
    pt.anchor.as_ref().map_or("", |a| a.id.as_str())
}

/// Opens a point's group: everything drawn of the number sits inside it, under its anchor.
fn open_point(pt: &ChartPoint) -> String {
    format!(
        r#"<g class="cc-point" data-cc-anchor="{}">"#,
        esc(anchor_id(pt))
    )
}

/// What a mark's `<title>` says: the series, the point, the number in full and its range.
fn point_title(series: &str, pt: &ChartPoint) -> String {
    let approx = if pt.approximate { "≈ " } else { "" };
    let range = match (pt.low, pt.high) {
        (Some(low), Some(high)) => format!(" (range {}–{})", exact(low), exact(high)),
        _ => String::new(),
    };
    text(&format!(
        "{series} · {}: {approx}{}{range}",
        pt.label,
        exact(pt.value)
    ))
}

fn line(x1: f64, y1: f64, x2: f64, y2: f64, stroke: &str) -> String {
    format!(
        r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{stroke}" stroke-width="1"/>"#,
        c(x1),
        c(y1),
        c(x2),
        c(y2)
    )
}

/// A bar chart lies down when its points cannot share an axis: many of them, or long labels.
fn lies_down(spec: &ChartSpec) -> bool {
    let pts = &spec.series[0].points;
    pts.len() > 7 || pts.iter().any(|pt| pt.label.chars().count() > 14)
}

/// The caption above the value axis, naming the measure and its unit, so nobody guesses what the
/// numbers are.
fn unit_caption(spec: &ChartSpec, x: f64, y: f64) -> String {
    let parts: Vec<&str> = [&spec.y_label, &spec.unit]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return String::new();
    }
    format!(
        r#"<text x="{}" y="{}" font-size="9.5" fill="{FAINT}">{}</text>"#,
        c(x),
        c(y),
        text(&parts.join(", "))
    )
}

/// Upright bars and lines share their axes and scales.
fn axis_body(spec: &ChartSpec, kind: ChartKind, top: f64, w: f64) -> Band {
    let plot_x = AXIS_L;
    let plot_w = w - AXIS_L - AXIS_R;
    // The caption has a line of its own, so the number on the tallest bar never sits on it.
    let caption = unit_caption(spec, plot_x, top + 6.0);
    let caption_h = if caption.is_empty() { 0.0 } else { 14.0 };
    let plot_y = top + 14.0 + caption_h;
    let cats = &spec.series[0].points;
    let (y_min, y_max) = domain(spec);
    let y_span = if y_max > y_min { y_max - y_min } else { 1.0 };
    let y = |v: f64| plot_y + PLOT_H - ((v - y_min) / y_span) * PLOT_H;
    let cat_w = plot_w / cats.len().max(1) as f64;

    // A stated range is a whisker; a hedged number a ≈ above its mark, unless its label already says so.
    // `top` is where the mark itself ends, upwards: the ≈ sits above that and above the whisker, never
    // on either.
    let marks = |cx: f64, top: f64, pt: &ChartPoint, labelled: bool| {
        let mut out = String::new();
        let mut top = top;
        if let (Some(low), Some(high)) = (pt.low, pt.high) {
            let (yl, yh) = (y(low), y(high));
            out.push_str(&line(cx, yh, cx, yl, INK));
            out.push_str(&line(cx - 3.0, yh, cx + 3.0, yh, INK));
            out.push_str(&line(cx - 3.0, yl, cx + 3.0, yl, INK));
            top = top.min(yh);
        }
        if pt.approximate && !labelled {
            out.push_str(&format!(
                r#"<text class="cc-approx" x="{}" y="{}" text-anchor="middle" font-size="11" fill="{MUTED}">≈</text>"#,
                c(cx),
                c(top - 4.0)
            ));
        }
        out
    };
    let value_label = |cx: f64, ty: f64, pt: &ChartPoint| {
        format!(
            r#"<text class="cc-value" x="{}" y="{}" text-anchor="middle" font-size="10" fill="{MUTED}">{}</text>"#,
            c(cx),
            c(ty),
            text(&shown(pt))
        )
    };

    let mut svg = String::new();
    for v in nice_ticks(y_min, y_max, 4) {
        svg.push_str(&line(plot_x, y(v), plot_x + plot_w, y(v), BORDER));
        svg.push_str(&format!(
            r#"<text class="cc-tick" x="{}" y="{}" text-anchor="end" font-size="10" fill="{FAINT}">{}</text>"#,
            c(plot_x - 6.0),
            c(y(v) + 4.0),
            text(&compact(v))
        ));
    }
    svg.push_str(&line(
        plot_x,
        plot_y,
        plot_x,
        plot_y + PLOT_H,
        BORDER_STRONG,
    ));
    svg.push_str(&line(
        plot_x,
        plot_y + PLOT_H,
        plot_x + plot_w,
        plot_y + PLOT_H,
        BORDER_STRONG,
    ));

    if kind == ChartKind::Bar {
        let n = spec.series.len() as f64;
        // At most 24 wide, 2 apart, the group centred in its point's slot.
        let bw = ((cat_w - 2.0 * (cat_w * 0.15).max(3.0)) / n - 2.0).clamp(1.0, 24.0);
        let group_w = n * (bw + 2.0) - 2.0;
        // A lone series of few bars carries each number on its bar; a point with a range keeps the
        // whisker instead, since the label would sit on it and the title states the number.
        let show_values = spec.series.len() == 1 && cats.len() <= 8;
        for (si, s) in spec.series.iter().enumerate() {
            for (i, pt) in s.points.iter().enumerate() {
                let x =
                    plot_x + i as f64 * cat_w + (cat_w - group_w) / 2.0 + si as f64 * (bw + 2.0);
                let (yy, y0) = (y(pt.value), y(0.0));
                let (bar_top, h) = (yy.min(y0), (yy - y0).abs());
                let cx = x + bw / 2.0;
                let labelled = show_values && pt.low.is_none();
                svg.push_str(&open_point(pt));
                svg.push_str(&format!(
                    r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}" rx="2"><title>{}</title></rect>"#,
                    c(x),
                    c(bar_top),
                    c(bw),
                    c(h),
                    series_colour(si),
                    point_title(&s.label, pt)
                ));
                if labelled {
                    // Above the bar; for a number below zero that is above the zero line, clear of
                    // the labels under the axis.
                    svg.push_str(&value_label(cx, bar_top - 4.0, pt));
                }
                svg.push_str(&marks(cx, bar_top, pt, labelled));
                svg.push_str("</g>");
            }
        }
    } else {
        // A lone line labels the number it arrives at, unless that number has a range, whose whisker
        // the label would sit on; the rest are read off the axis and the titles.
        let show_end = spec.series.len() == 1;
        for (si, s) in spec.series.iter().enumerate() {
            let colour = series_colour(si);
            let cx_of = |i: usize| plot_x + i as f64 * cat_w + cat_w / 2.0;
            let path: Vec<String> = s
                .points
                .iter()
                .enumerate()
                .map(|(i, pt)| format!("{},{}", c(cx_of(i)), c(y(pt.value))))
                .collect();
            svg.push_str(&format!(
                r#"<polyline points="{}" fill="none" stroke="{colour}" stroke-width="2" stroke-linejoin="round" stroke-linecap="round"/>"#,
                path.join(" ")
            ));
            for (i, pt) in s.points.iter().enumerate() {
                let cx = cx_of(i);
                let labelled = show_end && i + 1 == s.points.len() && pt.low.is_none();
                svg.push_str(&open_point(pt));
                // The ring in the page's colour keeps a dot clear where lines cross.
                svg.push_str(&format!(
                    r#"<circle cx="{}" cy="{}" r="3.5" fill="{colour}" stroke="{SURFACE}" stroke-width="1.5"><title>{}</title></circle>"#,
                    c(cx),
                    c(y(pt.value)),
                    point_title(&s.label, pt)
                ));
                if labelled {
                    svg.push_str(&value_label(cx, y(pt.value) - 9.0, pt));
                }
                // The dot and its ring end 5 above the number.
                svg.push_str(&marks(cx, y(pt.value) - 5.0, pt, labelled));
                svg.push_str("</g>");
            }
        }
    }

    // Labels are thinned, not run together: about 68 pixels each.
    let room = ((plot_w / 68.0).floor() as usize).max(1);
    let every = cats.len().div_ceil(room).max(1);
    for (i, pt) in cats.iter().enumerate() {
        if i % every == 0 {
            svg.push_str(&format!(
                r#"<text x="{}" y="{}" text-anchor="middle" font-size="10" fill="{MUTED}">{}</text>"#,
                c(plot_x + i as f64 * cat_w + cat_w / 2.0),
                c(plot_y + PLOT_H + 16.0),
                text(&truncate(&pt.label, 14))
            ));
        }
    }
    let mut h = 14.0 + caption_h + PLOT_H + 22.0;
    if let Some(label) = &spec.x_label {
        svg.push_str(&format!(
            r#"<text x="{}" y="{}" text-anchor="middle" font-size="9.5" fill="{FAINT}">{}</text>"#,
            c(plot_x + plot_w / 2.0),
            c(plot_y + PLOT_H + 32.0),
            text(label)
        ));
        h += 14.0;
    }
    svg.push_str(&caption);
    Band { svg, h }
}

/// Bars lying down, for many points or long labels: each label has a row to itself, whole up to 26
/// characters and cut beyond (the mark's title gives it whole), and the numbers run along the bottom.
fn h_bar_body(spec: &ChartSpec, top: f64, w: f64) -> Band {
    let cats = &spec.series[0].points;
    let widest = cats
        .iter()
        .map(|pt| text_w(&truncate(&pt.label, 26), 10.5))
        .fold(40.0, f64::max);
    let label_w = (widest + 12.0).min(170.0);
    let plot_x = 16.0 + label_w;
    // The right gutter holds the number at a bar's end.
    let plot_w = w - plot_x - 46.0;
    let n = spec.series.len() as f64;
    let bh = (16.0 / n).clamp(4.0, 14.0);
    let row_h = (n * (bh + 2.0) + 8.0).max(22.0);
    let plot_y = top + 14.0;
    let plot_h = cats.len() as f64 * row_h;
    let (x_min, x_max) = domain(spec);
    let x_span = if x_max > x_min { x_max - x_min } else { 1.0 };
    let x = |v: f64| plot_x + ((v - x_min) / x_span) * plot_w;

    let mut svg = String::new();
    for v in nice_ticks(x_min, x_max, 4) {
        svg.push_str(&line(x(v), plot_y, x(v), plot_y + plot_h, BORDER));
        svg.push_str(&format!(
            r#"<text class="cc-tick" x="{}" y="{}" text-anchor="middle" font-size="10" fill="{FAINT}">{}</text>"#,
            c(x(v)),
            c(plot_y + plot_h + 14.0),
            text(&compact(v))
        ));
    }
    svg.push_str(&line(
        plot_x,
        plot_y,
        plot_x,
        plot_y + plot_h,
        BORDER_STRONG,
    ));
    svg.push_str(&line(
        plot_x,
        plot_y + plot_h,
        plot_x + plot_w,
        plot_y + plot_h,
        BORDER_STRONG,
    ));

    let show_values = spec.series.len() == 1;
    for (si, s) in spec.series.iter().enumerate() {
        for (i, pt) in s.points.iter().enumerate() {
            let yy = plot_y
                + i as f64 * row_h
                + (row_h - (n * (bh + 2.0) - 2.0)) / 2.0
                + si as f64 * (bh + 2.0);
            let (xv, x0) = (x(pt.value), x(0.0));
            let (left, bar_w) = (xv.min(x0), (xv - x0).abs());
            let cy = yy + bh / 2.0;
            let labelled = show_values && pt.low.is_none();
            svg.push_str(&open_point(pt));
            svg.push_str(&format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}" rx="2"><title>{}</title></rect>"#,
                c(left),
                c(yy),
                c(bar_w),
                c(bh),
                series_colour(si),
                point_title(&s.label, pt)
            ));
            if labelled {
                // At the bar's right end; for a number below zero that is right of the zero line,
                // clear of the points' labels.
                svg.push_str(&format!(
                    r#"<text class="cc-value" x="{}" y="{}" font-size="10" fill="{MUTED}">{}</text>"#,
                    c(left + bar_w + 5.0),
                    c(cy + 3.5),
                    text(&shown(pt))
                ));
            }
            // Where the mark ends, rightwards: the ≈ sits past the bar and past the whisker.
            let mut end = left + bar_w;
            if let (Some(low), Some(high)) = (pt.low, pt.high) {
                let (xl, xh) = (x(low), x(high));
                svg.push_str(&line(xl, cy, xh, cy, INK));
                svg.push_str(&line(xl, cy - 3.0, xl, cy + 3.0, INK));
                svg.push_str(&line(xh, cy - 3.0, xh, cy + 3.0, INK));
                end = end.max(xh);
            }
            if pt.approximate && !labelled {
                svg.push_str(&format!(
                    r#"<text class="cc-approx" x="{}" y="{}" font-size="11" fill="{MUTED}">≈</text>"#,
                    c(end + 4.0),
                    c(cy + 3.5)
                ));
            }
            svg.push_str("</g>");
        }
    }

    for (i, pt) in cats.iter().enumerate() {
        svg.push_str(&format!(
            r#"<text x="{}" y="{}" text-anchor="end" font-size="10.5" fill="{MUTED}">{}</text>"#,
            c(plot_x - 8.0),
            c(plot_y + i as f64 * row_h + row_h / 2.0 + 3.5),
            text(&truncate(&pt.label, 26))
        ));
    }
    let mut h = 14.0 + plot_h + 20.0;
    if let Some(label) = &spec.x_label {
        svg.push_str(&format!(
            r#"<text x="{}" y="{}" text-anchor="middle" font-size="9.5" fill="{FAINT}">{}</text>"#,
            c(plot_x + plot_w / 2.0),
            c(plot_y + plot_h + 30.0),
            text(label)
        ));
        h += 14.0;
    }
    svg.push_str(&unit_caption(spec, plot_x, top + 6.0));
    Band { svg, h }
}

/// A pie's shares, each of the whole. The chart was validated: nothing below zero, not all zero, a
/// whole that is finite.
fn shares(spec: &ChartSpec) -> Vec<f64> {
    let pts = &spec.series[0].points;
    let total: f64 = pts.iter().map(|pt| pt.value).sum();
    pts.iter().map(|pt| pt.value / total).collect()
}

/// A share as a whole number of percent; with a ≈ when the pie holds a hedged number, since the whole
/// is then hedged and so is every share of it.
fn percent(share: f64, hedged: bool) -> String {
    let approx = if hedged { "≈ " } else { "" };
    format!("{approx}{:.0}%", (share * 100.0).round())
}

/// Whether any number in the pie is hedged.
fn hedged(spec: &ChartSpec) -> bool {
    spec.series[0].points.iter().any(|pt| pt.approximate)
}

fn pie_body(spec: &ChartSpec, top: f64, w: f64) -> Band {
    let pts = &spec.series[0].points;
    let r = 100.0;
    let (cx, cy) = (w / 2.0, top + 10.0 + r);
    let mut angle = -std::f64::consts::FRAC_PI_2;
    let mut svg = String::new();
    let hedged = hedged(spec);
    for (i, (pt, share)) in pts.iter().zip(shares(spec)).enumerate() {
        let end = angle + share * std::f64::consts::TAU;
        let approx = if pt.approximate { "≈ " } else { "" };
        let title = text(&format!(
            "{}: {approx}{} ({})",
            pt.label,
            exact(pt.value),
            percent(share, hedged)
        ));
        svg.push_str(&open_point(pt));
        // The stroke in the page's colour is the gap that keeps touching slices apart.
        let paint = format!(
            r#"fill="{}" stroke="{SURFACE}" stroke-width="2""#,
            series_colour(i)
        );
        if share >= 1.0 - 1e-9 {
            // An arc from a point back to itself draws nothing, so the whole pie is a circle.
            svg.push_str(&format!(
                r#"<circle cx="{}" cy="{}" r="{}" {paint}><title>{title}</title></circle>"#,
                c(cx),
                c(cy),
                c(r)
            ));
        } else {
            let large = u8::from(share > 0.5);
            svg.push_str(&format!(
                r#"<path d="M{},{} L{},{} A{},{} 0 {large} 1 {},{} Z" {paint}><title>{title}</title></path>"#,
                c(cx),
                c(cy),
                c(cx + r * angle.cos()),
                c(cy + r * angle.sin()),
                c(r),
                c(r),
                c(cx + r * end.cos()),
                c(cy + r * end.sin())
            ));
        }
        svg.push_str("</g>");
        angle = end;
    }
    Band {
        svg,
        h: 2.0 * r + 20.0,
    }
}

/// One entry of the legend: its words, its colour, and the anchor of the number it states, if it
/// states one.
struct LegendItem<'a> {
    label: String,
    colour: usize,
    anchor: Option<&'a str>,
}

/// A pie names every slice with its share; a chart of several series names them; a lone series has no
/// legend, since the title already names it.
fn legend_items(spec: &ChartSpec) -> Vec<LegendItem<'_>> {
    if spec.kind == ChartKind::Pie {
        let pts = &spec.series[0].points;
        let hedged = hedged(spec);
        return pts
            .iter()
            .zip(shares(spec))
            .enumerate()
            .map(|(i, (pt, share))| LegendItem {
                label: format!("{} — {}", truncate(&pt.label, 24), percent(share, hedged)),
                colour: i,
                anchor: Some(anchor_id(pt)),
            })
            .collect();
    }
    if spec.series.len() > 1 {
        return spec
            .series
            .iter()
            .enumerate()
            .map(|(i, s)| LegendItem {
                label: truncate(&s.label, 28),
                colour: i,
                anchor: None,
            })
            .collect();
    }
    Vec::new()
}

/// The legend, in a band of its own under the plot: a swatch and its words, left to right, wrapping.
fn legend_band(items: &[LegendItem<'_>], y0: f64, w: f64) -> Band {
    if items.is_empty() {
        return Band {
            svg: String::new(),
            h: 0.0,
        };
    }
    let (size, row_h) = (10.0, 15.0);
    let (mut x, mut row) = (16.0, 0.0);
    let mut svg = String::new();
    for it in items {
        let item_w = 12.0 + text_w(&it.label, size);
        if x + item_w > w - 16.0 && x > 16.0 {
            row += 1.0;
            x = 16.0;
        }
        let y = y0 + 13.0 + row * row_h;
        let anchor = it.anchor.map_or(String::new(), |id| {
            format!(r#" data-cc-anchor="{}""#, esc(id))
        });
        svg.push_str(&format!(
            r#"<g class="cc-legend"{anchor}><rect x="{}" y="{}" width="8" height="8" fill="{}"/><text x="{}" y="{}" font-size="10" fill="{MUTED}">{}</text></g>"#,
            c(x),
            c(y - 8.0),
            series_colour(it.colour),
            c(x + 12.0),
            c(y),
            text(&it.label)
        ));
        x += item_w + 14.0;
    }
    Band {
        svg,
        h: 8.0 + (row + 1.0) * row_h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_fall_on_round_numbers() {
        assert_eq!(nice_ticks(0.0, 87.0, 4), [0.0, 20.0, 40.0, 60.0, 80.0]);
        assert_eq!(nice_ticks(0.0, 1.0, 4), [0.0, 0.25, 0.5, 0.75, 1.0]);
        assert_eq!(nice_ticks(-30.0, 60.0, 4), [-20.0, 0.0, 20.0, 40.0, 60.0]);
        assert_eq!(nice_ticks(0.0, 12_500.0, 4), [0.0, 5_000.0, 10_000.0]);
        // No span, or one the wrong way round: the one value, never a loop without end.
        assert_eq!(nice_ticks(3.0, 3.0, 4), [3.0]);
        assert_eq!(nice_ticks(3.0, f64::NAN, 4), [3.0]);
    }

    /// What a shortened number says, read back.
    fn read_back(label: &str) -> f64 {
        let (digits, unit) = match label.chars().last() {
            Some('k') => (&label[..label.len() - 1], 1e3),
            Some('M') => (&label[..label.len() - 1], 1e6),
            Some('B') => (&label[..label.len() - 1], 1e9),
            _ => (label, 1.0),
        };
        digits.parse::<f64>().expect("a number") * unit
    }

    #[test]
    fn every_tick_is_labelled_as_the_value_it_stands_at() {
        // Scales from rates written as fractions up to billions, and both ways from zero.
        let tops = [
            0.000_04, 0.000_37, 0.004, 0.011, 0.08, 0.1, 0.37, 0.96, 1.0, 1.1, 2.2, 7.0, 11.0,
            87.0, 110.0, 999.0, 1_100.0, 1_234.0, 12_500.0, 110_000.0, 999_999.0, 2.5e6, 1.1e9,
            8.7e10,
        ];
        for top in tops {
            for (min, max) in [(0.0, top), (-top, 0.0), (-top / 3.0, top)] {
                let ticks = nice_ticks(min, max, 4);
                assert!(ticks.len() >= 2, "{min}..{max}: {ticks:?}");
                let labels: Vec<String> = ticks.iter().map(|t| compact(*t)).collect();
                for (tick, label) in ticks.iter().zip(&labels) {
                    let off = (read_back(label) - tick).abs();
                    assert!(
                        off <= tick.abs() * 1e-9,
                        "{min}..{max}: the tick at {tick} is labelled {label}"
                    );
                }
                let distinct: BTreeSet<&String> = labels.iter().collect();
                assert_eq!(distinct.len(), labels.len(), "{min}..{max}: {labels:?}");
            }
        }
        let labels = |max: f64| -> Vec<String> {
            nice_ticks(0.0, max, 4).into_iter().map(compact).collect()
        };
        assert_eq!(labels(1.0), ["0", "0.25", "0.5", "0.75", "1"]);
        assert_eq!(labels(0.1), ["0", "0.025", "0.05", "0.075", "0.1"]);
        assert_eq!(labels(0.08), ["0", "0.02", "0.04", "0.06", "0.08"]);
    }

    #[test]
    fn a_number_is_shortened_on_an_axis_and_whole_in_a_title() {
        assert_eq!(compact(950.0), "950");
        assert_eq!(compact(12.34), "12.3");
        assert_eq!(compact(1_234.5), "1.2k");
        assert_eq!(compact(-3_400_000.0), "-3.4M");
        assert_eq!(compact(5_600_000_000.0), "5.6B");
        assert_eq!(exact(1_234.5), "1234.5");
        assert_eq!(exact(-0.0), "0");
    }

    #[test]
    fn a_number_below_one_keeps_its_first_two_figures() {
        assert_eq!(compact(0.034), "0.034");
        assert_eq!(compact(-0.04), "-0.04");
        assert_eq!(compact(0.25), "0.25");
        assert_eq!(compact(0.5), "0.5");
        assert_eq!(compact(0.1), "0.1");
        assert_eq!(compact(0.0349), "0.035");
        assert_eq!(compact(0.000_12), "0.00012");
        assert_eq!(compact(0.996), "1");
        // Smaller than an axis has room for: its two figures and its power of ten.
        assert_eq!(compact(0.000_012_3), "1.2e-5");
        assert_eq!(compact(-2.5e-9), "-2.5e-9");
    }

    #[test]
    fn the_unit_is_chosen_for_the_number_as_written() {
        assert_eq!(compact(999.0), "999");
        assert_eq!(compact(999.94), "999.9");
        assert_eq!(compact(999.95), "1.0k");
        assert_eq!(compact(999_949.0), "999.9k");
        assert_eq!(compact(999_999.0), "1.0M");
        assert_eq!(compact(-999_999_999.0), "-1.0B");
        assert_eq!(compact(999_900_000_000.0), "999.9B");
        // Past what B can shorten: its two figures and its power of ten.
        assert_eq!(compact(1.5e15), "1.5e15");
    }

    #[test]
    fn a_long_label_is_cut_with_an_ellipsis() {
        assert_eq!(truncate("North", 14), "North");
        assert_eq!(truncate("A very long label", 8), "A very …");
    }
}
