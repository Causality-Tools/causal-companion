//! Why a model is called, and the trace of each call a command made (S398).
//!
//! Every chat request names its [`ChatPurpose`]: one of a fixed list, each with the standing reason it
//! goes to the chat model, so a map or an ask can show which tier did each step and a test can assert
//! the path it took (the wiki's The inversion page, its functional acceptance).
//! A System One call's purpose is the step it is asked for, as the cache keys it (S394).
//!
//! The list is the call-site ledger's (S403): a purpose added here gets its row on the wiki's
//! Call-site ledger page.

use serde::Serialize;

/// Why the chat model is called. Every chat request names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChatPurpose {
    /// A map's close reading of one part into things and links, each with its quote.
    ExtractPart,
    /// A map's summary of one changed document.
    SummariseDocument,
    /// A map's summaries of the folders, bottom up.
    SummariseFolders,
    /// A map's proposals of the folder's own relationship categories.
    ProposeCategories,
    /// A map's judgement of whether two events are one, where System One was unsure.
    JudgeSameEvents,
    /// A chapter's digest on the Wiki.
    WikiDigest,
    /// A page's overview on the Wiki.
    WikiOverview,
    /// An ask's brief for the writer, from everything found.
    Brief,
    /// Earlier turns summarised once the history passes the planner's room.
    CompactHistory,
    /// An ask's plan, where the pick cannot act.
    Plan,
    /// One part of a reading too long for the writer.
    ReadPart,
    /// The writer looking further with tools before it delivers.
    Investigate,
    /// The answer written.
    Write,
    /// The answer repaired where the verifier left claims unsupported.
    Repair,
    /// The support check splitting claims into facts.
    SplitClaims,
    /// The support check judging whether passages state a fact.
    JudgeFact,
    /// The support check rewriting or withdrawing a claim that failed.
    CorrectClaim,
    /// A skill's checklist, written at its first use.
    SkillChecklist,
    /// A delivered run reviewed for a lesson, with lesson writing on.
    ReviewRun,
    /// An improve pass's editor proposing a change.
    ImprovePropose,
    /// An improve pass's blind choice between answers.
    ImproveSelect,
    /// A host's chat model measured or checked.
    Measure,
}

impl ChatPurpose {
    /// Every purpose, in the ledger's order.
    pub const ALL: [ChatPurpose; 22] = [
        ChatPurpose::ExtractPart,
        ChatPurpose::SummariseDocument,
        ChatPurpose::SummariseFolders,
        ChatPurpose::ProposeCategories,
        ChatPurpose::JudgeSameEvents,
        ChatPurpose::WikiDigest,
        ChatPurpose::WikiOverview,
        ChatPurpose::Brief,
        ChatPurpose::CompactHistory,
        ChatPurpose::Plan,
        ChatPurpose::ReadPart,
        ChatPurpose::Investigate,
        ChatPurpose::Write,
        ChatPurpose::Repair,
        ChatPurpose::SplitClaims,
        ChatPurpose::JudgeFact,
        ChatPurpose::CorrectClaim,
        ChatPurpose::SkillChecklist,
        ChatPurpose::ReviewRun,
        ChatPurpose::ImprovePropose,
        ChatPurpose::ImproveSelect,
        ChatPurpose::Measure,
    ];

