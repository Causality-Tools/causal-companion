//! Meeting transcripts in WebVTT (S151), read by this crate itself, no parser crate. Each utterance is a line,
//! `[00:14:32] Sam: …`, so a quote that runs across two cues is still found; every cue's time is kept beside
//! the text, so a span names the moment it was said (`00:14:32, Sam`).
//!
//! A meeting tool splits one person's utterance into cues, often mid-sentence, and may put another person's
//! cue inside it. Cues whose identifiers end `<n>-<m>` with the same `<n>` (as Microsoft Teams writes them)
//! are one utterance wherever they fall; without such identifiers, consecutive cues by the same speaker are
//! one, a line ending at a sentence's end once it has run a minute. Cue settings, styling, notes, styles and
//! regions are left out; an empty cue is skipped.

use crate::FileProblem;
use std::collections::HashMap;

/// One cue's place in a transcript: where its words begin, in characters from the start of the page (the
/// first cue of a line begins at the line), when it began, in whole seconds, and who spoke, where it says.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Cue {
    pub at: usize,
    pub seconds: u32,
    pub speaker: Option<String>,
}

/// A transcript as text, one utterance a line, with its cues in the order of the text.
pub(crate) struct Transcript {
    pub text: String,
    pub cues: Vec<Cue>,
}

/// A line of consecutive cues runs at least this long before a sentence's end breaks it.
const LINE_SECONDS: u32 = 60;

/// A cue's words by one speaker (a cue naming two voices gives two).
struct Piece {
    seconds: u32,
    speaker: Option<String>,
    words: String,
    utterance: Option<String>,
}

pub(crate) fn read(text: &str) -> Result<Transcript, FileProblem> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = text.split('\n');
    let signed = lines
        .next()
        .and_then(|l| l.strip_prefix("WEBVTT"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']));
    if !signed {
        return Err(FileProblem::Damaged {
            kind: "vtt".into(),
            why: "it does not begin with WEBVTT, so it is not a WebVTT transcript".into(),
        });
    }
    // The header runs to the first blank line; then blocks, each of consecutive lines.
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut in_header = true;
    let mut block: Vec<&str> = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            in_header = false;
            if !block.is_empty() {
                blocks.push(std::mem::take(&mut block));
            }
        } else if !in_header {
            block.push(line);
        }
    }
    if !block.is_empty() {
        blocks.push(block);
    }
    let pieces: Vec<Piece> = blocks.iter().flat_map(|b| cue(b)).collect();
    Ok(compose(pieces))
}

/// A block's pieces, if it is a cue: an optional identifier line, a timing line, then its payload.
fn cue(block: &[&str]) -> Vec<Piece> {
    let (id, timing, payload) = match block {
        [timing, payload @ ..] if timing.contains("-->") => (None, *timing, payload),
        [id, timing, payload @ ..] if timing.contains("-->") => (Some(*id), *timing, payload),
        _ => return Vec::new(), // a note, a style, a region, or no cue at all
    };
    let Some(seconds) = timing.split("-->").next().and_then(|t| time(t.trim())) else {
        return Vec::new();
    };
    let segments = voices(&payload.join("\n"));
    let utterance = (segments.len() == 1)
        .then(|| id.and_then(utterance_of))
        .flatten();
    segments
        .into_iter()
        .map(|(speaker, words)| Piece {
            seconds,
            speaker,
            words,
            utterance: utterance.clone(),
        })
        .collect()
}

/// The utterance a Teams cue identifier names: `<anything>/<n>-<m>` is utterance `<anything>/<n>`.
fn utterance_of(id: &str) -> Option<String> {
    let (stem, last) = id.trim().rsplit_once('/')?;
    let (n, m) = last.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(n) && digits(m)).then(|| format!("{stem}/{n}"))
}

/// A timestamp, `hh:mm:ss.ttt` or `mm:ss.ttt`, in whole seconds.
fn time(t: &str) -> Option<u32> {
    let whole = t.split(['.', ',']).next()?;
    let parts: Vec<u32> = whole
        .split(':')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [h, m, s] => Some(h * 3600 + m * 60 + s),
        [m, s] => Some(m * 60 + s),
        _ => None,
    }
}

