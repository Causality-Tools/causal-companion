//! What a map tells of the Wiki as it writes it (S298, ADR 0116): the plan before its first call,
//! every page it will write with its title, its folder and whether it waits on a model, in the
//! order they are written; then each page as it is being written, written, or not written with why.

/// A page a map is about to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagePlanned {
    pub path: String,
    pub title: String,
    /// The folder of the Wiki's tree the page is shown under ([`cc_codex::tree_folder`]).
    pub folder: String,
    /// Whether the page waits on a model's call before it is written.
    pub waits: bool,
}

impl PagePlanned {
    pub(crate) fn of(path: impl Into<String>, title: impl Into<String>, waits: bool) -> Self {
        let path = path.into();
        PagePlanned {
            folder: cc_codex::tree_folder(&path).to_string(),
            path,
            title: title.into(),
            waits,
        }
    }
}

/// Where a planned page is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageState {
    /// Its material is ready and it is being written: a page that waits on a model is told so
    /// before its call.
    Writing,
    Written,
    /// What was to be written was not, with why, as a sentence of its own. A page of the wiki whose
    /// overview could not be had is kept with its facts and says so; a chapter's digest is left as
    /// it was.
    NotWritten(String),
}

/// One page of the plan, as the map gets to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageTold {
    pub path: String,
    pub title: String,
    pub state: PageState,
    /// The page's place in the order the map writes its pages, from 1.
    pub number: usize,
    /// The pages the map is through with so far, written or not.
    pub done: usize,
    /// The pages written so far: those it is through with, less the ones not written.
    pub written: usize,
    /// The pages of the plan.
    pub total: usize,
}

/// The plan as a map works through it: which page is which, and how many it is through with.
pub(crate) struct Telling {
    plan: Vec<PagePlanned>,
    done: std::cell::Cell<usize>,
    written: std::cell::Cell<usize>,
}

impl Telling {
    pub(crate) fn of(plan: Vec<PagePlanned>) -> Self {
        Telling {
            plan,
            done: std::cell::Cell::new(0),
            written: std::cell::Cell::new(0),
        }
    }

    pub(crate) fn plan(&self) -> &[PagePlanned] {
        &self.plan
    }

    /// The pages written so far.
    pub(crate) fn written(&self) -> usize {
        self.written.get()
    }

    /// A page of the plan in `state`, counted as done once it is no longer being written. A path
    /// the plan does not hold gives nothing: only what was planned is told.
    pub(crate) fn page(&self, path: &str, state: PageState) -> Option<PageTold> {
        let at = self.plan.iter().position(|p| p.path == path)?;
        if state != PageState::Writing {
            self.done.set(self.done.get() + 1);
        }
        if state == PageState::Written {
            self.written.set(self.written.get() + 1);
        }
        Some(PageTold {
            path: path.to_string(),
            title: self.plan[at].title.clone(),
            state,
            number: at + 1,
            done: self.done.get(),
            written: self.written.get(),
            total: self.plan.len(),
        })
    }
}

/// What a writer of pages tells as it goes: the page's path and where it is.
pub(crate) type Told<'a> = &'a dyn Fn(&str, PageState);

/// A telling nobody listens to.
pub(crate) fn untold(_: &str, _: PageState) {}
