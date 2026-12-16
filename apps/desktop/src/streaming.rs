//! What a model streams, as a person reads it while they wait (S430): its thinking as it comes, and of its
//! reply only the sentences. A run's model replies in a structure (a JSON Schema's), so its raw text is no
//! prose: the words are taken out of the fields that hold sentences, and the rest (steps, handles, tool
//! names and their arguments) is left out. Pieces are gathered for a tenth of a second, so the window is
//! not drawn again for every token. Nothing here is checked, kept or acted on: the answer is still the
//! run's own, once its sources are checked. Tauri-free.

use cc_core::Frame;
use cc_ipc::TurnFrame;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How long pieces are gathered before they are sent on.
const EVERY: Duration = Duration::from_millis(100);

/// The fields of a run's replies whose strings are sentences for a person: the plan's, the notes', and
/// the answer's, document's and result's.
const READ: [&str; 18] = [
    "approach",
    "look_for",
    "part",
    "queries",
    "why",
    "text",
    "words",
    "title",
    "heading",
    "paragraphs",
    "summary",
    "done",
    "missing",
    "caveats",
    "gaps",
    "goals",
    "decisions",
    "open",
];

/// A tool call's arguments: nothing in them is shown, whatever its field is called.
const ARGS: &str = "args";

/// One object or array the reply is inside of.
#[derive(Debug)]
struct Level {
    object: bool,
    /// The field being read: an array's is the one it is the value of.
    field: String,
    /// Whether the next string names a field.
    naming: bool,
    /// Inside a tool call's arguments.
    hidden: bool,
}

/// The string being read.
#[derive(Debug)]
enum Within {
    Name(String),
    Shown,
    Skipped,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Nothing but blanks so far.
    #[default]
    Unknown,
    /// Plain text, passed on as it is.
    Prose,
    Structured,
}

/// Takes the sentences out of a reply as it streams, a piece at a time, wherever a piece is cut.
#[derive(Debug, Default)]
pub struct Sentences {
    form: Form,
    levels: Vec<Level>,
    within: Option<Within>,
    /// After a backslash.
    escaped: bool,
    /// The digits of a `\u` escape so far.
    code: Option<String>,
    /// The first half of a character written as two escapes.
    high: Option<u32>,
    /// Whether a sentence was given, so the next starts on its own line.
    begun: bool,
}

impl Sentences {
    /// The words a person reads in the next piece of the reply.
    pub fn take(&mut self, piece: &str) -> String {
        let mut out = String::new();
        for c in piece.chars() {
            if self.form == Form::Unknown && !c.is_whitespace() {
                // A fence around the structure ("```json") is no prose either.
                self.form = match c {
                    '{' | '[' | '`' => Form::Structured,
                    _ => Form::Prose,
                };
            }
            match (self.form, &self.within) {
                (Form::Unknown, _) => {}
                (Form::Prose, _) => out.push(c),
                (Form::Structured, Some(_)) => self.string(c, &mut out),
                (Form::Structured, None) => self.structure(c, &mut out),
            }
        }
        out
    }

    /// A character outside any string.
    fn structure(&mut self, c: char, out: &mut String) {
        match c {
            '{' | '[' => {
                let (field, hidden) = self.levels.last().map_or((String::new(), false), |l| {
                    (l.field.clone(), l.hidden || l.field == ARGS)
                });
                self.levels.push(Level {
                    object: c == '{',
                    field,
                    naming: c == '{',
                    hidden,
                });
            }
            '}' | ']' => {
                self.levels.pop();
            }
            ',' => {
                if let Some(l) = self.levels.last_mut() {
                    l.naming = l.object;
                }
            }
            '"' => {
                let within = match self.levels.last() {
                    Some(l) if l.naming => Within::Name(String::new()),
                    Some(l) if !l.hidden && READ.contains(&l.field.as_str()) => Within::Shown,
                    _ => Within::Skipped,
                };
                if matches!(within, Within::Shown) {
                    if self.begun {
                        out.push('\n');
                    }
                    self.begun = true;
                }
                self.within = Some(within);
            }
            _ => {}
        }
    }

