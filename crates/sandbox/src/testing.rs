//! What other crates' tests need of a process, made here, the only crate that starts one (S318). Behind the
//! `test-support` feature, which only a dev-dependency switches on.

use std::path::Path;

/// Makes a named pipe at `path` with the system's `mkfifo`, for a test that a reader never waits on one.
#[cfg(unix)]
pub fn make_fifo(path: &Path) -> std::io::Result<()> {
    let status = std::process::Command::new("mkfifo").arg(path).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("mkfifo ended with {status}")))
    }
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn a_named_pipe_is_made_where_asked() {
        use std::os::unix::fs::FileTypeExt;
        let dir = std::env::temp_dir().join(format!("cc-sandbox-fifo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let p = dir.join("pipe");
        let _ = std::fs::remove_file(&p);
        super::make_fifo(&p).expect("made");
        assert!(std::fs::metadata(&p).expect("there").file_type().is_fifo());
        assert!(
            super::make_fifo(&p).is_err(),
            "not over a file already there"
        );
        std::fs::remove_dir_all(&dir).expect("cleared");
    }
}
