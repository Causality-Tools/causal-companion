//! The opened data folder, held on its own thread. The host registry's futures are not `Send`, so one
//! thread owns the `cc_app::App` and a current-thread runtime, and commands hand it work and await the
//! answer. A second thread, the reader, holds its own connection to the person's file and answers the
//! views' reads (projects, graph, Codex, documents), so a long job on the core's thread never makes them
//! wait: a project the job holds is shared with the reader (the store's same-holder lock). A third, the
//! asker, holds a twin of the app with connections of its own ([`cc_app::App::twin_with_own_connections`])
//! and runs the person's questions, so a question is answered over what is read so far while a map goes
//! on (S044). Its connections are its own because a kept connection is driven by the runtime that opened
//! it, and each of these runtimes runs only while its thread waits on it: a call that took up a
//! connection the other thread had kept would wait until that thread's next call.
//! Tauri-free, so it can move to the shared wiring in Phase 2.

use cc_app::App;
use cc_catalogue::{Catalogued, Entry};
use cc_ipc::Failure;
use cc_store::{PersonStore, ProjectEntry, ProjectStore};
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

/// The reader's own connection to the person's file, and the holder its project locks are taken for.
pub struct Reader {
    person: PersonStore,
    holder: &'static str,
    /// The app's in-app models, so what is said about them is read beside a long job (S017).
    models: cc_app::Embedding,
    /// The app's sandbox, so whether it holds is read beside a long job (S063).
    sandbox: std::sync::Arc<cc_sandbox::Sandbox>,
    /// The app's modules, so they are listed beside a long job (S117).
    modules: cc_app::modules::Modules,
    /// What this session's mirrors into the workspace folder said, read and dismissed beside a long
    /// job (S058).
    mirror_notes: cc_app::MirrorNotes,
}

impl Reader {
    pub fn person(&self) -> &PersonStore {
        &self.person
    }

    /// The app's in-app models and their worker.
    pub fn in_app_models(&self) -> &cc_app::InAppModels {
        &self.models
    }

    /// The sandbox every child process runs in.
    pub fn sandbox(&self) -> &cc_sandbox::Sandbox {
        &self.sandbox
    }

    /// The modules the app works with: carried, added to the data folder, and compiled in (S117).
    pub fn modules(&self) -> &cc_app::modules::Modules {
        &self.modules
    }

    /// What this session's mirrors into the workspace folder said (S058).
    pub fn mirror_notes(&self) -> &cc_app::MirrorNotes {
        &self.mirror_notes
    }

    /// The name this process writes into a project's lock.
    pub fn holder(&self) -> &'static str {
        self.holder
    }

    /// The projects, in the order made.
    pub fn projects(&self) -> Result<Vec<ProjectEntry>, Failure> {
        self.person.projects().map_err(|e| e.entry().into())
    }

    /// Opens a project for reading, sharing the lock if a job of this app holds it.
    pub fn open_project(&self, id: &str) -> Result<ProjectStore, cc_store::StoreError> {
        self.person.open_project(id, self.holder)
    }
}

type ReadWork = Box<dyn FnOnce(Result<&Reader, &Failure>) + Send>;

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
    read_tx: mpsc::Sender<ReadWork>,
    ask_tx: mpsc::Sender<Work>,
    /// The hosts lane (S322): a twin with connections of its own that asks the model hosts, so a host
    /// that is down never holds the core's thread, and Settings' other sections never wait on one.
    hosts_tx: mpsc::Sender<Work>,
    /// The app's own tailnet connection, kept once the data folder is open, so its state is read
    /// without a turn on any thread (S322).
    tailnet: std::sync::Arc<std::sync::OnceLock<cc_app::Tailnet>>,
}