    /// A character inside a string.
    fn string(&mut self, c: char, out: &mut String) {
        if let Some(code) = &mut self.code {
            code.push(c);
            if code.len() < 4 {
                return;
            }
            let read = u32::from_str_radix(code, 16).unwrap_or(0xFFFD);
            self.code = None;
            match (self.high.take(), read) {
                (_, high @ 0xD800..=0xDBFF) => self.high = Some(high),
                (Some(high), low @ 0xDC00..=0xDFFF) => {
                    let whole = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                    self.put(char::from_u32(whole).unwrap_or('\u{FFFD}'), out);
                }
                (_, read) => self.put(char::from_u32(read).unwrap_or('\u{FFFD}'), out),
            }
            return;
        }
        if self.escaped {
            self.escaped = false;
            match c {
                'u' => self.code = Some(String::new()),
                'n' => self.put('\n', out),
                't' => self.put('\t', out),
                'r' | 'b' | 'f' => {}
                c => self.put(c, out),
            }
            return;
        }
        match c {
            '\\' => self.escaped = true,
            '"' => {
                if let Some(Within::Name(name)) = self.within.take()
                    && let Some(l) = self.levels.last_mut()
                {
                    l.field = name;
                    l.naming = false;
                }
            }
            c => self.put(c, out),
        }
    }

    fn put(&mut self, c: char, out: &mut String) {
        match &mut self.within {
            Some(Within::Name(name)) => name.push(c),
            Some(Within::Shown) => out.push(c),
            _ => {}
        }
    }
}

/// One model call's words, waiting to be sent.
#[derive(Debug, Default)]
struct Call {
    sentences: Sentences,
    waiting: String,
    tokens: u32,
    thinking: bool,
}

impl Call {
    fn send(&mut self, effect: u32) -> Option<TurnFrame> {
        if self.waiting.is_empty() && self.tokens == 0 {
            return None;
        }
        Some(TurnFrame::Token {
            effect,
            text: std::mem::take(&mut self.waiting),
            tokens: std::mem::take(&mut self.tokens),
            thinking: self.thinking.then_some(true),
        })
    }
}

/// A run's streamed pieces, gathered into the frames the window is sent.
#[derive(Debug, Default)]
pub struct Streaming {
    calls: BTreeMap<u32, Call>,
    sent: Option<Instant>,
}

impl Streaming {
    /// The next frame of the run, at `now`: a streamed piece is kept until its time comes, and the frames
    /// due are given, oldest call first. A frame that is no streamed piece is handed back, with
    /// everything still waiting, which goes before it.
    pub fn take(&mut self, frame: Frame, now: Instant) -> (Vec<TurnFrame>, Option<Frame>) {
        let (effect, text, thinking) = match frame {
            Frame::Token { effect, text } => (effect.0, text, false),
            Frame::Thinking { effect, text } => (effect.0, text, true),
            other => return (self.all(), Some(other)),
        };
        let mut due = Vec::new();
        let call = self.calls.entry(effect).or_default();
        if call.thinking != thinking {
            due.extend(call.send(effect));
            call.thinking = thinking;
            // Thinking after a reply had begun is the call asked again (S140): its reply starts over.
            if thinking {
                call.sentences = Sentences::default();
            }
        }
        if thinking {
            call.waiting.push_str(&text);
        } else {
            let words = call.sentences.take(&text);
            call.waiting.push_str(&words);
            call.tokens = call.tokens.saturating_add(1);
        }
        if self.sent.is_none_or(|at| now.duration_since(at) >= EVERY) {
            self.sent = Some(now);
            due.extend(self.all());
        }
        (due, None)
    }

