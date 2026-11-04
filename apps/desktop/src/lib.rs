//! The Causal Companion app: the composition root. It wires the crates together and hands the window
//! only the typed commands, events and channels in `cc-ipc` (ADR 0044).

pub mod checks;
pub mod jobs;

use cc_catalogue::Catalogued;
use cc_ipc::{AppInfo, Checked, Failure, JobFrame};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::Manager;
use tauri::ipc::Channel;
use tauri_specta::{Builder, Event, collect_commands, collect_events};

/// Says what the app is.
#[tauri::command]
#[specta::specta]
fn app_info() -> AppInfo {
    AppInfo {
        name: "Causal Companion".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

/// Checks the app can write to its data folder; the window shows what was checked, or the failure.
#[tauri::command]
#[specta::specta]
fn check_data_folder(app: tauri::AppHandle) -> Result<Checked, Failure> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| Failure::from(checks::DataFolderError::NoFolder(e.to_string()).entry()))?;
    checks::data_folder(&dir).map_err(|e| e.entry().into())
}

/// Counts to `to`, a step every tenth of a second, streaming each over `on_frame`: the shape every long job
/// takes. Returns the job's id at once, for `cancel_job`.
#[tauri::command]
#[specta::specta]
fn start_count(
    to: u32,
    on_frame: Channel<JobFrame>,
    state: tauri::State<'_, Arc<jobs::Jobs>>,
) -> u32 {
    let jobs = state.inner().clone();
    let (id, cancel) = jobs.start();
    std::thread::spawn(move || {
        let pace = |_| {
            std::thread::sleep(jobs::STEP_LIMIT);
            Ok(())
        };
        jobs::run(
            id,
            &format!("counting to {to}"),
            to,
            &cancel,
            |f| on_frame.send(f).is_ok(),
            pace,
        );
        jobs.end(id);
    });
    id
}

/// Stops a running job within a second; its channel's last frame says "stopped". False if it had ended.
#[tauri::command]
#[specta::specta]
fn cancel_job(job: u32, state: tauri::State<'_, Arc<jobs::Jobs>>) -> bool {
    state.cancel(job)
}

/// Sent once the app's window is ready.
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, Event)]
pub struct Ready {
    pub version: String,
}

/// The typed IPC surface: every command and event the window may use.
pub fn ipc() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .commands(collect_commands![
            app_info,
            check_data_folder,
            start_count,
            cancel_job
        ])
        .events(collect_events![Ready])
        // The views' types, exported ahead of the commands that will carry them (Phase 2), so the
        // window can be built against them now.
        .typ::<cc_ipc::ProjectSummary>()
        .typ::<cc_ipc::HostView>()
        .typ::<cc_ipc::TurnFrame>()
        .typ::<cc_ipc::AnswerView>()
        .typ::<cc_ipc::GraphSlice>()
        .typ::<cc_ipc::CodexTree>()
        .typ::<cc_ipc::CodexPageView>()
        .typ::<cc_ipc::Failure>()
}

/// Writes the window's TypeScript, generated from the IPC surface, to `path`.
pub fn write_bindings(path: &std::path::Path) -> Result<(), String> {
    // The window makes a job's channel through the bindings too, so they stay its only way to the core.
    let ts = specta_typescript::Typescript::default()
        .header("export { Channel } from \"@tauri-apps/api/core\";");
    ipc()
        .export(ts, path)
        .map_err(|e| format!("could not generate the bindings: {e}"))
}

/// Whether the window may navigate to `url`: only its own origin, never an outside page (ADR 0044).
pub fn is_own_origin(url: &str) -> bool {
    const OWN: [&str; 3] = [
        "tauri://localhost",
        "http://tauri.localhost",
        "http://localhost:5173",
    ];
    OWN.iter().any(|origin| {
        url == *origin
            || url
                .strip_prefix(origin)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// Starts the app.
pub fn run() {
    let ipc = ipc();
    tauri::Builder::default()
        .manage(Arc::new(jobs::Jobs::default()))
        .invoke_handler(ipc.invoke_handler())
        .setup(move |app| {
            ipc.mount_events(app);
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                .title("Causal Companion")
                .inner_size(1280.0, 800.0)
                .min_inner_size(900.0, 600.0)
                .on_navigation(|url| is_own_origin(url.as_str()))
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| panic!("Causal Companion could not start: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_navigates_only_within_its_own_origin() {
        assert!(is_own_origin("tauri://localhost"));
        assert!(is_own_origin("tauri://localhost/index.html"));
        assert!(is_own_origin("http://tauri.localhost/"));
        assert!(!is_own_origin("https://example.com/"));
        assert!(!is_own_origin("http://localhost:5173.evil.example/"));
        assert!(!is_own_origin("tauri://localhost.evil/"));
        assert!(!is_own_origin("file:///etc/passwd"));
    }

    /// The content security policy refuses inline and outside scripts, outside connections and frames.
    #[test]
    fn the_csp_is_strict() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        let csp = &conf["app"]["security"]["csp"];
        let all = csp.to_string();
        assert!(!all.contains("unsafe-"), "no unsafe-* source: {all}");
        assert!(
            !all.contains("http://*") && !all.contains("https:") && !all.contains("'*'"),
            "no outside source: {all}"
        );
        assert_eq!(csp["script-src"], "'self'");
        assert_eq!(csp["object-src"], "'none'");
        assert_eq!(csp["frame-ancestors"], "'none'");
        assert_eq!(csp["connect-src"], "ipc: http://ipc.localhost");
        assert_eq!(csp["require-trusted-types-for"], "'script'");
        assert_eq!(conf["app"]["withGlobalTauri"], false);
    }

    /// The window's capability grants core defaults only: no file system, shell or HTTP plugin.
    #[test]
    fn the_capability_grants_no_plugins() {
        let cap: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/main.json")).expect("capability");
        let perms = cap["permissions"].as_array().expect("permissions");
        for p in perms {
            let p = p.as_str().unwrap_or_default();
            assert!(p.starts_with("core:"), "only core permissions: {p}");
        }
    }

    /// The window's bindings must match the Rust types. `UPDATE_BINDINGS=1 cargo test -p causal-companion`
    /// rewrites them; the gate fails until the window follows any change.
    #[test]
    fn bindings_are_current() {
        let path = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ui/src/bindings.ts"
        ));
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            write_bindings(path).expect("write bindings");
            return;
        }
        let fresh = std::env::temp_dir().join(format!("cc-bindings-{}.ts", std::process::id()));
        write_bindings(&fresh).expect("bindings");
        let generated = std::fs::read_to_string(&fresh).expect("read generated bindings");
        let _ = std::fs::remove_file(&fresh);
        let committed = std::fs::read_to_string(path).unwrap_or_default();
        assert!(
            committed == generated,
            "apps/ui/src/bindings.ts is out of date: run `UPDATE_BINDINGS=1 cargo test -p causal-companion bindings`"
        );
    }
}
