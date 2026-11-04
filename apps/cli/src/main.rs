//! `harness`: the headless command, built on the same crates as the app (ADR 0050). Only a person's run
//! reaches the system keychain; tests call `cc_cli::run` with a mock.

use std::process::ExitCode;

fn main() -> ExitCode {
    let keychain = cc_keychain::system_keychain();
    let env = cc_cli::Env {
        keychain: keychain.as_ref(),
        default_data_dir: cc_cli::default_data_dir(),
    };
    let code = cc_cli::run(
        std::env::args_os(),
        &env,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    );
    ExitCode::from(code)
}