    /// Everything still waiting.
    fn all(&mut self) -> Vec<TurnFrame> {
        self.calls
            .iter_mut()
            .filter_map(|(effect, call)| call.send(*effect))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::EffectId;

    /// What a person reads of a reply, streamed in pieces of `size` characters.
    fn read(reply: &str, size: usize) -> String {
        let chars: Vec<char> = reply.chars().collect();
        let mut s = Sentences::default();
        chars
            .chunks(size)
            .map(|p| s.take(&p.iter().collect::<String>()))
            .collect()
    }

    /// S430: of a structured reply only its sentences are read, each on its own line, the same wherever
    /// the stream is cut; its step, handles, parts by number and a tool's arguments never are.
    #[test]
    fn a_structured_reply_is_read_as_its_sentences() {
        let answer = r#"{"step":"final_answer","claims":[{"text":"The kiln \"failed\".\nTwice.","cites":["ev_1","N2"],"part":1},{"text":"Café 😀 closed {early}, [sic].","cites":[]}],"caveats":["One source only."],"gaps":[{"part":2,"words":"No date is given."}]}"#;
        let plan = r#" {"approach":"Find the cause.","look_for":["the kiln","the delay"],"lookups":[{"name":"search_project","args":{"query":"kiln","text":"hidden","deep":{"title":"hidden"}},"why":"what the documents say"}],"parts":[{"part":"Why","look_for":["causes"]}],"kind":"answer"}"#;
        for size in [1, 2, 3, 7, 1000] {
            assert_eq!(
                read(answer, size),
                "The kiln \"failed\".\nTwice.\nCafé 😀 closed {early}, [sic].\nOne source only.\nNo date is given.",
                "in pieces of {size}"
            );
            assert_eq!(
                read(plan, size),
                "Find the cause.\nthe kiln\nthe delay\nwhat the documents say\nWhy\ncauses",
                "in pieces of {size}"
            );
        }
        assert_eq!(read("```json\n{\"text\":\"Fenced.\"}\n```", 4), "Fenced.");
        assert_eq!(
            read("  Plain words, as they are.", 4),
            "Plain words, as they are."
        );
        // Cut short or badly made, it gives what it can and never fails.
        assert_eq!(read("{\"text\":\"Half a sen", 5), "Half a sen");
        assert_eq!(read("{}]{\"text\":\"\\uZZZZ\\ud83d!\"", 1), "\u{FFFD}!");
    }

    fn token(effect: u32, text: &str) -> Frame {
        Frame::Token {
            effect: EffectId(effect),
            text: text.into(),
        }
    }

    fn thinking(effect: u32, text: &str) -> Frame {
        Frame::Thinking {
            effect: EffectId(effect),
            text: text.into(),
        }
    }

    fn sent(effect: u32, text: &str, tokens: u32, thinking: Option<bool>) -> TurnFrame {
        TurnFrame::Token {
            effect,
            text: text.into(),
            tokens,
            thinking,
        }
    }

    /// S430: pieces are gathered for a tenth of a second, thinking apart from the reply and each call
    /// apart from the others, and everything waiting goes before the run's next frame.
    #[test]
    fn pieces_are_gathered_and_go_before_the_next_frame() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut s = Streaming::default();
        assert_eq!(
            s.take(thinking(1, "Let "), at(0)).0,
            [sent(1, "Let ", 0, Some(true))]
        );
        assert_eq!(s.take(thinking(1, "me "), at(20)).0, []);
        assert_eq!(s.take(thinking(1, "see."), at(40)).0, []);
        // The reply begins: the thinking before it is sent first, as thinking.
        assert_eq!(
            s.take(token(1, "{\"text\":\"It "), at(60)).0,
            [sent(1, "me see.", 0, Some(true))]
        );
        assert_eq!(s.take(token(2, "{\"text\":\"Other"), at(70)).0, []);
        assert_eq!(
            s.take(token(1, "was."), at(100)).0,
            [sent(1, "It was.", 2, None), sent(2, "Other", 1, None)]
        );
        assert_eq!(s.take(token(1, " So."), at(110)).0, []);
        let noted = Frame::Noted {
            words: "Set aside.".into(),
        };
        let (before, frame) = s.take(noted.clone(), at(120));
        assert_eq!(before, [sent(1, " So.", 1, None)]);
        assert_eq!(frame, Some(noted));
        // Asked again, the call thinks again, and its new reply is read from its start.
        assert_eq!(
            s.take(thinking(1, "Again."), at(300)).0,
            [sent(1, "Again.", 0, Some(true))]
        );
        assert_eq!(
            s.take(token(1, "{\"text\":\"New.\"}"), at(500)).0,
            [sent(1, "New.", 1, None)]
        );
    }
}
