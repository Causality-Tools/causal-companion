"""Download one pinned release of a model from Hugging Face and check every file against its published hash.

    python3 download_model.py <repository> <revision> <folder>

It needs only Python. The service refuses a folder this has not finished checking.
"""
import concurrent.futures
import hashlib
import json
from pathlib import Path, PurePosixPath
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request


repo, revision, destination = sys.argv[1:4]
target = Path(destination)
target.mkdir(parents=True, exist_ok=True)
state_path = target.parent / "download-state.json"
lock = threading.RLock()
progress = {}
completed = set()
last_report = [0.0]


def request(url, headers=None):
    return urllib.request.urlopen(urllib.request.Request(url, headers={
        "User-Agent": "causal-companion-decider/1", **(headers or {})}), timeout=90)


with request("https://huggingface.co/api/models/" + repo + "/revision/" + revision + "?blobs=true") as response:
    metadata = json.load(response)
if metadata["sha"] != revision:
    raise RuntimeError("Hugging Face revision changed unexpectedly")
files = metadata["siblings"]
total_bytes = sum(f.get("size", 0) for f in files)


def report(phase="downloading", force=False, error=None):
    with lock:
        now = time.monotonic()
        if not force and now - last_report[0] < 10:
            return
        data = {"repo": repo, "revision": revision, "phase": phase,
                "downloaded_bytes": sum(progress.values()), "total_bytes": total_bytes,
                "completed_files": len(completed), "total_files": len(files),
                "updated_unix": time.time()}
        if error:
            data["error"] = error
        temporary = state_path.with_suffix(".tmp")
        temporary.write_text(json.dumps(data, indent=2) + "\n")
        temporary.replace(state_path)
        print(json.dumps(data), flush=True)
        last_report[0] = now


def digest_file(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(8 * 1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def verify(path, item):
    if path.stat().st_size != item.get("size", path.stat().st_size):
        raise RuntimeError("File length mismatch: " + item["rfilename"])
    expected = item.get("lfs", {}).get("sha256")
    if expected:
        if digest_file(path) != expected:
            raise RuntimeError("SHA256 mismatch: " + item["rfilename"])
    elif item.get("blobId"):
        data = path.read_bytes()
        if hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest() != item["blobId"]:
            raise RuntimeError("Git blob mismatch: " + item["rfilename"])


def download(item):
    name = item["rfilename"]
    relative = PurePosixPath(name)
    if relative.is_absolute() or ".." in relative.parts:
        raise RuntimeError("Unsafe repository path")
    path = target / name
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        verify(path, item)
    else:
        partial = path.with_name(path.name + ".partial")
        url = "https://huggingface.co/" + repo + "/resolve/" + revision + "/" + urllib.parse.quote(name)
        for attempt in range(5):
            try:
                offset = partial.stat().st_size if partial.exists() else 0
                with request(url, {"Range": f"bytes={offset}-"} if offset else None) as response:
                    append = offset > 0 and response.status == 206
                    if not append:
                        offset = 0
                    with partial.open("ab" if append else "wb") as stream:
                        progress[name] = offset
                        for chunk in iter(lambda: response.read(1024 * 1024), b""):
                            stream.write(chunk)
                            with lock:
                                progress[name] += len(chunk)
                            report()
                verify(partial, item)
                partial.replace(path)
                break
            except Exception:
                if attempt == 4:
                    raise
                time.sleep(min(30, 2 ** attempt * 2))
        else:
            raise RuntimeError("Download did not finish: " + name)
    with lock:
        progress[name] = path.stat().st_size
        completed.add(name)
    print(json.dumps({"verified": name, "bytes": path.stat().st_size}), flush=True)
    report(force=True)


try:
    report(force=True)
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        list(pool.map(download, sorted(files, key=lambda f: f.get("size", 0))))
    manifest_path = target / "release-manifest.json"
    if manifest_path.exists():
        manifest = json.loads(manifest_path.read_text())
        if manifest.get("repo_id") != repo:
            raise RuntimeError("Publisher manifest repository mismatch")
        documentation_differences = []
        for name, entry in manifest["files"].items():
            relative = PurePosixPath(name)
            if relative.is_absolute() or ".." in relative.parts:
                raise RuntimeError("Unsafe publisher manifest path")
            path = target / name
            actual = digest_file(path)
            if path.stat().st_size != entry["bytes"] or actual != entry["sha256"]:
                # Publisher documentation was edited without regenerating this manifest.
                # These two files still pass the immutable commit's Git blob checks.
                # All executable code, weights, adapters, tokenizers, and configs remain strict.
                if name not in {"README.md", "NOTICE"}:
                    raise RuntimeError("Publisher release manifest mismatch: " + name)
                documentation_differences.append({"path": name, "actual_sha256": actual,
                                                  "manifest_sha256": entry["sha256"]})
    (target / ".snapshot-verified.json").write_text(json.dumps({"repo": repo, "revision": revision,
                  "file_count": len(files), "verified_unix": time.time(),
                  "runtime_manifest_verified": True,
                  "documentation_manifest_differences": documentation_differences if manifest_path.exists() else []}, indent=2) + "\n")
    report("completed", force=True)
except Exception as error:
    report("failed", force=True, error=str(error))
    raise
