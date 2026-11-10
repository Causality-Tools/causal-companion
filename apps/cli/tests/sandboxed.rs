//! `harness sandboxed` (S063): the command started as the sandbox's trampoline, which confines itself
//! through `sandbox_init` and becomes the child, never through the deprecated `sandbox-exec` command. The
//! app's own program does the same, through the same call at the top of its `main`.

use cc_sandbox::{Launch, Limits, Policy, Refusal, Sandbox};
use std::path::Path;
use std::time::Duration;

#[test]
fn the_harness_is_the_sandboxs_trampoline_and_an_add_on_in_it_is_refused_the_home_folder() {
    let root = std::env::temp_dir().join(format!("cc-cli-sandboxed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["home", "data", "code"] {
        std::fs::create_dir_all(root.join(dir)).expect("folders");
    }
    std::fs::write(root.join("home/secret.txt"), "the person's own").expect("secret");
    std::fs::write(root.join("code/tool.txt"), "the add-on's").expect("code");
    let sandbox = Sandbox::new(
        Launch {
            program: env!("CARGO_BIN_EXE_harness").into(),
            args: Vec::new(),
        },
        vec![root.join("home"), root.join("data")],
    );
    let add_on = Policy::AddOn {
        code: vec![root.join("code")],
        proxy: None,
    };
    let limits = Limits {
        time: Duration::from_secs(10),
        output: 64 * 1024,
    };
    let cat = |file: &str| {
        sandbox.run(
            &add_on,
            Path::new("/bin/cat"),
            &[root.join(file).into_os_string()],
            &root.join("data/scratch"),
            limits,
        )
    };
    if cfg!(target_os = "macos") {
        assert_eq!(sandbox.self_check(), Ok(()));
        let read = cat("code/tool.txt").expect("ran");
        assert_eq!(String::from_utf8_lossy(&read.stdout), "the add-on's");
        let refused = cat("home/secret.txt").expect("ran");
        assert!(refused.stdout.is_empty());
        assert!(
            matches!(&refused.refusals[..], [Refusal::Outside { path }] if path.ends_with("home/secret.txt")),
            "{:?}",
            refused.refusals
        );
    } else {
        assert!(sandbox.off().is_some());
        assert!(cat("code/tool.txt").is_err(), "an add-on stays off");
    }
    let _ = std::fs::remove_dir_all(&root);
}
