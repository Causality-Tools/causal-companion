//! Where an add-on comes from, pinned (ADR 0037): a folder, a git URL with its commit, or a .zip archive
//! with its SHA-256. Anything else is refused in words, and so is a pin that could move, such as a branch.

use crate::ExtensionError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A pinned source, as the person gave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Source {
    /// A folder on this computer: its files, as they are, are what is shown and copied.
    Folder { path: PathBuf },
    /// A .zip archive, a file here or at a web address, with the SHA-256 it must have.
    Archive { at: ArchiveAt, sha256: String },
    /// A repository at one commit: accepted in shape, not yet fetched.
    Git { url: String, commit: String },
}

/// Where an archive is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ArchiveAt {
    File { path: PathBuf },
    Url { url: String },
}

const SHA256_MARK: &str = "#sha256:";

impl Source {
    /// Reads a source as the person types it: a folder's path, `<archive.zip>#sha256:<64 hex>` (a file or
    /// an `http`/`https` address), or `git+https://<repository>#<commit>`.
    pub fn parse(text: &str) -> Result<Source, ExtensionError> {
        let given = text.trim();
        let refuse = |why: &str| ExtensionError::NotASource {
            given: given.to_string(),
            why: why.to_string(),
        };
        if given.is_empty() {
            return Err(refuse("nothing was given"));
        }
        if let Some(rest) = given.strip_prefix("git+") {
            if !rest.starts_with("https://") {
                return Err(refuse("a repository is fetched over https only"));
            }
            let Some((url, pin)) = rest.rsplit_once('#') else {
                return Err(refuse(
                    "a repository needs the commit it is pinned to, after #",
                ));
            };
            if !is_hex(pin, 40) && !is_hex(pin, 64) {
                return Err(refuse(
                    "a branch, a tag or a short commit can move or be ambiguous; give the commit's full id",
                ));
            }
            if url.len() <= "https://".len() || url.contains(char::is_whitespace) {
                return Err(refuse("the repository's address is not complete"));
            }
            return Ok(Source::Git {
                url: url.to_string(),
                commit: pin.to_ascii_lowercase(),
            });
        }
        if let Some(i) = given.rfind(SHA256_MARK) {
            let (at, pin) = (&given[..i], &given[i + SHA256_MARK.len()..]);
            if !is_hex(pin, 64) {
                return Err(refuse("a SHA-256 is 64 hexadecimal characters"));
            }
            let sha256 = pin.to_ascii_lowercase();
            let lower = at.to_ascii_lowercase();
            if lower.starts_with("https://") || lower.starts_with("http://") {
                let path = lower.split(['?', '#']).next().unwrap_or_default();
                if !path.ends_with(".zip") {
                    return Err(refuse("only .zip archives are read"));
                }
                return Ok(Source::Archive {
                    at: ArchiveAt::Url {
                        url: at.to_string(),
                    },
                    sha256,
                });
            }
            if !lower.ends_with(".zip") {
                return Err(refuse("only .zip archives are read"));
            }
            let path = absolute(Path::new(at));
            if !path.is_file() {
                return Err(ExtensionError::NoSuchSource(path));
            }
            return Ok(Source::Archive {
                at: ArchiveAt::File { path },
                sha256,
            });
        }
        let lower = given.to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            return Err(refuse(
                "a web address is pinned by the archive's SHA-256 (…#sha256:<64 hex>), or a repository by its commit (git+https://…#<commit>)",
            ));
        }
        if given.contains('#') && !Path::new(given).exists() {
            return Err(refuse(
                "the only pins read are #sha256:<64 hex> on an archive and #<commit> on a git URL",
            ));
        }
        let path = absolute(Path::new(given));
        if path.is_dir() {
            return Ok(Source::Folder { path });
        }
        if path.is_file() {
            return Err(refuse(if lower.ends_with(".zip") {
                "an archive needs the SHA-256 it must have, after #sha256:"
            } else {
                "it is neither a folder nor a .zip archive"
            }));
        }
        Err(ExtensionError::NoSuchSource(path))
    }

    /// The source in the words the dialog shows.
    pub fn words(&self) -> String {
        match self {
            Source::Folder { path } => format!("the folder {}", path.display()),
            Source::Archive {
                at: ArchiveAt::File { path },
                sha256,
            } => format!("the archive {} (SHA-256 {sha256})", path.display()),
            Source::Archive {
                at: ArchiveAt::Url { url },
                sha256,
            } => format!("the archive at {url} (SHA-256 {sha256})"),
            Source::Git { url, commit } => format!("{url} at commit {commit}"),
        }
    }
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::temp;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn refused(text: &str) -> String {
        match Source::parse(text) {
            Err(ExtensionError::NotASource { why, .. }) => why,
            other => panic!("{text} was not refused as a source: {other:?}"),
        }
    }

    #[test]
    fn a_folder_is_a_source() {
        let dir = temp("source-folder");
        assert_eq!(
            Source::parse(dir.to_str().unwrap()).unwrap(),
            Source::Folder { path: dir.clone() }
        );
    }

    #[test]
    fn a_git_url_pinned_to_a_full_commit_is_a_source() {
        let s = Source::parse(&format!("git+https://example.org/a/b.git#{COMMIT}")).unwrap();
        assert_eq!(
            s,
            Source::Git {
                url: "https://example.org/a/b.git".into(),
                commit: COMMIT.into()
            }
        );
        let upper = COMMIT.to_ascii_uppercase();
        let s = Source::parse(&format!("git+https://example.org/a/b.git#{upper}")).unwrap();
        assert!(matches!(s, Source::Git { commit, .. } if commit == COMMIT));
    }

    #[test]
    fn a_branch_a_tag_a_short_commit_or_no_pin_is_refused() {
        for text in [
            "git+https://example.org/a/b.git#main",
            "git+https://example.org/a/b.git#v1.2.0",
            "git+https://example.org/a/b.git#0123456",
        ] {
            assert!(refused(text).contains("can move"), "{text}");
        }
        assert!(refused("git+https://example.org/a/b.git").contains("commit"));
        assert!(refused(&format!("git+http://example.org/a.git#{COMMIT}")).contains("https"));
        assert!(refused(&format!("git+ssh://example.org/a.git#{COMMIT}")).contains("https"));
    }

    #[test]
    fn an_archive_with_its_sha256_is_a_source() {
        let dir = temp("source-archive");
        let zip = dir.join("addon.zip");
        std::fs::write(&zip, b"not read yet").unwrap();
        let s = Source::parse(&format!("{}#sha256:{SHA}", zip.display())).unwrap();
        assert_eq!(
            s,
            Source::Archive {
                at: ArchiveAt::File { path: zip },
                sha256: SHA.into()
            }
        );
        let s = Source::parse(&format!("https://example.org/a.zip#sha256:{SHA}")).unwrap();
        assert!(
            matches!(s, Source::Archive { at: ArchiveAt::Url { url }, .. } if url == "https://example.org/a.zip")
        );
    }

    #[test]
    fn anything_else_is_refused_in_words() {
        let dir = temp("source-else");
        let zip = dir.join("addon.zip");
        std::fs::write(&zip, b"x").unwrap();
        let tar = dir.join("addon.tar.gz");
        std::fs::write(&tar, b"x").unwrap();
        assert!(refused(zip.to_str().unwrap()).contains("SHA-256"));
        assert!(refused(tar.to_str().unwrap()).contains("neither a folder"));
        assert!(refused(&format!("{}#sha256:{SHA}", tar.display())).contains(".zip"));
        assert!(refused(&format!("{}#sha256:abc", zip.display())).contains("64"));
        assert!(refused("https://example.org/a.zip").contains("SHA-256"));
        assert!(refused(&format!("https://example.org/a.tar#sha256:{SHA}")).contains(".zip"));
        assert!(refused(&format!("{}#md5:abc", zip.display())).contains("pins"));
        assert!(refused("   ").contains("nothing"));
        assert!(matches!(
            Source::parse(dir.join("missing").to_str().unwrap()),
            Err(ExtensionError::NoSuchSource(_))
        ));
    }
}
