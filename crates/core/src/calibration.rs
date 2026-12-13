//! Calibrating a System One use on the person's own labels (S021, ADR 0054): a use acts only behind a
//! line drawn from the person's decisions, and a [`Calibrated`] line is made only here.
//!
//! A use gives each item a score in thousandths: how much the item needs the use's slow way (for a gate,
//! the probability that it holds something; for routing, the doubt, 1000 less the confidence). Below
//! the line the use takes its fast way and sets the item aside. The person's labels say which items
//! needed the slow way (kept) and which were fine to set aside. The line sits [`MARGIN`] below the
//! lowest score of any item the person kept, so no kept item would have been set aside, and there is
//! no line until [`MIN_KEPT`] are kept. Once a use acts, 1 in [`SAMPLE_EVERY`] of the items below its
//! line still goes the slow way, chosen by a hash of the item, so the same item is always the sample.

use crate::effect::thousandths;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What a use is while it has no line, in the person's words.
pub const LEARNING: &str = "learning from your decisions";

/// Items the person kept before a line is drawn (`assumption`, carried from causality-tools' System
/// One records).
pub const MIN_KEPT: usize = 40;

/// The line sits this many thousandths below the lowest score kept (`assumption`, causality-tools'
/// 0.05).
pub const MARGIN: u16 = 50;

/// One in this many items below the line still goes the slow way once a use acts.
pub const SAMPLE_EVERY: u64 = 20;

/// What the person decided about one item a use scored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Label {
    /// Kept: it needed the slow way.
    Kept,
    /// Fine to set aside.
    SetAside,
}

/// A line drawn from the person's labels. Only [`calibrate`] makes one, so no use can act without
/// one. One read back from a recorded run is refused unless it holds together as calibrate draws a
/// line (at least [`MIN_KEPT`] kept, the line [`MARGIN`] below the lowest kept); the line alone cannot
/// prove which labels drew it. A use applies it only through [`way`], so whatever it sets aside below
/// the line, the 1 in [`SAMPLE_EVERY`] sample still goes the slow way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Line", into = "Line")]
pub struct Calibrated {
    line: u16,
    lowest_kept: u16,
    kept: u32,
}

/// A line as written down.
#[derive(Serialize, Deserialize)]
struct Line {
    line: u16,
    lowest_kept: u16,
    kept: u32,
}

impl From<Calibrated> for Line {
    fn from(c: Calibrated) -> Line {
        Line {
            line: c.line,
            lowest_kept: c.lowest_kept,
            kept: c.kept,
        }
    }
}

impl TryFrom<Line> for Calibrated {
    type Error = String;

    fn try_from(l: Line) -> Result<Calibrated, String> {
        let enough = usize::try_from(l.kept).is_ok_and(|k| k >= MIN_KEPT);
        if enough && l.lowest_kept > MARGIN && l.line == l.lowest_kept - MARGIN {
            Ok(Calibrated {
                line: l.line,
                lowest_kept: l.lowest_kept,
                kept: l.kept,
            })
        } else {
            Err("this line was not drawn from enough of the person's labels".to_string())
        }
    }
}

impl Calibrated {
    /// The line, in thousandths: below it the use takes its fast way.
    pub fn line(&self) -> u16 {
        self.line
    }

    /// The lowest score of any item the person kept.
    pub fn lowest_kept(&self) -> u16 {
        self.lowest_kept
    }

    /// The items the person kept that drew it.
    pub fn kept(&self) -> usize {
        usize::try_from(self.kept).unwrap_or(usize::MAX)
    }

    /// Whether an item with this score is below the line. Private: a use asks [`way`], which keeps
    /// the sample, never this.
    fn below(&self, score: u16) -> bool {
        score < self.line
    }
}

/// Why a use has no line yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uncalibrated {
    /// Fewer than [`MIN_KEPT`] items kept.
    FewKept { kept: usize },
    /// The person kept an item scored at or under [`MARGIN`]: no line above nothing would keep it.
    NotConfident { lowest_kept: u16 },
}

/// What the person's labels make of a use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calibration {
    /// Labels kept, and set aside.
    pub kept: usize,
    pub set_aside: usize,
    /// The line, or why there is none: a use acts only with one.
    pub line: Result<Calibrated, Uncalibrated>,
    /// How well the scores tell kept from set aside: the chance that a kept item scores above one set
    /// aside (the area under the ROC curve), in thousandths; none without labels of both kinds.
    pub separation: Option<u16>,
    /// Of the labels set aside, those below the line: what it would have saved of the person's own.
    pub set_aside_below: usize,
}