/// A cue's payload as its speakers' words: a `<v Sam>` (or `<v.loud Sam>`) tag starts Sam's words, `</v>`
/// ends them; every other tag is dropped, the entities written out, and lines joined by spaces.
fn voices(payload: &str) -> Vec<(Option<String>, String)> {
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    let mut speaker: Option<String> = None;
    let mut words = String::new();
    let mut rest = payload;
    let mut flush = |speaker: &Option<String>, words: &mut String| {
        let text = entities(words);
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            out.push((speaker.clone(), text));
        }
        words.clear();
    };
    while let Some(open) = rest.find('<') {
        words.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            rest = &rest[open..];
            break;
        };
        let tag = &rest[open + 1..open + close];
        rest = &rest[open + close + 1..];
        let voice = tag
            .strip_prefix('v')
            .filter(|t| t.starts_with([' ', '.', '\t']))
            .map(|t| {
                t.split_once([' ', '\t'])
                    .map_or("", |(_, name)| name)
                    .trim()
            });
        if let Some(name) = voice {
            flush(&speaker, &mut words);
            speaker = (!name.is_empty()).then(|| name.to_string());
        } else if tag == "/v" {
            flush(&speaker, &mut words);
            speaker = None;
        }
    }
    words.push_str(rest);
    flush(&speaker, &mut words);
    out
}

fn entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&lrm;", "")
        .replace("&rlm;", "")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// `00:14:32`.
pub(crate) fn clock(seconds: u32) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// The pieces as lines, one utterance a line, each cue's place recorded.
fn compose(pieces: Vec<Piece>) -> Transcript {
    // Group into lines, in the order each line's first piece comes.
    let mut lines: Vec<Vec<Piece>> = Vec::new();
    let mut by_utterance: HashMap<(String, Option<String>), usize> = HashMap::new();
    for piece in pieces {
        if let Some(u) = &piece.utterance {
            let key = (u.clone(), piece.speaker.clone());
            if let Some(&i) = by_utterance.get(&key) {
                lines[i].push(piece);
            } else {
                by_utterance.insert(key, lines.len());
                lines.push(vec![piece]);
            }
            continue;
        }
        let joins = lines.last().is_some_and(|line| {
            let (first, last) = (&line[0], &line[line.len() - 1]);
            last.utterance.is_none()
                && last.speaker == piece.speaker
                && !(piece.seconds.saturating_sub(first.seconds) >= LINE_SECONDS
                    && last.words.ends_with(['.', '?', '!']))
        });
        match lines.last_mut() {
            Some(line) if joins => line.push(piece),
            _ => lines.push(vec![piece]),
        }
    }
    let mut text = String::new();
    let mut cues = Vec::new();
    let mut at = 0;
    let write = |s: &str, text: &mut String, at: &mut usize| {
        text.push_str(s);
        *at += s.chars().count();
    };
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            write("\n", &mut text, &mut at);
        }
        let head = &line[0];
        cues.push(Cue {
            at,
            seconds: head.seconds,
            speaker: head.speaker.clone(),
        });
        write(&format!("[{}] ", clock(head.seconds)), &mut text, &mut at);
        if let Some(name) = &head.speaker {
            write(&format!("{name}: "), &mut text, &mut at);
        }
        for (j, piece) in line.iter().enumerate() {
            if j > 0 {
                write(" ", &mut text, &mut at);
                cues.push(Cue {
                    at,
                    seconds: piece.seconds,
                    speaker: piece.speaker.clone(),
                });
            }
            write(&piece.words, &mut text, &mut at);
        }
    }
    Transcript { text, cues }
}

