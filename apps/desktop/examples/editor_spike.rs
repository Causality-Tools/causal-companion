//! Spike S4 (S084): eigenpal's open core in the window, on real files, under the window's own CSP.
//!
//! Not the app. A window like the app's (the same Tauri, WebKit view and content security policy, held
//! equal by a test) serves `apps/ui/spike`, which opens each file named in `CC_SPIKE_FILES` (one path a
//! line), saves it once unedited and once after an edit made through the editor, and hands the bytes
//! back. Each save is written to `CC_SPIKE_OUT` beside a report of what survived: the citation anchors,
//! the tracked changes and comments, the bookmarks and every part of the package. What the window
//! refused is in the report too (`CC_SPIKE_REPORT`, or `report.json` in the out folder). With
//! `CC_SPIKE_MARKUP_FROM=<file.docx>` it first writes `<file>-marked.docx`, a copy with an invented other
//! side's tracked replacement and comment, and opens that too. `CC_SPIKE_COMPARE=<before.docx> editor_spike
//! <after.docx>` compares two files with no window. Run it with `node scripts/editor-spike.mjs`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Manager, State};

/// Run in the page from the core, which the page's CSP does not govern: what the page is and what ran.
const DIAG_EVAL: &str = r#"(function(){var d={title:document.title,href:location.href,
scripts:Array.from(document.scripts).map(function(s){return s.src||'inline'}),diagRan:!!window.__diagRan,
probeRan:!!window.__probeRan,tauri:typeof window.__TAURI_INTERNALS__,root:(document.getElementById('root')||{}).childElementCount,
body:document.body?document.body.innerText.slice(0,200):null};
location.assign('tauri://localhost/__diag?'+encodeURIComponent('eval: '+JSON.stringify(d)));})()"#;

struct Spike {
    files: Vec<PathBuf>,
    out: PathBuf,
    assets: PathBuf,
    report: Mutex<Vec<Value>>,
    started: Instant,
}

impl Spike {
    fn push(&self, v: Value) {
        println!("{v}");
        self.report.lock().unwrap().push(v);
    }

