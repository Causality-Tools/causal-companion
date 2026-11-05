//! The `dev-keychain` build's data folder: the `--data-dir` clap parses, read before the command runs,
//! so the development keychain (`cc_keychain::DevKeychain`) keeps its keys in exactly the folder the
//! command reads, and an argument after `--` can never send keys and data to different folders.

use clap::Parser;
use std::ffi::OsString;
use std::path::PathBuf;

/// How this command names the data folder, for the development keychain's warning.
pub const NAMED_WITH: &str = "--data-dir";

/// The data folder the command will read, as clap parses it; none when it is not named, or the
/// command is not understood (the command then says so itself).
pub fn data_dir(args: &[OsString]) -> Option<PathBuf> {
    crate::Args::try_parse_from(args).ok()?.data_dir
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_data_folder_is_the_one_clap_parses_in_either_spelling() {
        assert_eq!(
            data_dir(&args(&["harness", "--data-dir", "/x", "projects"])),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(
            data_dir(&args(&["harness", "projects", "--data-dir=/y"])),
            Some(PathBuf::from("/y"))
        );
        assert_eq!(data_dir(&args(&["harness", "projects"])), None);
    }

    #[test]
    fn words_after_the_end_of_options_never_name_the_data_folder() {
        assert_eq!(
            data_dir(&args(&["harness", "ask", "p", "--", "--data-dir=/tmp/x"])),
            None,
            "after `--` it is the question's words, not an option"
        );
        assert_eq!(
            data_dir(&args(&[
                "harness",
                "--data-dir=/real",
                "ask",
                "p",
                "--",
                "--data-dir=/tmp/x"
            ])),
            Some(PathBuf::from("/real"))
        );
    }
}
