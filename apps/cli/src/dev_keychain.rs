//! The `dev-keychain` build's data folder: read from `--data-dir` before the command is parsed, so the
//! development keychain (`cc_keychain::DevKeychain`) can keep its keys there.

use std::ffi::OsString;
use std::path::PathBuf;

/// How this command names the data folder, for the development keychain's warning.
pub const NAMED_WITH: &str = "--data-dir";

/// The folder named with `--data-dir FOLDER` or `--data-dir=FOLDER`, read before the command is parsed.
pub fn data_dir_arg(args: &[OsString]) -> Option<PathBuf> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let s = a.to_string_lossy();
        if s == "--data-dir" {
            return it.next().map(PathBuf::from);
        }
        if let Some(v) = s.strip_prefix("--data-dir=") {
            return Some(PathBuf::from(v));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_folder_is_read_from_either_spelling() {
        let args = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(
            data_dir_arg(&args(&["harness", "--data-dir", "/x", "projects"])),
            Some(PathBuf::from("/x"))
        );
        assert_eq!(
            data_dir_arg(&args(&["harness", "projects", "--data-dir=/y"])),
            Some(PathBuf::from("/y"))
        );
        assert_eq!(data_dir_arg(&args(&["harness", "projects"])), None);
    }
}
