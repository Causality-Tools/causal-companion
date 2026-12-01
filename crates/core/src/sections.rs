//! A step's prompt measured by section (S237): where its characters go, for timing a run. The prompt is
//! built in a fixed order ([`crate::run`]'s `render_prompt`), each section opening with its own words; this
//! finds those openings in that order and gives each section's size. A measure only: nothing reads it back.

/// Each section's name and the words it opens with, in the order the prompt holds them. A section a
/// prompt lacks is skipped.
const OPENINGS: [(&str, &str); 15] = [
    ("tools", "Tools you may call:\n"),
    ("skills", "Skills for this project ("),
    ("perspectives", "Answer from "),
    ("profile", "How the person asking likes work done ("),
    ("the person's pages", "How the work is done here ("),
    ("orientation", "What this project holds (orientation only"),
    (
        "lessons",
        "Lessons from earlier questions asked of this project (",
    ),
    ("plan", "Your plan: "),
    ("parts of the question", "Parts of the question:\n"),
    ("chat history", "Earlier in this chat"),
    ("open document", "The file open in front of the person"),
    ("task", "Task: "),
    (
        "material",
        "\nMaterial, each with its handle in square brackets:\n",
    ),
    ("parts' notes", "\nThe material was read in "),
    ("tool results", "\nWhat the tools showed:\n"),
];

/// The prompt's sections in order, each with its size in characters; what comes before the first
/// opening found is "other". The sizes add up to the prompt's.
pub fn prompt_sections(prompt: &str) -> Vec<(&'static str, usize)> {
    let mut found: Vec<(&'static str, usize)> = Vec::new();
    let mut from = 0;
    for (name, opening) in OPENINGS {
        // An opening counts only at the start of a line, and only after the section before it.
        let at = prompt[from..]
            .match_indices(opening)
            .map(|(i, _)| from + i)
            .find(|&i| opening.starts_with('\n') || i == 0 || prompt[..i].ends_with('\n'));
        if let Some(at) = at {
            found.push((name, at));
            from = at + opening.len();
        }
    }
    let mut sections = Vec::new();
    let first = found.first().map_or(prompt.len(), |(_, at)| *at);
    if first > 0 {
        sections.push(("other", prompt[..first].chars().count()));
    }
    for (i, (name, at)) in found.iter().enumerate() {
        let end = found.get(i + 1).map_or(prompt.len(), |(_, next)| *next);
        sections.push((*name, prompt[*at..end].chars().count()));
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_measured_by_section_and_the_sizes_add_up() {
        let prompt = "Tools you may call:\n- search\n\nYour plan: read the minutes\n\nThe file open in front of the person, their work in progress (never a source to cite):\nFile: Report.docx\n\nTask: Rewrite this\n\nMaterial, each with its handle in square brackets:\n[ev_1] The minutes say Task: none.\n\nWhat the tools showed:\nsearch: nothing\n\nTool rounds left: 2, at most 3 calls each.\n";
        let sections = prompt_sections(prompt);
        let names: Vec<&str> = sections.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            [
                "tools",
                "plan",
                "open document",
                "task",
                "material",
                "tool results"
            ]
        );
        assert_eq!(
            sections.iter().map(|(_, n)| n).sum::<usize>(),
            prompt.chars().count()
        );
        // "Task: " inside the material is the material's, not a second task.
        let material = sections.iter().find(|(n, _)| *n == "material").unwrap().1;
        assert!(material > "[ev_1] The minutes say Task: none.".len());
    }

    #[test]
    fn a_prompt_with_no_opening_is_all_other() {
        assert_eq!(prompt_sections("Read this."), [("other", 10)]);
    }
}