impl Core {
    /// Starts the core's thread and opens the data folder on it with `open`. A failure to open is kept
    /// and returned by every call, so the window shows it where the person meets it.
    pub fn start(open: impl FnOnce() -> Result<App, Failure> + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Work>();
        let (read_tx, read_rx) = mpsc::channel::<ReadWork>();
        let (ask_tx, ask_rx) = mpsc::channel::<Work>();
        let (person_tx, person_rx) = mpsc::channel::<Result<Reader, Failure>>();
        let (twin_tx, twin_rx) = mpsc::channel::<Result<App, Failure>>();
        let (hosts_tx, hosts_rx) = mpsc::channel::<Work>();
        let (hosts_twin_tx, hosts_twin_rx) = mpsc::channel::<Result<App, Failure>>();
        let tailnet = std::sync::Arc::new(std::sync::OnceLock::new());
        let tailnet_kept = tailnet.clone();
        std::thread::spawn(move || {
            let opened = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| Failure::from(CoreError::NoRuntime(e.to_string()).entry()))
                .and_then(|rt| open().map(|app| Opened { app, rt }));
            let reader = match &opened {
                Ok(o) => o
                    .app
                    .person()
                    .reopen()
                    .map(|person| Reader {
                        person,
                        holder: o.app.holder(),
                        models: o.app.in_app_models(),
                        sandbox: o.app.sandbox(),
                        modules: o.app.modules().clone(),
                        mirror_notes: o.app.mirror_notes(),
                    })
                    .map_err(|e| Failure::from(e.entry())),
                Err(f) => Err(f.clone()),
            };
            let _ = person_tx.send(reader);
            let twin = match &opened {
                Ok(o) => o
                    .app
                    .twin_with_own_connections()
                    .map_err(|e| Failure::from(e.entry())),
                Err(f) => Err(f.clone()),
            };
            let _ = twin_tx.send(twin);
            let hosts_twin = match &opened {
                Ok(o) => {
                    let _ = tailnet_kept.set(o.app.tailnet());
                    o.app
                        .twin_with_own_connections()
                        .map_err(|e| Failure::from(e.entry()))
                }
                Err(f) => Err(f.clone()),
            };
            let _ = hosts_twin_tx.send(hosts_twin);
            for work in rx {
                work(opened.as_ref());
            }
        });
        std::thread::spawn(move || {
            let opened = twin_rx
                .recv()
                .unwrap_or_else(|_| Err(Failure::from(CoreError::Gone.entry())))
                .and_then(|app| {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map(|rt| Opened { app, rt })
                        .map_err(|e| Failure::from(CoreError::NoRuntime(e.to_string()).entry()))
                });
            for work in ask_rx {
                work(opened.as_ref());
            }
        });
        std::thread::spawn(move || {
            let opened = hosts_twin_rx
                .recv()
                .unwrap_or_else(|_| Err(Failure::from(CoreError::Gone.entry())))
                .and_then(|app| {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map(|rt| Opened { app, rt })
                        .map_err(|e| Failure::from(CoreError::NoRuntime(e.to_string()).entry()))
                });
            for work in hosts_rx {
                work(opened.as_ref());
            }
        });
        std::thread::spawn(move || {
            let reader = person_rx
                .recv()
                .unwrap_or_else(|_| Err(Failure::from(CoreError::Gone.entry())));
            for work in read_rx {
                work(reader.as_ref());
            }
        });
        Self {
            tx,
            read_tx,
            ask_tx,
            hosts_tx,
            tailnet,
        }
    }

    /// Runs `f` on the hosts lane (S322), with a twin of the app that asks the model hosts on its own
    /// thread, runtime and connections: whatever a host takes, the core's thread is not held.
    pub async fn host_call<T: Send + 'static>(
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
        self.hosts_tx
            .send(work)
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?;
        orx.await
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?
    }

    /// The app's own tailnet connection, once the data folder is open (S322).
    pub fn tailnet(&self) -> Option<cc_app::Tailnet> {
        self.tailnet.get().cloned()
    }

    /// Runs `f` on the asker's thread with the app's twin, its own runtime and its own connections, beside
    /// any long job on the core's: the person's questions (S044).
    pub async fn ask_call<T: Send + 'static>(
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
        self.ask_tx
            .send(work)
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?;
        orx.await
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?
    }

    /// Runs `f` on the reader's thread with its own connection, beside any long job on the core's.
    pub async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Reader) -> Result<T, Failure> + Send + 'static,
    ) -> Result<T, Failure> {
        let (otx, orx) = tokio::sync::oneshot::channel();
        let work: ReadWork = Box::new(move |reader| {
            let answer = match reader {
                Ok(r) => f(r),
                Err(failure) => Err(failure.clone()),
            };
            let _ = otx.send(answer);
        });
        self.read_tx
            .send(work)
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?;
        orx.await
            .map_err(|_| Failure::from(CoreError::Gone.entry()))?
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
