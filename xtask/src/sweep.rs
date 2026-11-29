//! The gate's first step (S328): the development build folder is kept small.
//!
//! Every compile leaves its object files (`*.rcgu.o`) in `target/debug/deps`, kept for debug
//! information, and nothing ever removes one a later compile no longer names. The folder reached 1.6
//! million files, and on macOS every test program launched from a folder that size stalled for 10 to
//! 50 seconds: a gate of four minutes took 82. So the gate first removes the object files no build has
//! written for [`KEPT`], and says what the folder holds. No build reads them back (a crate compiled
//! again writes its own), so nothing is compiled again for it; a library, a test program and every
//! other file stay.
//!
//! Specified on the wiki: Product/Code-Layout.md (The gate).

use std::path::Path;
use std::time::{Duration, SystemTime};

/// How long an object file no build has written is kept.
pub const KEPT: Duration = Duration::from_secs(3 * 24 * 60 * 60);

/// The files the folder may still hold after the step before the gate says so.
pub const TOO_MANY: usize = 200_000;

/// The object files a compile leaves beside what it builds.
const OBJECT: &str = ".rcgu.o";

/// What the step found and did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// The files the folder holds now, after the step.
    pub files: usize,
    /// The old object files removed.
    pub removed: usize,
    /// The old object files that could not be removed: counted and said, never a failure.
    pub not_removed: usize,
}

/// Removes the object files in `deps` last written more than [`KEPT`] before `now`. A folder that is
/// not there holds nothing, and a file whose age cannot be read is kept.
pub fn sweep(deps: &Path, now: SystemTime) -> Swept {
    let mut swept = Swept::default();
    let Ok(entries) = std::fs::read_dir(deps) else {
        return swept;
    };
    for entry in entries.flatten() {
        swept.files += 1;
        if !entry.file_name().to_string_lossy().ends_with(OBJECT) {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|written| now.duration_since(written).ok())
            .is_some_and(|age| age > KEPT);
        if !old {
            continue;
        }
        match std::fs::remove_file(entry.path()) {
            Ok(()) => {
                swept.removed += 1;
                swept.files -= 1;
            }
            Err(_) => swept.not_removed += 1,
        }
    }
    swept
}

/// What the step says, a line for each thing to know.
pub fn words(swept: &Swept) -> Vec<String> {
    let days = KEPT.as_secs() / (24 * 60 * 60);
    let mut lines = vec![format!(
        "{} files in target/debug/deps; {} object files older than {days} days removed",
        swept.files, swept.removed
    )];
    if swept.not_removed > 0 {
        lines.push(format!(
            "{} old object files could not be removed; the gate goes on",
            swept.not_removed
        ));
    }
    if swept.files > TOO_MANY {
        lines.push(format!(
            "still over {TOO_MANY} files, which slows every test program's start on macOS: \
             `cargo clean --profile dev` clears the folder (a full rebuild follows)"
        ));
    }
    lines
}

/// The step, in the gate and as `cargo xtask sweep`: it never fails.
pub fn build_folder(root: &Path) -> Result<(), String> {
    let swept = sweep(&root.join("target/debug/deps"), SystemTime::now());
    for line in words(&swept) {
        println!("   {line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::path::PathBuf;

    /// A scratch folder of this test's own, emptied first.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("cc-xtask-sweep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch folder");
        dir
    }

    /// A file last written `age` before `now`.
    fn file(dir: &Path, name: &str, now: SystemTime, age: Duration) {
        let f = File::create(dir.join(name)).expect("file");
        f.set_modified(now - age).expect("its time");
    }

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    #[test]
    fn an_old_object_goes_and_a_new_object_an_old_library_and_an_old_test_program_stay() {
        let dir = scratch("kinds");
        let now = SystemTime::now();
        file(&dir, "cc_graph-1a2b.3c4d.rcgu.o", now, 4 * DAY);
        file(&dir, "cc_graph-1a2b.5e6f.rcgu.o", now, DAY);
        file(&dir, "libcc_graph-1a2b.rlib", now, 30 * DAY);
        file(&dir, "cc_graph-1a2b", now, 30 * DAY);
        file(&dir, "cc_graph-1a2b.d", now, 30 * DAY);

        let swept = sweep(&dir, now);

        assert_eq!(
            swept,
            Swept {
                files: 4,
                removed: 1,
                not_removed: 0
            }
        );
        assert!(!dir.join("cc_graph-1a2b.3c4d.rcgu.o").exists());
        for kept in [
            "cc_graph-1a2b.5e6f.rcgu.o",
            "libcc_graph-1a2b.rlib",
            "cc_graph-1a2b",
            "cc_graph-1a2b.d",
        ] {
            assert!(dir.join(kept).exists(), "{kept} is kept");
        }
        assert_eq!(
            words(&swept),
            ["4 files in target/debug/deps; 1 object files older than 3 days removed"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_build_folder_is_no_fault() {
        let dir = scratch("none").join("not-there");
        assert_eq!(sweep(&dir, SystemTime::now()), Swept::default());
        assert_eq!(
            words(&Swept::default()),
            ["0 files in target/debug/deps; 0 object files older than 3 days removed"]
        );
    }

    #[test]
    fn a_folder_still_too_large_and_a_file_not_removed_are_said_and_the_gate_goes_on() {
        let lines = words(&Swept {
            files: TOO_MANY + 1,
            removed: 7,
            not_removed: 2,
        });
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[1],
            "2 old object files could not be removed; the gate goes on"
        );
        assert!(lines[2].starts_with("still over 200000 files"));
        assert!(lines[2].contains("`cargo clean --profile dev`"));
    }

    #[cfg(unix)]
    #[test]
    fn an_old_object_that_cannot_be_removed_is_counted_and_kept() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("locked");
        let now = SystemTime::now();
        file(&dir, "cc_graph-1a2b.3c4d.rcgu.o", now, 4 * DAY);
        // A folder nobody may write to refuses the removal.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("locked");

        let swept = sweep(&dir, now);

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("unlocked");
        assert_eq!(
            swept,
            Swept {
                files: 1,
                removed: 0,
                not_removed: 1
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
