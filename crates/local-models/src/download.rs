//! Downloading a model's files (S018): through a [`Source`] (the egress gateway in the app), each
//! kept under `models/` by its SHA-256 only once its size and hash match the manifest. A partial file
//! resumes where it stopped; a file that does not match is deleted and never loaded.

use crate::{LocalModelsError, ModelFile, ModelManifest};
use cc_catalogue::Catalogued;
use cc_egress::{Gateway, OutboundRequest, Purpose};
use futures_util::{Stream, StreamExt};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::pin::Pin;

/// A file opened for reading: the status and its bytes as they arrive.
pub struct Opened {
    pub status: u16,
    pub chunks: Pin<Box<dyn Stream<Item = Result<Vec<u8>, LocalModelsError>> + Send>>,
}

/// Where a model's files come from.
pub trait Source {
    /// Opens `url` from byte `from`: a range request when `from` is past the start. A source that
    /// cannot start part way answers 200 with the whole file.
    fn open(
        &self,
        url: &str,
        from: u64,
    ) -> impl std::future::Future<Output = Result<Opened, LocalModelsError>>;
}

/// The app's source: the egress gateway, as a download (public addresses only, each hop checked).
pub struct GatewaySource {
    gateway: Gateway,
}

impl GatewaySource {
    pub fn new(gateway: Gateway) -> Self {
        Self { gateway }
    }
}

impl Source for GatewaySource {
    async fn open(&self, url: &str, from: u64) -> Result<Opened, LocalModelsError> {
        let mut req = OutboundRequest::get(url.to_string(), Purpose::Download);
        if from > 0 {
            req.headers.push(("range".into(), format!("bytes={from}-")));
        }
        let resp = self
            .gateway
            .stream(req)
            .await
            .map_err(|e| LocalModelsError::Fetch(e.entry()))?;
        let status = resp.status;
        let chunks = resp.map(|c| {
            c.map(|b| b.to_vec())
                .map_err(|e| LocalModelsError::Fetch(e.entry()))
        });
        Ok(Opened {
            status,
            chunks: Box::pin(chunks),
        })
    }
}

/// What a download did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
    /// Each file's place under `models/`, in the manifest's order.
    pub files: Vec<PathBuf>,
    /// Bytes fetched this time: none when every file was already here.
    pub fetched: u64,
}

/// Downloads every file of `manifest` not already under `models`, telling `progress` each file's
/// bytes so far, and asking `stop` before each chunk. A stop keeps what arrived.
pub async fn download(
    source: &impl Source,
    models: &Path,
    manifest: &ModelManifest,
    mut progress: impl FnMut(&ModelFile, u64),
    stop: &dyn Fn() -> bool,
) -> Result<Downloaded, LocalModelsError> {
    fs::create_dir_all(models).map_err(|e| disk(models, &e))?;
    let mut files = Vec::new();
    let mut fetched = 0;
    for file in manifest.files {
        let target = models.join(file.sha256);
        if target.metadata().is_ok_and(|m| m.len() == file.size) {
            progress(file, file.size);
            files.push(target);
            continue;
        }
        let part = models.join(format!("{}.part", file.sha256));
        let (mut hasher, mut have) = hash_of(&part)?;
        if have > file.size {
            fs::remove_file(&part).map_err(|e| disk(&part, &e))?;
            (hasher, have) = (Sha256::new(), 0);
        }
        let url = manifest.url(file);
        let opened = source.open(&url, have).await?;
        let mut out = match opened.status {
            206 if have > 0 => OpenOptions::new().append(true).open(&part),
            200 => {
                (hasher, have) = (Sha256::new(), 0);
                File::create(&part)
            }
            status => return Err(LocalModelsError::Refused { url, status }),
        }
        .map_err(|e| disk(&part, &e))?;
        let mut chunks = opened.chunks;
        while let Some(chunk) = chunks.next().await {
            if stop() {
                out.flush().map_err(|e| disk(&part, &e))?;
                return Err(LocalModelsError::Stopped);
            }
            let chunk = chunk?;
            out.write_all(&chunk).map_err(|e| disk(&part, &e))?;
            hasher.update(&chunk);
            have += chunk.len() as u64;
            fetched += chunk.len() as u64;
            progress(file, have);
        }
        out.flush().map_err(|e| disk(&part, &e))?;
        drop(out);
        if have < file.size {
            return Err(LocalModelsError::EndedEarly {
                file: file.path.to_string(),
                have,
                size: file.size,
            });
        }
        if have > file.size {
            fs::remove_file(&part).map_err(|e| disk(&part, &e))?;
            return Err(LocalModelsError::WrongSize {
                file: file.path.to_string(),
                found: have,
                expected: file.size,
            });
        }
        if format!("{:x}", hasher.finalize()) != file.sha256 {
            fs::remove_file(&part).map_err(|e| disk(&part, &e))?;
            return Err(LocalModelsError::HashMismatch {
                file: file.path.to_string(),
            });
        }
        fs::rename(&part, &target).map_err(|e| disk(&target, &e))?;
        files.push(target);
    }
    Ok(Downloaded { files, fetched })
}

/// The model's files under `models`, each checked against its size and SHA-256 before it is used:
/// a file that does not match is never handed out.
pub fn verify(models: &Path, manifest: &ModelManifest) -> Result<Vec<PathBuf>, LocalModelsError> {
    let mut files = Vec::new();
    for file in manifest.files {
        let path = models.join(file.sha256);
        if !path.exists() {
            return Err(LocalModelsError::Missing {
                file: file.path.to_string(),
            });
        }
        let (hasher, size) = hash_of(&path)?;
        if size != file.size {
            return Err(LocalModelsError::WrongSize {
                file: file.path.to_string(),
                found: size,
                expected: file.size,
            });
        }
        if format!("{:x}", hasher.finalize()) != file.sha256 {
            return Err(LocalModelsError::HashMismatch {
                file: file.path.to_string(),
            });
        }
        files.push(path);
    }
    Ok(files)
}

/// The hash and size of what a file holds so far; nothing for a file not there.
fn hash_of(path: &Path) -> Result<(Sha256, u64), LocalModelsError> {
    let mut hasher = Sha256::new();
    let Ok(mut f) = File::open(path) else {
        return Ok((hasher, 0));
    };
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf).map_err(|e| disk(path, &e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((hasher, size))
}

fn disk(path: &Path, e: &std::io::Error) -> LocalModelsError {
    LocalModelsError::Disk {
        path: path.display().to_string(),
        why: e.to_string(),
    }
}

#[cfg(test)]
mod tests;