    fn write_report(&self) {
        let report = json!({
            "seconds": self.started.elapsed().as_secs_f64(),
            "files": self.files,
            "events": *self.report.lock().unwrap(),
        });
        let path = std::env::var("CC_SPIKE_REPORT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| self.out.join("report.json"));
        std::fs::write(&path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
        eprintln!("spike: report at {}", path.display());
    }

    fn file(&self, index: usize) -> Result<&PathBuf, String> {
        self.files
            .get(index)
            .ok_or_else(|| format!("no file {index}"))
    }
}

/// The name of the file at `index`, or nothing once every file is done.
#[tauri::command]
fn spike_name(index: usize, spike: State<'_, Spike>) -> Option<String> {
    spike.files.get(index).map(|p| name(p))
}

#[tauri::command]
fn spike_file(index: usize, spike: State<'_, Spike>) -> Result<Response, String> {
    let path = spike.file(index)?;
    std::fs::read(path)
        .map(Response::new)
        .map_err(|e| format!("could not read {}: {e}", path.display()))
}

/// A bundled font's bytes, by its file name among the spike's built assets.
#[tauri::command]
fn spike_font(file: String, spike: State<'_, Spike>) -> Result<Response, String> {
    let ok = !file.is_empty()
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && (file.ends_with(".ttf") || file.ends_with(".otf"));
    if !ok {
        return Err(format!("not a font file name: {file}"));
    }
    std::fs::read(spike.assets.join(&file))
        .map(Response::new)
        .map_err(|e| format!("no font {file}: {e}"))
}

#[tauri::command]
fn spike_note(kind: String, detail: String, at_ms: u64, spike: State<'_, Spike>) {
    let detail = serde_json::from_str::<Value>(&detail).unwrap_or(Value::String(detail));
    spike.push(json!({"event": kind, "at_ms": at_ms, "detail": detail}));
}

#[tauri::command]
fn spike_saved(request: Request<'_>, spike: State<'_, Spike>) -> Result<Value, String> {
    let header = |k: &str| {
        request
            .headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(percent_decode)
            .unwrap_or_default()
    };
    let (index, round, detail) = (header("x-index"), header("x-round"), header("x-detail"));
    let index: usize = index
        .parse()
        .map_err(|_| format!("no file index: {index}"))?;
    let InvokeBody::Raw(saved) = request.body() else {
        return Err("the saved file came as JSON, not bytes".into());
    };
    let path = spike.file(index)?.clone();
    let name = name(&path);
    let original = std::fs::read(&path).map_err(|e| e.to_string())?;
    let out = spike.out.join(format!("{}.{round}.docx", stem(&path)));
    std::fs::write(&out, saved).map_err(|e| e.to_string())?;
    let compared = compare(&original, saved);
    let v = json!({
        "event": "saved", "file": name, "round": round, "written": out,
        "bytes": {"before": original.len(), "after": saved.len()},
        "detail": serde_json::from_str::<Value>(&detail).unwrap_or(Value::Null),
        "compared": compared,
    });
    spike.push(v.clone());
    Ok(v)
}

#[tauri::command]
fn spike_saved_none(index: usize, round: String, why: String, spike: State<'_, Spike>) {
    let file = spike.files.get(index).map(|p| name(p)).unwrap_or_default();
    spike.push(json!({"event": "not_saved", "file": file, "round": round, "why": why}));
}

#[tauri::command]
fn spike_done(app: AppHandle, spike: State<'_, Spike>) {
    spike.write_report();
    app.exit(0);
}

/// What became of the original's parts, anchors, tracked changes, comments and bookmarks in the save.
fn compare(before: &[u8], after: &[u8]) -> Value {
    let (pb, pa) = (parts(before), parts(after));
    let names_b: BTreeSet<_> = pb.keys().cloned().collect();
    let names_a: BTreeSet<_> = pa.keys().cloned().collect();
    let both: Vec<_> = names_b.intersection(&names_a).collect();
    let unchanged = both.iter().filter(|n| pb[**n] == pa[**n]).count();
    // A part written again with the same content (attributes reordered, the declaration left out) is
    // told apart from one whose content changed.
    let rewritten = both
        .iter()
        .filter(|n| pb[**n] != pa[**n] && canonical(&pb[**n]) == canonical(&pa[**n]))
        .count();
    let changed: Vec<_> = both
        .iter()
        .filter(|n| canonical(&pb[**n]) != canonical(&pa[**n]))
        .collect();
    // Custom XML parts are compared by content: a save may rename them, as Word does.
    let custom = |p: &BTreeMap<String, Vec<u8>>| -> BTreeSet<String> {
        p.iter()
            .filter(|(n, _)| {
                n.starts_with("customXml/")
                    && n.ends_with(".xml")
                    && !n.contains("/_rels/")
                    && !n.contains("itemProps")
            })
            .map(|(_, b)| canonical(b))
            .collect()
    };
    let (cb, ca) = (custom(&pb), custom(&pa));
    let anchors = |b: &[u8]| -> Value {
        match cc_office::read_anchors(b) {
            Ok(a) => json!(a.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>()),
            Err(e) => json!(format!("{e}")),
        }
    };
    let markup = |b: &[u8]| -> Value {
        match cc_office::read_markup(b) {
            Ok(m) => json!(
                m.items
                    .iter()
                    .map(|i| format!("{:?} by {:?}: {}", i.kind, i.author, i.text))
                    .collect::<Vec<_>>()
            ),
            Err(e) => json!(format!("{e}")),
        }
    };
    let text = |b: &[u8]| cc_office::docx_text(b).unwrap_or_default();
    let (tb, ta) = (text(before), text(after));
    json!({
        "parts": {
            "before": names_b.len(), "after": names_a.len(), "unchanged": unchanged,
            "same_content_written_again": rewritten, "changed": changed,
            "how_changed": changed.iter().map(|n| (n.to_string(), first_difference(&canonical(&pb[**n]), &canonical(&pa[**n])))).collect::<BTreeMap<_, _>>(),
            "dropped": names_b.difference(&names_a).collect::<Vec<_>>(),
            "added": names_a.difference(&names_b).collect::<Vec<_>>(),
        },
        "custom_xml": {"before": cb.len(), "after": ca.len(), "kept": cb.intersection(&ca).count()},
        "anchors": {"before": anchors(before), "after": anchors(after)},
        "markup": {"before": markup(before), "after": markup(after)},
        "bookmarks": {"before": bookmarks(&pb), "after": bookmarks(&pa)},
        "word_pages": word_pages(&pb),
        "text": {"before_chars": tb.chars().count(), "after_chars": ta.chars().count(), "same": tb == ta,
                 "first_difference": first_difference(&tb, &ta)},
    })
}

/// An XML part read as XML, by meaning: names resolved to their namespaces, namespace declarations and
/// the XML declaration left out, each element's attributes sorted, text as is. A part that is not XML
/// is its bytes.
fn canonical(part: &[u8]) -> String {
    use quick_xml::events::Event;
    use quick_xml::name::ResolveResult;
    let ns = |r: ResolveResult<'_>| match r {
        ResolveResult::Bound(n) => n.as_ref().to_string(),
        _ => String::new(),
    };
    const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
    let mut r = quick_xml::NsReader::from_reader(part);
    let mut out = String::new();
    let mut buf = Vec::new();
    let mut depth = 0usize;
    loop {
        let (res, ev) = match r.read_resolved_event_into(&mut buf) {
            Ok((res, ev)) => (ns(res), ev),
            Err(_) => return String::from_utf8_lossy(part).into_owned(),
        };
        match ev {
            Event::Eof => return out,
            Event::Decl(_) => {}
            Event::Start(ref e) | Event::Empty(ref e) => {
                let mut attrs: Vec<String> = e
                    .attributes()
                    .flatten()
                    .filter(|a| {
                        let k = a.key.as_ref();
                        k != "xmlns" && !k.starts_with("xmlns:")
                    })
                    .map(|a| {
                        let (n, local) = r.resolver().resolve_attribute(a.key);
                        let (n, local) = (ns(n), local.as_ref().to_string());
                        // `mc:Ignorable` names a set of prefixes: its order means nothing.
                        let value = if n == MC && local == "Ignorable" {
                            let mut v: Vec<&str> = a.value.split_whitespace().collect();
                            v.sort();
                            v.join(" ")
                        } else {
                            a.value.to_string()
                        };
                        format!("{{{n}}}{local}={value}")
                    })
                    .collect();
                attrs.sort();
                out.push_str(&format!(
                    "<{{{res}}}{} {}>",
                    e.local_name().as_ref(),
                    attrs.join(" ")
                ));
                // An empty element and a start with its end at once mean the same.
                if matches!(ev, Event::Start(_)) {
                    depth += 1;
                } else {
                    out.push_str(&format!("</{{{res}}}{}>", e.local_name().as_ref()));
                }
            }
            Event::End(ref e) => {
                depth = depth.saturating_sub(1);
                out.push_str(&format!("</{{{res}}}{}>", e.local_name().as_ref()));
            }
            // Whitespace outside the root element, or a line break laid out between elements, means
            // nothing; a space (a word's space in `w:t`) is kept.
            Event::Text(ref t)
                if t.as_ref().trim().is_empty() && (depth == 0 || t.as_ref().contains('\n')) => {}
            Event::Text(ref t) => out.push_str(t.as_ref()),
            // `&quot;` and `"` are the same character.
            Event::GeneralRef(ref g) => {
                let name: &str = g.as_ref();
                let c = match name {
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    n if n.starts_with("#x") => u32::from_str_radix(&n[2..], 16)
                        .ok()
                        .and_then(char::from_u32),
                    n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
                    _ => None,
                };
                match c {
                    Some(c) => out.push(c),
                    None => out.push_str(&format!("&{name};")),
                }
            }
            other => out.push_str(&format!("{other:?}")),
        }
        buf.clear();
    }
}

/// The page count Word saved in the file (`docProps/app.xml`), when it saved one.
fn word_pages(parts: &BTreeMap<String, Vec<u8>>) -> Option<u32> {
    let app = String::from_utf8_lossy(parts.get("docProps/app.xml")?);
    let s = app.find("<Pages>")? + 7;
    app[s..s + app[s..].find('<')?].trim().parse().ok()
}

fn parts(docx: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(docx)) else {
        return out;
    };
    for i in 0..zip.len() {
        let Ok(mut f) = zip.by_index(i) else { continue };
        let Ok(name) = f.name().map(|n| n.to_string()) else {
            continue;
        };
        let mut b = Vec::new();
        if f.read_to_end(&mut b).is_ok() {
            out.insert(name, b);
        }
    }
    out
}

