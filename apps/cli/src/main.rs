//! `harness`: the headless command, built on the same crates as the app (ADR 0050). Only a person's run
//! reaches the system keychain; tests call `cc_cli::run` with a mock. A build with the `dev-keychain`
//! feature keeps its keys in plain files in `--data-dir` instead, and says so on every run.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    #[cfg(feature = "dev-keychain")]
    let keychain: Box<dyn cc_keychain::Keychain> = {
        let kc = cc_keychain::DevKeychain::new(
            cc_cli::dev_keychain::data_dir_arg(&args).as_deref(),
            cc_cli::dev_keychain::NAMED_WITH,
        );
        eprintln!("{}", kc.warning());
        Box::new(kc)
    };
    #[cfg(not(feature = "dev-keychain"))]
    let keychain = cc_keychain::system_keychain();
    let env = cc_cli::Env {
        keychain: keychain.as_ref(),
        default_data_dir: cc_cli::default_data_dir(),
    };
    let code = cc_cli::run(
        args,
        &env,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    );
    ExitCode::from(code)
}
