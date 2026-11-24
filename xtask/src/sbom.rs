//! `cargo xtask sbom`: the software bill of materials a release ships (S111, Product/Packaging-and-Updates.md).
//!
//! A CycloneDX 1.5 JSON bill of every crate the app and `harness` are built from, for one platform, and every
//! npm package the window is built from: each with its version, licence, source and hash. The crates come from
//! `cargo metadata --locked` (so a lockfile out of date stops the run) with their SHA-256 from `Cargo.lock`; the
//! npm packages from the window's lockfile and the Word editor fork's, with their `integrity`. Dev-only crates and
//! packages are left out: they build and test, they do not ship. A package with no licence or no hash stops the
//! run, naming it. Our own crates carry a licence and no hash: the release's commit pins them.
//!
//!   cargo xtask sbom [--target <triple>] [--out <file>]
//!
//! The target defaults to this machine's; the bill defaults to `target/sbom/causal-companion-<version>-<target>.cdx.json`.
//! No timestamp or random serial goes in, so the same lockfiles give the same bill.

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The crates that ship: the app's shell and the `harness` command.
const SHIPPED: &[&str] = &["causal-companion", "cc-cli"];
/// The lockfiles of what the window is built from, under the workspace root.
const NPM_LOCKS: &[&str] = &[
    "apps/ui/package-lock.json",
    "third_party/eigenpal-base/package-lock.json",
];

pub fn sbom(root: &Path, args: &[String]) -> Result<(), String> {
    let mut target = None;
    let mut out = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--target" => target = it.next().cloned(),
            "--out" => out = it.next().map(PathBuf::from),
            other => {
                return Err(format!(
                    "sbom: unknown option {other}; use --target or --out"
                ));
            }
        }
    }
    let target = match target {
        Some(t) => t,
        None => host_target(root)?,
    };
    let md = locked_metadata(root, &target)?;
    let lock =
        std::fs::read_to_string(root.join("Cargo.lock")).map_err(|e| format!("Cargo.lock: {e}"))?;
    let mut problems = Vec::new();
    let crates = crate_components(&md, &lock_checksums(&lock), SHIPPED).unwrap_or_else(|p| {
        problems.extend(p);
        Vec::new()
    });
    let mut locks = Vec::new();
    for rel in NPM_LOCKS {
        let text = std::fs::read_to_string(root.join(rel)).map_err(|e| {
            format!("{rel}: {e} (the Word editor's source is part of this repository: `git checkout -- third_party/eigenpal-base`)")
        })?;
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{rel}: {e}"))?;
        locks.push(((*rel).to_string(), v));
    }
    let npm = npm_components(&locks).unwrap_or_else(|p| {
        problems.extend(p);
        Vec::new()
    });
    if !problems.is_empty() {
        return Err(format!(
            "{} package(s) cannot go in the bill of materials:\n  {}",
            problems.len(),
            problems.join("\n  ")
        ));
    }
    let version = md["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"].as_str() == Some(SHIPPED[0]))
        .and_then(|p| p["version"].as_str())
        .unwrap_or("0.0.0")
        .to_string();
    let doc = bill(&version, &target, crates, npm);
    let out = out.unwrap_or_else(|| {
        root.join("target/sbom")
            .join(format!("{}-{version}-{target}.cdx.json", SHIPPED[0]))
    });
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
    println!(
        "   {} components ({} crates, {} npm packages) in {}",
        doc["components"].as_array().map_or(0, Vec::len),
        doc["components"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["purl"]
                .as_str()
                .is_none_or(|p| p.starts_with("pkg:cargo/")))
            .count(),
        doc["components"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["purl"]
                .as_str()
                .is_some_and(|p| p.starts_with("pkg:npm/")))
            .count(),
        out.display()
    );
    Ok(())
}

