//! The words of Settings › Help (S429): what a person needs to start, and where to look when something fails.
//! They are the core's and travel with the app, so Help opens with no network; the window draws them as given.

use cc_ipc::HelpSectionView;

/// Each part's heading and its lines, in the order a new person meets them. A button or a tab is named as the
/// window names it: a test holds each name to the window's own text.
const SECTIONS: &[(&str, &[&str])] = &[
    (
        "What you need",
        &[
            "Two machines of yours to serve the models. Causal Companion is built, for now, for two NVIDIA DGX Sparks with 128 GB of memory each.",
            "One serves Decider v1.3, which makes the decisions: what to read, what caused what, which passages matter. The other serves a chat model, which writes.",
            "This computer runs the app itself, and needs neither model.",
        ],
    ),
    (
        "Set up the models",
        &[
            "In Settings, Models, give each machine's address and its API key if it has one, then choose “Add host”. A chat model is measured as it is added, which takes two or three minutes, once.",
            "Choose “Check models” to ask each one a question and see what answered.",
            "Search by meaning is optional, and best added before your first map. It is a download that runs on this computer.",
        ],
    ),
    (
        "Make a project",
        &[
            "Choose “New project…” and add the folder you work in. The app writes its Wiki there, in a folder called wiki.",
            "Choose who may read it. A Shared project may use the hosts on your own network and any you trust; a Private one only this computer and the hosts you trust.",
            "Then choose “Make the project”. A Word document to write in can wait until you want one.",
        ],
    ),
    (
        "The first map",
        &[
            "The first map reads the whole folder. It finds what happened, what caused it, who did it, when and where, and keeps the words each link rests on. Scanned pages are not read.",
            "“Carry on working” leaves it running, and “Stop” keeps what it has read so far. “Update map” later reads only what changed, and “Map again” maps it from scratch, keeping your own pages and answers.",
        ],
    ),
    (
        "Ask, and check the answer",
        &[
            "Type a question beside your document and choose “Ask”. Each claim carries a number: choose it to open the document at the words it rests on.",
            "“How this answer was made” lists the sources, what was read and which model answered. A claim its sources do not state is marked, so read that one with care.",
        ],
    ),
    (
        "Causes to check",
        &[
            "Where the app is not sure that one thing caused another, it asks you instead of drawing the link. The list is above the project's graph.",
            "Read the quote, then choose “It is a cause” or “It is not”. “Undo” takes an answer back.",
        ],
    ),
    (
        "When something fails",
        &[
            "The message says what went wrong and what to do next.",
            "If a model does not answer, see that its machine is on and can be reached from this computer, then choose “Check models” in Settings, Models.",
            "If a project will not use a host, see whether the project is Private and the host is trusted with Private projects.",
        ],
    ),
];

/// Help's parts, in order.
pub fn help() -> Vec<HelpSectionView> {
    SECTIONS
        .iter()
        .map(|(heading, lines)| HelpSectionView {
            heading: (*heading).into(),
            lines: lines.iter().map(|l| (*l).into()).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests;
