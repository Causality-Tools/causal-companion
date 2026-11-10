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
    // A pasted or piped secret (a host's API key): one line of standard input, asked for on a terminal.
    let read_secret = || -> std::io::Result<String> {
        use std::io::{BufRead, IsTerminal, Write};
        let stdin = std::io::stdin();
        if stdin.is_terminal() {
            eprint!("Paste the API key, then press Return: ");
            std::io::stderr().flush()?;
        }
        let mut line = String::new();
        stdin.lock().read_line(&mut line)?;
        Ok(line)
    };
    let env = cc_cli::Env {
        keychain: keychain.as_ref(),
        default_data_dir: cc_cli::default_data_dir(),
        read_secret: &read_secret,
        parse_in_worker: true,
    };
    let code = cc_cli::run(
        args,
        &env,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    );
    ExitCode::from(code)
}