/// This machine's target triple, from `rustc -vV`.
fn host_target(root: &Path) -> Result<String, String> {
    let out = Command::new("rustc")
        .arg("-vV")
        .current_dir(root)
        .output()
        .map_err(|e| format!("rustc -vV: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .map(str::to_string)
        .ok_or_else(|| "rustc -vV named no host target; pass --target".to_string())
}

/// `cargo metadata --locked` for one platform, with the default features: the app as a release builds it.
fn locked_metadata(root: &Path, target: &str) -> Result<Value, String> {
    let out = Command::new("cargo")
        .args([
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            target,
        ])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata --locked (is Cargo.lock out of date?): {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata output: {e}"))
}

/// Each `[[package]]` of a `Cargo.lock` that states a checksum: (name, version, source) to its SHA-256.
pub fn lock_checksums(lock: &str) -> BTreeMap<(String, String, String), String> {
    let mut out = BTreeMap::new();
    let mut add = |f: &mut BTreeMap<&str, String>| {
        if let (Some(n), Some(v), Some(s), Some(c)) = (
            f.get("name"),
            f.get("version"),
            f.get("source"),
            f.get("checksum"),
        ) {
            out.insert((n.clone(), v.clone(), s.clone()), c.clone());
        }
        f.clear();
    };
    let mut fields: BTreeMap<&str, String> = BTreeMap::new();
    for line in lock.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            add(&mut fields);
            continue;
        }
        if let Some((k, v)) = line.split_once(" = ")
            && let Some(v) = v.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
        {
            for key in ["name", "version", "source", "checksum"] {
                if k == key {
                    fields.insert(key, v.to_string());
                }
            }
        }
    }
    add(&mut fields);
    out
}

/// Every crate reachable from the shipped crates by a normal or build dependency, as a CycloneDX component.
/// A crate with no licence, or one from a registry with no checksum in `Cargo.lock`, is named in the error.
pub fn crate_components(
    md: &Value,
    checksums: &BTreeMap<(String, String, String), String>,
    shipped: &[&str],
) -> Result<Vec<Value>, Vec<String>> {
    let packages: BTreeMap<&str, &Value> = md["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["id"].as_str()?, p)))
        .collect();
    let members: BTreeSet<&str> = md["workspace_members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let nodes: BTreeMap<&str, &Value> = md["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let mut problems = Vec::new();
    let mut todo: Vec<&str> = Vec::new();
    for name in shipped {
        match packages
            .iter()
            .find(|(id, p)| members.contains(*id) && p["name"].as_str() == Some(name))
        {
            Some((id, _)) => todo.push(id),
            None => problems.push(format!("{name}: the shipped crate is not in the workspace")),
        }
    }
    let mut seen = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        for d in nodes
            .get(id)
            .and_then(|n| n["deps"].as_array())
            .into_iter()
            .flatten()
        {
            let ships = d["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| k["kind"].is_null() || k["kind"].as_str() == Some("build"));
            if ships && let Some(pkg) = d["pkg"].as_str() {
                todo.push(pkg);
            }
        }
    }
    let mut out = Vec::new();
    for id in seen {
        let Some(p) = packages.get(id) else {
            problems.push(format!(
                "{id}: in the resolve graph and not among the packages"
            ));
            continue;
        };
        let name = p["name"].as_str().unwrap_or("?");
        let version = p["version"].as_str().unwrap_or("?");
        let licence = p["license"].as_str().map(spdx);
        if licence.is_none() {
            problems.push(format!("crate {name} {version} states no licence"));
        }
        let mut c = json!({
            "type": "library",
            "name": name,
            "version": version,
            "licenses": [{"expression": licence.unwrap_or_default()}],
        });
        if members.contains(id) {
            c["bom-ref"] = json!(format!("crate:{name}@{version}"));
            c["properties"] = json!([{"name": "source", "value": "this repository"}]);
        } else {
            let source = p["source"].as_str().unwrap_or("");
            let purl = format!("pkg:cargo/{name}@{version}");
            c["bom-ref"] = json!(purl);
            c["purl"] = json!(purl);
            c["properties"] = json!([{"name": "source", "value": source}]);
            match checksums.get(&(name.to_string(), version.to_string(), source.to_string())) {
                Some(sum) => c["hashes"] = json!([{"alg": "SHA-256", "content": sum}]),
                None => problems.push(format!(
                    "crate {name} {version} has no checksum in Cargo.lock (source `{source}`)"
                )),
            }
        }
        out.push(c);
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems)
    }
}

/// Every package a lockfile installs for the build that ships (not `dev`, not `devOptional`), as a CycloneDX
/// component, once per name and version across the lockfiles. Links and a workspace's own package folders are
/// left out: the fork's packages reach the window as packs, which the window's lockfile hashes.
pub fn npm_components(locks: &[(String, Value)]) -> Result<Vec<Value>, Vec<String>> {
    let mut problems = Vec::new();
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    for (file, lock) in locks {
        let Some(packages) = lock["packages"].as_object() else {
            problems.push(format!(
                "{file}: no `packages` map; it needs lockfile version 2 or later"
            ));
            continue;
        };
        for (key, p) in packages {
            let Some(at) = key.rfind("node_modules/") else {
                continue; // the root, or a workspace's own package folder
            };
            if p["link"].as_bool() == Some(true)
                || p["dev"].as_bool() == Some(true)
                || p["devOptional"].as_bool() == Some(true)
            {
                continue;
            }
            let name = p["name"]
                .as_str()
                .unwrap_or(&key[at + "node_modules/".len()..]);
            let Some(version) = p["version"].as_str() else {
                problems.push(format!("{file}: npm package {name} states no version"));
                continue;
            };
            let purl = format!("pkg:npm/{}@{version}", name.replacen('@', "%40", 1));
            if out.contains_key(&purl) {
                continue;
            }
            let licence = p["license"].as_str().map(spdx);
            if licence.is_none() {
                problems.push(format!(
                    "{file}: npm package {name} {version} states no licence"
                ));
            }
            let hashes: Vec<Value> = p["integrity"]
                .as_str()
                .unwrap_or("")
                .split_whitespace()
                .filter_map(sri_hash)
                .collect();
            if hashes.is_empty() {
                problems.push(format!(
                    "{file}: npm package {name} {version} has no integrity hash"
                ));
            }
            let c = json!({
                "type": "library",
                "bom-ref": purl,
                "name": name,
                "version": version,
                "purl": purl,
                "licenses": [{"expression": licence.unwrap_or_default()}],
                "hashes": hashes,
                "properties": [{"name": "source", "value": p["resolved"].as_str().unwrap_or("")}],
            });
            out.insert(purl, c);
        }
    }
    if problems.is_empty() {
        Ok(out.into_values().collect())
    } else {
        Err(problems)
    }
}

/// The bill itself, its components in a fixed order.
pub fn bill(version: &str, target: &str, crates: Vec<Value>, npm: Vec<Value>) -> Value {
    let mut components: Vec<Value> = crates.into_iter().chain(npm).collect();
    components.sort_by(|a, b| {
        a["bom-ref"]
            .as_str()
            .unwrap_or("")
            .cmp(b["bom-ref"].as_str().unwrap_or(""))
    });
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "bom-ref": format!("app:{}@{version}", SHIPPED[0]),
                "name": SHIPPED[0],
                "version": version,
                "licenses": [{"expression": "Apache-2.0"}],
                "properties": [{"name": "target", "value": target}],
            },
            "tools": {"components": [{"type": "application", "name": "cargo xtask sbom"}]},
        },
        "components": components,
    })
}