    /// Its name, as the trace and `--json` give it, such as `extract-part`.
    pub fn name(self) -> &'static str {
        match self {
            ChatPurpose::ExtractPart => "extract-part",
            ChatPurpose::SummariseDocument => "summarise-document",
            ChatPurpose::SummariseFolders => "summarise-folders",
            ChatPurpose::ProposeCategories => "propose-categories",
            ChatPurpose::JudgeSameEvents => "judge-same-events",
            ChatPurpose::WikiDigest => "wiki-digest",
            ChatPurpose::WikiOverview => "wiki-overview",
            ChatPurpose::Brief => "brief",
            ChatPurpose::CompactHistory => "compact-history",
            ChatPurpose::Plan => "plan",
            ChatPurpose::ReadPart => "read-part",
            ChatPurpose::Investigate => "investigate",
            ChatPurpose::Write => "write",
            ChatPurpose::Repair => "repair",
            ChatPurpose::SplitClaims => "split-claims",
            ChatPurpose::JudgeFact => "judge-fact",
            ChatPurpose::CorrectClaim => "correct-claim",
            ChatPurpose::SkillChecklist => "skill-checklist",
            ChatPurpose::ReviewRun => "review-run",
            ChatPurpose::ImprovePropose => "improve-propose",
            ChatPurpose::ImproveSelect => "improve-select",
            ChatPurpose::Measure => "measure",
        }
    }

    /// The standing reason it goes to the chat model today: what the ledger records as its present
    /// reason, until the inversion moves it.
    pub fn why(self) -> &'static str {
        match self {
            ChatPurpose::ExtractPart => {
                "a passage the skim found likely to state a relationship, in which code and the decision model found fewer than two things; or System One first is off"
            }
            ChatPurpose::SummariseDocument => "a document's summary is prose",
            ChatPurpose::SummariseFolders => "a folder's summary is prose",
            ChatPurpose::ProposeCategories => "a relationship no category names needs one proposed",
            ChatPurpose::JudgeSameEvents => "System One was unsure whether two events are one",
            ChatPurpose::WikiDigest => "a chapter's digest is prose",
            ChatPurpose::WikiOverview => "a page's overview is prose",
            ChatPurpose::Brief => "the writer's brief is written from what was found",
            ChatPurpose::CompactHistory => "the history passed the planner's room",
            ChatPurpose::Plan => "the pick could not act on the task",
            ChatPurpose::ReadPart => "the reading is longer than the writer reads at once",
            ChatPurpose::Investigate => "the writer may look further with tools",
            ChatPurpose::Write => "the answer is prose",
            ChatPurpose::Repair => "the verifier left claims unsupported",
            ChatPurpose::SplitClaims => "a claim's facts are split from its free text",
            ChatPurpose::JudgeFact => "System One did not rule the fact out",
            ChatPurpose::CorrectClaim => "a claim failed its check",
            ChatPurpose::SkillChecklist => "a skill's checklist is written at its first use",
            ChatPurpose::ReviewRun => "lesson writing is on",
            ChatPurpose::ImprovePropose => "an improve pass was asked for",
            ChatPurpose::ImproveSelect => "an improve pass was asked for",
            ChatPurpose::Measure => "a host's chat model is measured",
        }
    }
}

/// Which tier a traced call went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    /// The decision model.
    SystemOne,
    /// The chat model.
    Chat,
}

/// Where a traced call's answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answered {
    /// A reply saved before, from the cache.
    Cache,
    /// The host.
    Host,
    /// No answer: the call failed or was refused.
    Failed,
}

/// One model call as the trace keeps it (S398): its tier, role, purpose and model, where its answer
/// came from and, for a chat call, the standing reason it goes to the chat model. It holds no text of
/// the call, no address and no key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Traced {
    pub tier: Tier,
    /// A chat role's key, such as `extractor`, or `system-one`.
    pub role: String,
    /// A chat call's [`ChatPurpose`] name; a System One call's step, such as `skim` or `focus`.
    pub purpose: String,
    pub model: String,
    pub answered: Answered,
    /// For a chat call, [`ChatPurpose::why`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
}

impl Traced {
    pub(crate) fn chat(role: &str, purpose: ChatPurpose, model: &str, answered: Answered) -> Self {
        Self {
            tier: Tier::Chat,
            role: role.to_string(),
            purpose: purpose.name().to_string(),
            model: model.to_string(),
            answered,
            why: Some(purpose.why()),
        }
    }

    pub(crate) fn decision(role: &str, step: &str, model: &str, answered: Answered) -> Self {
        Self {
            tier: Tier::SystemOne,
            role: role.to_string(),
            purpose: step.to_string(),
            model: model.to_string(),
            answered,
            why: None,
        }
    }

    /// The call in a line of the person's words, such as "chat · extractor · extract-part · qwen ·
    /// from the host: a passage the skim found likely to state a relationship, ...".
    pub fn words(&self) -> String {
        let tier = match self.tier {
            Tier::SystemOne => "System One",
            Tier::Chat => "chat",
        };
        let from = match self.answered {
            Answered::Cache => "from the cache",
            Answered::Host => "from the host",
            Answered::Failed => "failed",
        };
        let mut s = format!(
            "{tier} · {} · {} · {} · {from}",
            self.role, self.purpose, self.model
        );
        if let Some(why) = self.why {
            s.push_str(": ");
            s.push_str(why);
        }
        s
    }
}