/// The bookmark names in the main document, `_GoBack` and Word's own hidden ones included.
fn bookmarks(parts: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let Some(doc) = parts.get("word/document.xml") else {
        return vec![];
    };
    let s = String::from_utf8_lossy(doc);
    s.match_indices("<w:bookmarkStart ")
        .filter_map(|(i, _)| {
            let rest = &s[i..s[i..].find('>').map(|e| i + e).unwrap_or(s.len())];
            let n = rest.find("w:name=\"")? + 8;
            Some(rest[n..n + rest[n..].find('"')?].to_string())
        })
        .collect()
}

fn first_difference(a: &str, b: &str) -> Value {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let Some(i) = (0..a.len().min(b.len()))
        .find(|&i| a[i] != b[i])
        .or_else(|| (a.len() != b.len()).then_some(a.len().min(b.len())))
    else {
        return Value::Null;
    };
    let s = i.saturating_sub(40);
    let take = |v: &[char]| {
        v[s.min(v.len())..(i + 80).min(v.len())]
            .iter()
            .collect::<String>()
    };
    json!({"at": i, "before": take(&a), "after": take(&b)})
}

fn name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn stem(p: &std::path::Path) -> String {
    p.file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn main() {
    // Compares two files and stops, with no window: `CC_SPIKE_COMPARE=<before.docx>` and the file after it
    // as the first argument.
    if let Ok(before) = std::env::var("CC_SPIKE_COMPARE") {
        let after = std::env::args()
            .nth(1)
            .expect("the file after, as the first argument");
        let (b, a) = (
            std::fs::read(&before).unwrap(),
            std::fs::read(&after).unwrap(),
        );
        println!(
            "{}",
            serde_json::to_string_pretty(&compare(&b, &a)).unwrap()
        );
        return;
    }
    let files: Vec<PathBuf> = std::env::var("CC_SPIKE_FILES")
        .expect("CC_SPIKE_FILES: the files to open, one path a line")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(PathBuf::from)
        .collect();
    let out = PathBuf::from(std::env::var("CC_SPIKE_OUT").expect("CC_SPIKE_OUT: where to write"));
    std::fs::create_dir_all(&out).expect("CC_SPIKE_OUT");
    let mut files = files;
    // A copy of a file with another party's tracked replacement and a comment on it, when asked for.
    if let Ok(from) = std::env::var("CC_SPIKE_MARKUP_FROM") {
        let from = PathBuf::from(from);
        let paragraph = std::env::var("CC_SPIKE_MARKUP_PARAGRAPH")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(4usize);
        let bytes = std::fs::read(&from).expect("CC_SPIKE_MARKUP_FROM");
        let marked = cc_office::replace_paragraph_tracked(
            &bytes,
            &cc_office::ParagraphTarget::Index(paragraph),
            "This paragraph is replaced by the other side, as a tracked change.",
            &cc_office::Revision {
                author: "Other Side (invented)".into(),
                date: "2026-11-08T09:00:00Z".into(),
            },
            Some(&cc_office::Explanation {
                why: "We cannot accept this clause as drafted.".into(),
                sources: vec![],
            }),
        )
        .expect("the other side's markup");
        let path = out.join(format!("{}-marked.docx", stem(&from)));
        std::fs::write(&path, marked).expect("write the marked copy");
        files.push(path);
    }
    let assets = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ui/dist-spike/assets"
    ));
    let limit = std::env::var("CC_SPIKE_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(600u64);
    tauri::Builder::default()
        .manage(Spike {
            files,
            out,
            assets,
            report: Mutex::new(vec![]),
            started: Instant::now(),
        })
        .invoke_handler(tauri::generate_handler![
            spike_name,
            spike_file,
            spike_font,
            spike_note,
            spike_saved,
            spike_saved_none,
            spike_done
        ])
        .setup(move |app| {
            // `CC_SPIKE_PAGE=caret.html` runs Spike S173's probes (an answer at the cursor, its claims anchored).
            let page = std::env::var("CC_SPIKE_PAGE").unwrap_or_else(|_| "index.html".into());
            tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App(page.into()))
                .title("Spike S4: the Word editor in the window")
                .inner_size(1280.0, 900.0)
                .on_navigation(|url| {
                    if url.path().starts_with("/__diag") {
                        eprintln!(
                            "spike: diag {}",
                            url.query().map(percent_decode).unwrap_or_default()
                        );
                        return false;
                    }
                    let ok = causal_companion::is_own_origin(url.as_str());
                    eprintln!(
                        "spike: navigation to {url}: {}",
                        if ok { "allowed" } else { "refused" }
                    );
                    ok
                })
                .on_page_load(|w, p| {
                    eprintln!("spike: page {:?} {}", p.event(), p.url());
                    if matches!(p.event(), tauri::webview::PageLoadEvent::Finished) {
                        let w = w.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(4));
                            let _ = w.eval(DIAG_EVAL);
                        });
                    }
                })
                .build()?;
            // A window that never finishes is stopped and reported.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(limit));
                let spike = handle.state::<Spike>();
                spike
                    .push(json!({"event": "stopped", "why": format!("not done within {limit} s")}));
                spike.write_report();
                handle.exit(2);
            });
            Ok(())
        })
        .run(tauri::generate_context!("editor-spike/tauri.conf.json"))
        .unwrap_or_else(|e| panic!("the spike could not start: {e}"));
}
