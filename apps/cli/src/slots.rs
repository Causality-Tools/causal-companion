//! `harness slots` (S147): a response document's slots, listed before anything is written.
//!
//! The slots come from the office crate's rules ([`cc_office::find_slots`]). Whether a paragraph is a
//! question to answer is also put to System One, paragraph by paragraph, and its calls are set beside the
//! rules' so the two can be measured against a reading by hand before either decides alone. With a
//! document key, a template's sections are matched to the key's requirements by meaning, as the eval
//! matches a claim to a requirement.

use serde::Serialize;

/// The question System One is asked of each paragraph.
pub const SLOT_QUESTION: &str = "Is this paragraph a question or an instruction that the person filling in the document must answer?";

/// At or above this, System One calls a paragraph a question to answer.
pub const SLOT_YES: f64 = 0.5;

/// The paragraphs worth asking about: three to sixty words, not a placeholder.
pub fn askable(text: &str) -> bool {
    let n = text.split_whitespace().count();
    (3..=60).contains(&n) && !cc_office::is_placeholder(text)
}

/// System One's calls beside the rules', over the same paragraphs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuestionCheck {
    /// The decision model, and its host's address.
    pub model: String,
    pub paragraphs: usize,
    /// Paragraphs both call questions, and paragraphs both call not.
    pub both: usize,
    pub neither: usize,
    /// Paragraphs only the rules call questions, and only System One.
    pub rules_only: Vec<String>,
    pub system_one_only: Vec<String>,
}

/// Compares the rules' calls with System One's: `calls[i]` is (the paragraph's label, the rules' call,
/// System One's probability).
pub fn compare(model: String, calls: &[(String, bool, f64)]) -> QuestionCheck {
    let mut c = QuestionCheck {
        model,
        paragraphs: calls.len(),
        both: 0,
        neither: 0,
        rules_only: Vec::new(),
        system_one_only: Vec::new(),
    };
    for (label, rules, p) in calls {
        match (*rules, *p >= SLOT_YES) {
            (true, true) => c.both += 1,
            (false, false) => c.neither += 1,
            (true, false) => c.rules_only.push(label.clone()),
            (false, true) => c.system_one_only.push(label.clone()),
        }
    }
    c
}

/// A template's section and the key's requirements it answers, best first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectionMatch {
    pub section: String,
    /// (requirement number, probability), at the meaning check's line or above.
    pub requirements: Vec<(String, f64)>,
}

/// A template's sections with the requirements each answers, and the requirements no section answers.
pub type Matched = (Vec<SectionMatch>, Vec<String>);

/// Each section's requirements from `yes[s][r]`, and the requirements no section answers.
pub fn matches(
    sections: &[String],
    requirements: &[crate::eval::Requirement],
    yes: &[Vec<f64>],
) -> Matched {
    let mut out = Vec::new();
    let mut answered = std::collections::BTreeSet::new();
    for (s, ps) in sections.iter().zip(yes) {
        let mut found: Vec<(String, f64)> = requirements
            .iter()
            .zip(ps)
            .filter(|(_, p)| **p >= crate::eval::MEANING_LINE)
            .map(|(r, p)| (r.n.clone(), *p))
            .collect();
        found.sort_by(|a, b| b.1.total_cmp(&a.1));
        answered.extend(found.iter().map(|(n, _)| n.clone()));
        out.push(SectionMatch {
            section: s.clone(),
            requirements: found,
        });
    }
    let missing = requirements
        .iter()
        .filter(|r| !answered.contains(&r.n))
        .map(|r| r.n.clone())
        .collect();
    (out, missing)
}

/// The words of a section put to System One: its heading, then its body's first sixty words.
pub fn section_text(slot: &cc_office::Slot) -> String {
    let body: Vec<&str> = slot.existing.split_whitespace().take(60).collect();
    if body.is_empty() {
        slot.label.clone()
    } else {
        format!("{}: {}", slot.label, body.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_and_system_one_are_set_side_by_side() {
        let c = compare(
            "m".into(),
            &[
                ("Describe your approach.".into(), true, 0.9),
                ("Our approach is simple.".into(), false, 0.1),
                ("Give three references.".into(), true, 0.2),
                ("Your answer to the above.".into(), false, 0.7),
            ],
        );
        assert_eq!((c.paragraphs, c.both, c.neither), (4, 1, 1));
        assert_eq!(c.rules_only, ["Give three references."]);
        assert_eq!(c.system_one_only, ["Your answer to the above."]);
    }

    #[test]
    fn a_section_matches_the_requirements_it_answers_best_first() {
        let key = crate::eval::parse_key(
            "## Question\n\nQ\n\n## Requirements\n\n| n | requirement | file | quote |\n|---|---|---|---|\n\
             | 1 | Host it | f | host |\n| 2 | Name the team | f | team |\n| 3 | Say when | f | when |\n",
        )
        .unwrap();
        let (m, missing) = matches(
            &["1 Approach".into(), "2 Team".into()],
            &key.requirements,
            &[vec![0.4, 0.0, 0.8], vec![0.0, 0.9, 0.1]],
        );
        assert_eq!(m[0].requirements, [("3".into(), 0.8), ("1".into(), 0.4)]);
        assert_eq!(m[1].requirements, [("2".into(), 0.9)]);
        assert!(missing.is_empty());
        let (_, missing) = matches(
            &["1 Approach".into()],
            &key.requirements,
            &[vec![0.0, 0.1, 0.2]],
        );
        assert_eq!(missing, ["1", "2", "3"]);
    }

    #[test]
    fn short_words_and_placeholders_are_not_asked_about() {
        assert!(askable("Describe your approach to hosting."));
        assert!(!askable("Approach"));
        assert!(!askable("[Insert your response here]"));
    }
}
