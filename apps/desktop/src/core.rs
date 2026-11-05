//! The opened data folder, held on its own thread. The store's connections and the host registry's futures
//! are not `Send`, so one thread owns the `cc_app::App` and a current-thread runtime, and commands hand it
//! work and await the answer. Tauri-free, so it can move to the shared wiring in Phase 2.

use cc_app::App;
use cc_catalogue::{Catalogued, Entry};
use cc_ipc::Failure;
use std::sync::mpsc;
use tokio::runtime::Runtime;

/// The name the app writes into a project's lock, so whoever is refused is told who holds it.
pub const HOLDER: &str = "the Causal Companion app";

/// The app opened on the core's thread, with the runtime its futures run on.
struct Opened {
    app: App,
    rt: Runtime,
}

type Work = Box<dyn FnOnce(Result<&Opened, &Failure>) + Send>;

/// Why the core could not take the work. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// The core's thread has ended, so nothing can be done until the app restarts.
    Gone,
    /// The core's runtime could not start.
    NoRuntime(String),
}

impl Catalogued for CoreError {
    fn entry(&self) -> Entry {
        match self {
            CoreError::Gone => Entry::new(
                "desktop/core-gone",
                "The part of the app that holds your data has stopped.",
                "Restart the app.",
            ),
            CoreError::NoRuntime(why) => Entry::new(
                "desktop/no-runtime",
                format!("The app could not start its worker ({why})."),
                "Restart the app; if it happens again, report it with what you were doing.",
            ),
        }
    }
}

/// A handle to the core's thread. Cloning shares the thread.
#[derive(Clone)]
pub struct Core {
    tx: mpsc::Sender<Work>,
}

impl Core {
    /// Starts the core's thread and opens the data folder on it with `open`. A failure to open is kept
    /// and returned by every call, so the window shows it where the person meets it.
    pub fn start(open: impl FnOnce() -> Result<App, Failure> + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Work>();
        std::thread::spawn(move || {
            let opened = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| Failure::from(CoreError::NoRuntime(e.to_string()).entry()))
                .and_then(|rt| open().map(|app| Opened { app, rt }));
            for work in rx {
                work(opened.as_ref());
            }
        });
        Self { tx }
    }

    /// Runs `f` on the core's thread with the opened app and its runtime, and returns its answer.
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&App, &Runtime) -> Result<T, Failure> + Send + 'static,
    ) -> Result<T, Failure> {
        let (otx, orx) = tokio::sync::oneshot::channel();
        let work: Work = Box::new(move |opened| {
            let answer = match opened {
                Ok(o) => f(&o.app, &o.rt),
                Err(failure) => Err(failure.clone()),
            };
            let _ = otx.send(answer);
        });
        self.tx
            .send(work)
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?;
        orx.await
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?
    }
}
