//! Each project Shared or Private (S156, ADR 0083): every project is Shared unless the person marks it
//! Private. A Shared project's material is read as Confidential, by hosts on this computer, on a private
//! network or behind HTTPS; a Private project's only by this computer and the hosts trusted with Private.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Drawing-on-Projects.md (Levels) and
//! Product/Security/Sensitivity-and-Egress.md.

use cc_models::Sensitivity;
use serde::{Deserialize, Serialize};

/// How far a project's material may travel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sharing {
    /// The default: read as Confidential, its work shared with the person's other projects.
    #[default]
    Shared,
    /// The exception: read only by trusted hosts, and nothing of it leaves its own file.
    Private,
}

impl Sharing {
    /// The sharing a project's Private mark gives.
    pub fn of(private: bool) -> Self {
        if private {
            Sharing::Private
        } else {
            Sharing::Shared
        }
    }

    pub fn is_private(self) -> bool {
        self == Sharing::Private
    }

    /// The level its material is read at.
    pub fn level(self) -> Sensitivity {
        match self {
            Sharing::Shared => Sensitivity::Confidential,
            Sharing::Private => Sensitivity::Private,
        }
    }

    /// As the person sees it.
    pub fn words(self) -> &'static str {
        match self {
            Sharing::Shared => "Shared",
            Sharing::Private => "Private",
        }
    }

    /// The sharing with this key (`shared` or `private`), if there is one.
    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "shared" => Some(Sharing::Shared),
            "private" => Some(Sharing::Private),
            _ => None,
        }
    }

    /// What changes when `project` becomes this, said before it is saved: which hosts may read it,
    /// where its saved model replies go, whether what it learns may travel, whether what it knows
    /// is in the person-wide graph (S048), and what becomes of what its chat taught the profile (S104).
    pub fn change_words(self, project: &str) -> String {
        match self {
            Sharing::Private => format!(
                "{project} will be Private: only this computer and the hosts you trust with Private will read it, \
                 its saved model replies will stay in its own file and go when it is deleted, and nothing it \
                 learns will leave it. What it gave your person-wide graph will be taken out, with every \
                 join that rests on it, those you made yourself too. Preferences in your own words that \
                 its chat taught the app about you will be removed from About you."
            ),
            Sharing::Shared => format!(
                "{project} will be Shared: hosts on this computer, on your private network or behind HTTPS may \
                 read it, its saved model replies will join those your other projects share, so no call is made \
                 twice, and lessons it learns may help your other projects, with no names in them. The \
                 people, organisations and other things it knows will join your person-wide graph: now, \
                 or at its next map if its map is from an older version of the app. What is the same \
                 as something in your other projects is judged afresh at the next map of a Shared project."
            ),
        }
    }
}