/// Where a span is in a transcript page, by its cues: `00:14:32, Sam`, `00:14:32` where no speaker is named,
/// or `00:14:32 to 00:15:10` for a span over several cues; the speaker is named when the span begins and ends in their words. `start` and
/// `last` (the span's last character) count from the page's start.
pub(crate) fn place(cues: &[Cue], start: usize, last: usize) -> Option<String> {
    let at = |offset: usize| {
        let i = cues.partition_point(|c| c.at <= offset);
        cues.get(i.saturating_sub(1))
    };
    let (first, end) = (at(start)?, at(last.max(start))?);
    let when = if first.seconds == end.seconds {
        clock(first.seconds)
    } else {
        format!("{} to {}", clock(first.seconds), clock(end.seconds))
    };
    Some(match (&first.speaker, first.speaker == end.speaker) {
        (Some(name), true) => format!("{when}, {name}"),
        _ => when,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEETING: &str = include_str!("../../../samples/vtt/meeting.vtt");

    fn find(t: &Transcript, quote: &str) -> Option<String> {
        let start = t.text[..t.text.find(quote).expect(quote)].chars().count();
        place(&t.cues, start, start + quote.chars().count() - 1)
    }

    #[test]
    fn each_utterance_is_a_line_with_its_time_and_speaker_and_settings_and_styling_are_left_out() {
        let t = read(MEETING).expect("read");
        assert_eq!(
            t.text,
            "[00:14:32] Sam Okafor: The display cases arrive on the twelfth, so the opening moves to the first of \
             May & not before.\n\
             [00:14:35] Ann Lee: Right.\n\
             [00:15:10] Ann Lee: Agreed, I will tell the volunteers."
        );
        assert_eq!(
            find(&t, "the first of May"),
            Some("00:14:36, Sam Okafor".into())
        );
        assert_eq!(
            find(&t, "the opening moves to the first"),
            Some("00:14:32 to 00:14:36, Sam Okafor".into())
        );
        assert_eq!(find(&t, "Right."), Some("00:14:35, Ann Lee".into()));
        assert_eq!(
            find(&t, "[00:15:10] Ann Lee: Agreed"),
            Some("00:15:10, Ann Lee".into())
        );
        assert_eq!(
            find(&t, "Right.\n[00:15:10] Ann Lee: Agreed"),
            Some("00:14:35 to 00:15:10, Ann Lee".into())
        );
    }

    #[test]
    fn cues_without_identifiers_join_while_one_speaker_talks_and_a_line_ends_at_a_sentence_after_a_minute()
     {
        let t = read(
            "\u{feff}WEBVTT\r\n\r\n00:01.000 --> 00:04.000\r\nwe start on the\r\n\r\n00:04.000 --> 00:09.500\r\n\
             first floor.\r\n\r\n01:05.000 --> 01:08.000\r\nThen the roof.\r\n\r\n01:09.000 --> 01:10.000\r\n\
             Then lunch.\r\n\r\n01:11.000 --> 01:12.000\r\n<v Sam>Two voices</v>\r\n<v Ann>in one cue</v>\r\n\r\n\
             01:13.000 --> 01:14.000\r\n<b> </b>\r\n",
        )
        .expect("read");
        assert_eq!(
            t.text,
            "[00:00:01] we start on the first floor.\n[00:01:05] Then the roof. Then lunch.\n\
             [00:01:11] Sam: Two voices\n[00:01:11] Ann: in one cue"
        );
        assert_eq!(find(&t, "first floor"), Some("00:00:04".into()));
        assert_eq!(
            find(&t, "the first floor"),
            Some("00:00:01 to 00:00:04".into())
        );
        assert_eq!(
            find(&t, "roof. Then lunch"),
            Some("00:01:05 to 00:01:09".into())
        );
        assert_eq!(
            find(&t, "Two voices\n[00:01:11] Ann"),
            Some("00:01:11".into())
        );
    }

    #[test]
    fn a_file_without_the_webvtt_header_is_named_unreadable_with_why() {
        for text in [
            "1\n00:00:01,000 --> 00:00:02,000\nAn SRT file.\n",
            "WEBVTTX\n",
            "",
        ] {
            let Err(FileProblem::Damaged { kind, why }) = read(text) else {
                panic!("{text:?} read");
            };
            assert_eq!(kind, "vtt");
            assert!(why.contains("does not begin with WEBVTT"), "{why}");
        }
    }
}