/// Draws a use's line from the person's labels on the items it scored (each score in thousandths).
pub fn calibrate(labels: impl IntoIterator<Item = (u16, Label)>) -> Calibration {
    let (mut kept, mut aside) = (Vec::new(), Vec::new());
    for (score, label) in labels {
        let score = score.min(1000);
        match label {
            Label::Kept => kept.push(score),
            Label::SetAside => aside.push(score),
        }
    }
    let lowest = kept.iter().copied().min();
    let line = match lowest {
        _ if kept.len() < MIN_KEPT => Err(Uncalibrated::FewKept { kept: kept.len() }),
        Some(lowest_kept) if lowest_kept > MARGIN => Ok(Calibrated {
            line: lowest_kept - MARGIN,
            lowest_kept,
            kept: u32::try_from(kept.len()).unwrap_or(u32::MAX),
        }),
        lowest => Err(Uncalibrated::NotConfident {
            lowest_kept: lowest.unwrap_or(0),
        }),
    };
    let set_aside_below = match &line {
        Ok(l) => aside.iter().filter(|s| l.below(**s)).count(),
        Err(_) => 0,
    };
    Calibration {
        kept: kept.len(),
        set_aside: aside.len(),
        separation: separation(&kept, &aside),
        line,
        set_aside_below,
    }
}

/// The chance that a kept score is above a set-aside one, ties counting half, in thousandths.
fn separation(kept: &[u16], aside: &[u16]) -> Option<u16> {
    if kept.is_empty() || aside.is_empty() {
        return None;
    }
    // Set-aside scores counted at each thousandth, then the count below each.
    let mut at = [0u64; 1001];
    for s in aside {
        at[usize::from(*s)] += 1;
    }
    let mut under = [0u64; 1001];
    let mut sum = 0;
    for (i, n) in at.iter().enumerate() {
        under[i] = sum;
        sum += n;
    }
    // Twice the wins, so a tie counts one.
    let twice: u64 = kept
        .iter()
        .map(|k| 2 * under[usize::from(*k)] + at[usize::from(*k)])
        .sum();
    let pairs = 2 * kept.len() as u64 * aside.len() as u64;
    u16::try_from((twice * 1000 + pairs / 2) / pairs).ok()
}

/// What a line would save: the items scored below it, of all scored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Saving {
    pub below: usize,
    pub of: usize,
}

impl Saving {
    /// The share below the line, as a whole percent.
    pub fn percent(&self) -> usize {
        (self.below * 100 + self.of / 2)
            .checked_div(self.of)
            .unwrap_or(0)
    }
}

/// The would-be saving of `line` over every score the use gave.
pub fn saving(line: &Calibrated, scores: impl IntoIterator<Item = u16>) -> Saving {
    let mut s = Saving::default();
    for score in scores {
        s.of += 1;
        if line.below(score) {
            s.below += 1;
        }
    }
    s
}

/// Which way an item goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// No line: the slow way, recording what the use would have done.
    Shadow,
    /// At or above the line: the slow way.
    Slow,
    /// Below the line but the 1 in 20 sampled: the slow way still, so the line stays checked.
    Sampled,
    /// Below the line: set aside, and listed for the person's review.
    SetAside,
}

/// The way an item scored `score` goes under `line`, the sample chosen by a hash of `item`.
pub fn way(line: Option<&Calibrated>, item: &str, score: u16) -> Way {
    match line {
        None => Way::Shadow,
        Some(l) if !l.below(score) => Way::Slow,
        Some(_) if sampled(item) => Way::Sampled,
        Some(_) => Way::SetAside,
    }
}

/// The way an item goes under a provisional line (S361, ADR 0125): one fixed in code, an `assumption`
/// until the final phase calibrates it, so a use acts as soon as it is built and never says it is
/// calibrated. The sample is kept, so there is something to compare the line against at the end.
pub fn way_at(line: u16, item: &str, score: u16) -> Way {
    if score >= line {
        Way::Slow
    } else if sampled(item) {
        Way::Sampled
    } else {
        Way::SetAside
    }
}

/// Whether an item is one of the 1 in [`SAMPLE_EVERY`] that go the slow way below the line: the same
/// answer for the same item, every time.
pub fn sampled(item: &str) -> bool {
    let h = Sha256::digest(item.as_bytes());
    let mut first = [0u8; 8];
    first.copy_from_slice(&h[..8]);
    u64::from_be_bytes(first) % SAMPLE_EVERY == 0
}