/// An SPDX expression in its current form: the old `MIT/Apache-2.0` becomes `MIT OR Apache-2.0`.
fn spdx(expr: &str) -> String {
    expr.split('/')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// A Subresource Integrity value (`sha512-<base64>`) as a CycloneDX hash with hex content.
fn sri_hash(sri: &str) -> Option<Value> {
    let (alg, b64) = sri.split_once('-')?;
    let alg = match alg {
        "sha1" => "SHA-1",
        "sha256" => "SHA-256",
        "sha384" => "SHA-384",
        "sha512" => "SHA-512",
        _ => return None,
    };
    Some(json!({"alg": alg, "content": base64_to_hex(b64)?}))
}

/// Standard base64 (with or without padding) to lower-case hex; `None` for anything else.
pub fn base64_to_hex(b64: &str) -> Option<String> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let digits = b64.trim_end_matches('=').as_bytes();
    if digits.is_empty() || digits.len() % 4 == 1 {
        return None;
    }
    let mut bytes = Vec::with_capacity(digits.len() * 3 / 4);
    for chunk in digits.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= value(*c)? << (18 - 6 * i);
        }
        let take = chunk.len() - 1;
        for i in 0..take {
            bytes.push((n >> (16 - 8 * i)) as u8);
        }
    }
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = r#"
version = 4

[[package]]
name = "app"
version = "0.1.0"

[[package]]
name = "liba"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaaa"

