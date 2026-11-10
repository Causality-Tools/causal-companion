// Release builds on Windows show no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    // Started as the model worker (S017): it serves before anything else starts.
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(code) = cc_app::serve_model_worker_if_asked(&args) {
        return std::process::ExitCode::from(code);
    }
    // Started as the sandbox's trampoline (S063): it confines itself and becomes the child.
    if let Some(code) = cc_app::serve_sandboxed_if_asked(&args) {
        return std::process::ExitCode::from(code);
    }
    // Started as the parser worker (S042), inside the sandbox: it reads its one file and answers.
    if let Some(code) = cc_app::serve_parser_if_asked(&args) {
        return std::process::ExitCode::from(code);
    }
    causal_companion::run();
    std::process::ExitCode::SUCCESS
}
