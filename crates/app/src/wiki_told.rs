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

/// The plan as a map works through it: which page is which, and how many it is through with. The
/// plan grows (S300): a document's two pages join it as the document is read, the rest at the Wiki's
/// step. A page keeps its number as it grows, and a page already through is not counted again.
pub(crate) struct Telling {
    plan: std::cell::RefCell<Vec<PagePlanned>>,
    through: std::cell::RefCell<std::collections::HashSet<String>>,
    written_now: std::cell::RefCell<std::collections::HashSet<String>>,
    done: std::cell::Cell<usize>,
    written: std::cell::Cell<usize>,
}

impl Telling {
    pub(crate) fn of(plan: Vec<PagePlanned>) -> Self {
        Telling {
            plan: std::cell::RefCell::new(plan),
            through: Default::default(),
            written_now: Default::default(),
            done: std::cell::Cell::new(0),
            written: std::cell::Cell::new(0),
        }
    }

    /// The plan as it stands.
    pub(crate) fn plan(&self) -> Vec<PagePlanned> {
        self.plan.borrow().clone()
    }

    /// Adds the pages the plan does not hold yet, after those it does; whether any was added.
    pub(crate) fn grow(&self, pages: impl IntoIterator<Item = PagePlanned>) -> bool {
        let mut plan = self.plan.borrow_mut();
        let before = plan.len();
        for page in pages {
            if !plan.iter().any(|p| p.path == page.path) {
                plan.push(page);
            }
        }
        plan.len() > before
    }

    /// The pages the map is through with so far, written or not.
    pub(crate) fn done(&self) -> usize {
        self.done.get()
    }

    /// The pages written so far.
    pub(crate) fn written(&self) -> usize {
        self.written.get()
    }

    /// Whether the page at `path` was told written already.
    pub(crate) fn was_written(&self, path: &str) -> bool {
        self.written_now.borrow().contains(path)
    }

    /// A page of the plan in `state`, counted as done once it is no longer being written. A path
    /// the plan does not hold gives nothing: only what was planned is told. A page already through
    /// is told again but not counted twice.
    pub(crate) fn page(&self, path: &str, state: PageState) -> Option<PageTold> {
        let plan = self.plan.borrow();
        let at = plan.iter().position(|p| p.path == path)?;
        if state != PageState::Writing && self.through.borrow_mut().insert(path.to_string()) {
            self.done.set(self.done.get() + 1);
            if state == PageState::Written {
                self.written.set(self.written.get() + 1);
                self.written_now.borrow_mut().insert(path.to_string());
            }
        }
        Some(PageTold {
            path: path.to_string(),
            title: plan[at].title.clone(),
            state,
            number: at + 1,
            done: self.done.get(),
            written: self.written.get(),
            total: plan.len(),
        })
    }
}

/// What a writer of pages tells as it goes: the page's path and where it is.
pub(crate) type Told<'a> = &'a dyn Fn(&str, PageState);

/// A telling nobody listens to.
pub(crate) fn untold(_: &str, _: PageState) {}
