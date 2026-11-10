//! The program in model mode (S017, ADR 0055): the app's own binary, and the `harness` command's, started
//! as `<program> model-worker --models <dir> ...` by [`crate::InAppModels`]. It puts itself in its sandbox
//! before it reads a request, then answers until it has been idle for five minutes or its input closes.

use cc_local_models::worker::{IDLE, MODE, MODELS, WorkerArgs, WorkerConfig, serve};
use std::ffi::OsString;

/// When `args` (the program's own, the program first) start it in model mode, serves as the model worker
/// and returns the code to exit with; none otherwise, and the program goes on as itself. Called before
/// anything else starts.
pub fn serve_model_worker_if_asked(args: &[OsString]) -> Option<u8> {
    if args.get(1).and_then(|a| a.to_str()) != Some(MODE) {
        return None;
    }
    let parsed = match WorkerArgs::parse(&args[2..]) {
        Ok(a) => a,
        Err(why) => {
            eprintln!("{MODE}: {why}");
            return Some(2);
        }
    };
    // Confined before anything is read; where the system refuses, it runs as a plain child and says so in
    // its status, which the app passes on.
    let unconfined = cc_sandbox::confine_model_worker(&parsed.models, parsed.data.as_deref()).err();
    let config = WorkerConfig {
        models: parsed.models,
        idle: IDLE,
        threads: parsed.threads,
        unconfined,
        manifests: MODELS,
    };
    let input = std::io::BufReader::new(std::io::stdin());
    match serve(input, std::io::stdout().lock(), &config) {
        Ok(_) => Some(0),
        Err(e) => {
            eprintln!("{MODE}: {e}");
            Some(1)
        }
    }
}