[[package]]
name = "libb"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bbbb"
"#;
    const REG: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn dep(pkg: &str, kind: Option<&str>) -> Value {
        json!({"name": pkg, "pkg": pkg, "dep_kinds": [{"kind": kind, "target": null}]})
    }

    /// An app crate depending on a library normally, a build helper, a test-only crate, and one crate
    /// nothing reaches.
    fn metadata() -> Value {
        json!({
            "workspace_members": ["app-id", "inner-id"],
            "packages": [
                {"id": "app-id", "name": "app", "version": "0.1.0", "license": "Apache-2.0", "source": null},
                {"id": "inner-id", "name": "inner", "version": "0.1.0", "license": "Apache-2.0", "source": null},
                {"id": "liba", "name": "liba", "version": "1.0.0", "license": "MIT/Apache-2.0", "source": REG},
                {"id": "libb", "name": "libb", "version": "2.0.0", "license": "MIT", "source": REG},
                {"id": "testonly", "name": "testonly", "version": "3.0.0", "license": "MIT", "source": REG},
                {"id": "unreached", "name": "unreached", "version": "4.0.0", "license": "MIT", "source": REG}
            ],
            "resolve": {"nodes": [
                {"id": "app-id", "deps": [dep("inner-id", None), dep("testonly", Some("dev"))]},
                {"id": "inner-id", "deps": [dep("liba", None), dep("libb", Some("build"))]},
                {"id": "liba", "deps": []},
                {"id": "libb", "deps": []},
                {"id": "testonly", "deps": [dep("unreached", None)]},
                {"id": "unreached", "deps": []}
            ]}
        })
    }

    fn names(cs: &[Value]) -> Vec<&str> {
        cs.iter().filter_map(|c| c["name"].as_str()).collect()
    }

    #[test]
    fn the_lockfile_gives_each_registry_crate_its_checksum() {
        let sums = lock_checksums(LOCK);
        assert_eq!(sums.len(), 2, "{sums:?}");
        let key = ("liba".to_string(), "1.0.0".to_string(), REG.to_string());
        assert_eq!(sums.get(&key).map(String::as_str), Some("aaaa"));
    }

    #[test]
    fn the_bill_holds_what_ships_and_leaves_out_dev_only_crates() {
        let cs = crate_components(&metadata(), &lock_checksums(LOCK), &["app"]).unwrap();
        assert_eq!(names(&cs), ["app", "inner", "liba", "libb"]);
        let liba = cs.iter().find(|c| c["name"] == "liba").unwrap();
        assert_eq!(liba["purl"], "pkg:cargo/liba@1.0.0");
        assert_eq!(
            liba["hashes"][0],
            json!({"alg": "SHA-256", "content": "aaaa"})
        );
        assert_eq!(liba["licenses"][0]["expression"], "MIT OR Apache-2.0");
        assert_eq!(liba["properties"][0]["value"], REG);
        let app = cs.iter().find(|c| c["name"] == "app").unwrap();
        assert!(
            app.get("hashes").is_none(),
            "our own crate is pinned by the commit"
        );
        assert_eq!(app["licenses"][0]["expression"], "Apache-2.0");
    }

    #[test]
    fn a_crate_with_no_licence_or_no_checksum_stops_the_run_naming_it() {
        let mut md = metadata();
        md["packages"][3]["license"] = Value::Null; // libb
        let lock = LOCK.replace("checksum = \"aaaa\"\n", ""); // liba
        let problems = crate_components(&md, &lock_checksums(&lock), &["app"]).unwrap_err();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems
                .iter()
                .any(|p| p.contains("liba 1.0.0 has no checksum")),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("libb 2.0.0 states no licence")),
            "{problems:?}"
        );
        let missing = crate_components(&metadata(), &lock_checksums(LOCK), &["gone"]).unwrap_err();
        assert!(missing[0].contains("gone"), "{missing:?}");
    }

    fn window_lock() -> Value {
        json!({"lockfileVersion": 3, "packages": {
            "": {"name": "window", "version": "0.1.0", "license": "Apache-2.0"},
            "node_modules/react": {"version": "19.0.0", "license": "MIT",
                "resolved": "https://registry.npmjs.org/react/-/react-19.0.0.tgz", "integrity": "sha512-AAEC/w=="},
            "node_modules/@scope/editor": {"version": "2.0.0", "license": "Apache-2.0",
                "resolved": "file:../packs/editor-2.0.0.tgz", "integrity": "sha512-3q2+7w=="},
            "node_modules/vite": {"version": "8.0.0", "license": "MIT", "dev": true, "integrity": "sha512-AA=="},
            "node_modules/fsevents": {"version": "2.0.0", "license": "MIT", "devOptional": true, "integrity": "sha512-AA=="}
        }})
    }

    fn fork_lock() -> Value {
        json!({"lockfileVersion": 3, "packages": {
            "": {"name": "fork", "version": "2.0.0"},
            "node_modules/@scope/editor": {"resolved": "packages/editor", "link": true},
            "packages/editor": {"name": "@scope/editor", "version": "2.0.0", "license": "Apache-2.0"},
            "node_modules/react": {"version": "19.0.0", "license": "MIT", "integrity": "sha512-AAEC/w=="},
            "node_modules/a/node_modules/tiny": {"version": "1.0.0", "license": "ISC", "integrity": "sha256-AAEC"}
        }})
    }

    #[test]
    fn npm_packages_that_ship_are_listed_once_with_hex_hashes() {
        let locks = vec![
            ("window.json".to_string(), window_lock()),
            ("fork.json".to_string(), fork_lock()),
        ];
        let cs = npm_components(&locks).unwrap();
        let purls: Vec<&str> = cs.iter().filter_map(|c| c["purl"].as_str()).collect();
        assert_eq!(
            purls,
            [
                "pkg:npm/%40scope/editor@2.0.0",
                "pkg:npm/react@19.0.0",
                "pkg:npm/tiny@1.0.0"
            ]
        );
        let react = &cs[1];
        assert_eq!(
            react["hashes"][0],
            json!({"alg": "SHA-512", "content": "000102ff"})
        );
        assert_eq!(
            react["properties"][0]["value"],
            "https://registry.npmjs.org/react/-/react-19.0.0.tgz"
        );
        assert_eq!(cs[0]["name"], "@scope/editor");
        assert_eq!(cs[0]["hashes"][0]["content"], "deadbeef");
        assert_eq!(cs[2]["hashes"][0]["alg"], "SHA-256");
    }

    #[test]
    fn an_npm_package_with_no_licence_or_no_integrity_stops_the_run_naming_it() {
        let mut lock = window_lock();
        lock["packages"]["node_modules/react"]["license"] = Value::Null;
        lock["packages"]["node_modules/@scope/editor"]
            .as_object_mut()
            .unwrap()
            .remove("integrity");
        let problems = npm_components(&[("window.json".to_string(), lock)]).unwrap_err();
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems
                .iter()
                .any(|p| p.contains("react 19.0.0 states no licence")),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("@scope/editor 2.0.0 has no integrity hash")),
            "{problems:?}"
        );
        let old =
            npm_components(&[("old.json".to_string(), json!({"lockfileVersion": 1}))]).unwrap_err();
        assert!(old[0].contains("lockfile version 2"), "{old:?}");
    }

    #[test]
    fn the_bill_is_cyclonedx_in_a_fixed_order() {
        let crates = crate_components(&metadata(), &lock_checksums(LOCK), &["app"]).unwrap();
        let npm = npm_components(&[("w.json".to_string(), window_lock())]).unwrap();
        let doc = bill("0.1.0", "aarch64-apple-darwin", crates.clone(), npm.clone());
        assert_eq!(doc["bomFormat"], "CycloneDX");
        assert_eq!(doc["specVersion"], "1.5");
        assert_eq!(doc["metadata"]["component"]["version"], "0.1.0");
        assert_eq!(
            doc["metadata"]["component"]["properties"][0]["value"],
            "aarch64-apple-darwin"
        );
        let refs: Vec<&str> = doc["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["bom-ref"].as_str())
            .collect();
        let mut sorted = refs.clone();
        sorted.sort();
        assert_eq!(refs, sorted);
        assert_eq!(refs.len(), 6);
        let again = bill(
            "0.1.0",
            "aarch64-apple-darwin",
            crates.into_iter().rev().collect(),
            npm,
        );
        assert_eq!(doc, again, "the same lockfiles give the same bill");
        assert!(doc.get("serialNumber").is_none() && doc["metadata"].get("timestamp").is_none());
    }

    #[test]
    fn base64_decodes_to_hex() {
        assert_eq!(base64_to_hex("AAEC/w==").as_deref(), Some("000102ff"));
        assert_eq!(base64_to_hex("3q2+7w").as_deref(), Some("deadbeef"));
        assert_eq!(base64_to_hex("TWFu").as_deref(), Some("4d616e"));
        assert_eq!(base64_to_hex("not base64!"), None);
        assert_eq!(base64_to_hex(""), None);
    }

    #[test]
    fn the_macos_release_builds_locked_and_writes_the_bill_beside_the_dmg() {
        let script = include_str!("../../scripts/release-macos.sh");
        assert!(
            script.contains("npm run setup"),
            "the window installs from its lockfile"
        );
        assert!(script.contains("cargo tauri build --bundles app,dmg -- --locked"));
        assert!(script.contains("cargo xtask sbom --out \"${dmg%.dmg}.cdx.json\""));
    }
}
