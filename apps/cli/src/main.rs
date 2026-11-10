//! `harness`: the headless command, built on the same crates as the app (ADR 0050). Only a person's run
//! reaches the system keychain; tests call `cc_cli::run` with a mock. A build with the `dev-keychain`
//! feature keeps its keys in plain files in `--data-dir` instead, and says so on every run.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // Started as the model worker (S017): it serves before anything else starts.
    if let Some(code) = cc_app::serve_model_worker_if_asked(&args) {
        return ExitCode::from(code);
    }
    // Started as the sandbox's trampoline (S063): it confines itself and becomes the child.
    if let Some(code) = cc_app::serve_sandboxed_if_asked(&args) {
        return ExitCode::from(code);
    }
    // Started as the parser worker (S042), inside the sandbox: it reads its one file and answers.
    if let Some(code) = cc_app::serve_parser_if_asked(&args) {
        return ExitCode::from(code);
    }
    #[cfg(feature = "dev-keychain")]
    let keychain: Box<dyn cc_keychain::Keychain> = {
        let kc = cc_keychain::DevKeychain::new(
            cc_cli::dev_keychain::data_dir(&args).as_deref(),
            cc_cli::dev_keychain::NAMED_WITH,
        );
        eprintln!("{}", kc.warning());
        Box::new(kc)
    };
    #[cfg(not(feature = "dev-keychain"))]
    let keychain = cc_keychain::system_keychain();
    // The computer's hardware key wraps the data key where there is one (S106); a development build's
    // plain files are never wrapped.
    let hardware = if cfg!(feature = "dev-keychain") {
        None
    } else {
        cc_keychain::system_hardware_key()
    };
    let code = cc_cli::run_for_person(
        args,
        keychain.as_ref(),
        hardware.as_deref(),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    );
    ExitCode::from(code)
}