impl Calibration {
    /// In the person's words, for a use over items it calls `items` ("passages").
    pub fn words(&self, items: &str) -> String {
        let separated = match self.separation {
            Some(s) => format!(
                "; it scores a kept one above a set-aside one {}% of the time",
                (s + 5) / 10
            ),
            None => String::new(),
        };
        match &self.line {
            Err(Uncalibrated::FewKept { kept }) => format!(
                "{LEARNING}: of the {items} you labelled, you kept {kept} and set aside {}{separated}; it sets nothing aside until you have kept {MIN_KEPT}",
                self.set_aside
            ),
            Err(Uncalibrated::NotConfident { lowest_kept }) => format!(
                "{LEARNING}: you kept one it scored {}, so no line would keep every one you kept, and it sets nothing aside",
                thousandths(*lowest_kept)
            ),
            Ok(l) => format!(
                "calibrated on your decisions: its line is {}, {} below the lowest of the {} {items} you kept{separated}; {} of the {} you set aside are below it",
                thousandths(l.line),
                thousandths(MARGIN),
                l.kept,
                self.set_aside_below,
                self.set_aside
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(kept: &[u16], aside: &[u16]) -> Vec<(u16, Label)> {
        kept.iter()
            .map(|s| (*s, Label::Kept))
            .chain(aside.iter().map(|s| (*s, Label::SetAside)))
            .collect()
    }

    #[test]
    fn a_line_never_sets_aside_an_item_the_person_kept() {
        let kept: Vec<u16> = (0..60).map(|i| 300 + i * 11).collect();
        let aside: Vec<u16> = (0..60).map(|i| i * 5).collect();
        let c = calibrate(labels(&kept, &aside));
        let line = c.line.expect("calibrated");
        assert_eq!(
            (line.line(), line.lowest_kept(), line.kept()),
            (250, 300, 60)
        );
        assert!(kept.iter().all(|s| !line.below(*s)));
        assert_eq!(
            c.set_aside_below,
            aside.iter().filter(|s| **s < 250).count()
        );
        assert_eq!(c.separation, Some(1000));
    }

    #[test]
    fn there_is_no_line_until_enough_are_kept_or_when_one_kept_scored_near_nothing() {
        let c = calibrate(labels(&[900; 39], &[100; 50]));
        assert_eq!(c.line, Err(Uncalibrated::FewKept { kept: 39 }));
        assert_eq!(c.set_aside_below, 0);
        let mut low = vec![900; 45];
        low.push(30);
        let c = calibrate(labels(&low, &[100]));
        assert_eq!(c.line, Err(Uncalibrated::NotConfident { lowest_kept: 30 }));
    }

    #[test]
    fn separation_is_the_chance_a_kept_item_scores_above_one_set_aside() {
        assert_eq!(separation(&[800, 600], &[200, 700]), Some(750));
        assert_eq!(separation(&[500], &[500]), Some(500));
        assert_eq!(separation(&[100], &[900]), Some(0));
        assert_eq!(separation(&[], &[900]), None);
    }

    #[test]
    fn an_uncalibrated_use_never_acts() {
        for score in [0, 1, 49, 500, 1000] {
            assert_eq!(way(None, "item", score), Way::Shadow);
        }
        // A line that does not hold together is refused when read back.
        for forged in [
            r#"{"line":900,"lowest_kept":950,"kept":3}"#,
            r#"{"line":900,"lowest_kept":990,"kept":40}"#,
            r#"{"line":0,"lowest_kept":50,"kept":40}"#,
        ] {
            assert!(
                serde_json::from_str::<Calibrated>(forged).is_err(),
                "{forged}"
            );
        }
        let real = calibrate(labels(&[600; 40], &[])).line.expect("calibrated");
        let json = serde_json::to_string(&real).expect("written");
        assert_eq!(json, r#"{"line":550,"lowest_kept":600,"kept":40}"#);
        assert_eq!(serde_json::from_str::<Calibrated>(&json).ok(), Some(real));
    }

    #[test]
    fn once_acting_one_in_twenty_below_the_line_still_goes_the_slow_way() {
        let line = calibrate(labels(&[600; 40], &[])).line.expect("calibrated");
        let ways: Vec<Way> = (0..2000)
            .map(|i| way(Some(&line), &format!("item {i}"), 100))
            .collect();
        let sampled = ways.iter().filter(|w| **w == Way::Sampled).count();
        assert!((70..=130).contains(&sampled), "{sampled} of 2000 sampled");
        assert_eq!(
            ways.iter().filter(|w| **w == Way::SetAside).count(),
            2000 - sampled
        );
        // The same item is always the sample, and above the line nothing is set aside.
        assert_eq!(
            way(Some(&line), "item 7", 100),
            way(Some(&line), "item 7", 100)
        );
        assert_eq!(way(Some(&line), "item 7", 550), Way::Slow);
        assert_eq!(
            saving(&line, [100, 549, 550, 900]),
            Saving { below: 2, of: 4 }
        );
        assert_eq!(Saving { below: 1, of: 3 }.percent(), 33);
    }

    #[test]
    fn the_words_say_learning_until_calibrated_then_the_line_and_separation() {
        let c = calibrate(labels(&[900; 12], &[100; 30]));
        assert_eq!(
            c.words("passages"),
            "learning from your decisions: of the passages you labelled, you kept 12 and set aside 30; it scores a kept one above a set-aside one 100% of the time; it sets nothing aside until you have kept 40"
        );
        let c = calibrate(labels(&[300; 40], &[100, 200, 400]));
        assert_eq!(
            c.words("passages"),
            "calibrated on your decisions: its line is 0.250, 0.050 below the lowest of the 40 passages you kept; it scores a kept one above a set-aside one 67% of the time; 2 of the 3 you set aside are below it"
        );
        let mut low = vec![900; 45];
        low.push(20);
        assert_eq!(
            calibrate(labels(&low, &[])).words("passages"),
            "learning from your decisions: you kept one it scored 0.020, so no line would keep every one you kept, and it sets nothing aside"
        );
    }
}
