//! A web address saved into the Working Folder (S169): a page as its HTML named from its title, a document
//! as itself, mapped like any file, fetched again only when asked; and each failure, nothing saved.

use super::*;
use crate::IfMissing;
use cc_catalogue::Catalogued;
use cc_keychain::MockKeychain;
use cc_store::testing::TempDir;

fn project(t: &TempDir) -> (App, String, PathBuf) {
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        "the test",
    )
    .expect("open");
    let dir = t.path().join("Harbour reply");
    std::fs::create_dir_all(&dir).expect("dir");
    let p = app.new_project("Reply", &dir).expect("made");
    (app, p.id, dir.canonicalize().expect("absolute"))
}

fn page(status: u16, content_type: &str, body: &[u8]) -> Fetched {
    Fetched {
        status,
        content_type: Some(content_type.into()),
        body: body.to_vec(),
    }
}

#[test]
fn a_page_is_saved_as_its_html_named_from_its_title_and_mapped_like_any_file() {
    let t = TempDir::new("web-page").expect("temp");
    let (app, id, dir) = project(&t);
    let store = app.open_project(&id).expect("store");
    let html = b"<html><head><title>Harbour lighting: invitation to quote</title></head><body><p>Lanterns by the estuary, delivered by May.</p></body></html>";
    let saved = save_in(
        &store,
        "https://buyer.example/notices/42",
        &page(200, "text/html; charset=utf-8", html),
        false,
    )
    .expect("saved");
    assert_eq!(
        saved.file,
        dir.join("Harbour lighting- invitation to quote.html")
    );
    assert_eq!(std::fs::read(&saved.file).expect("read"), html.to_vec());
    assert_eq!(saved.url, "https://buyer.example/notices/42");
    assert_eq!(pages_in(&store).expect("pages").len(), 1);

    // A document is saved as itself, named from the address.
    let pdf = save_in(
        &store,
        "https://buyer.example/files/Terms%20of%20reference.pdf",
        &page(200, "application/pdf", b"%PDF-1.4 not really"),
        false,
    )
    .expect("saved");
    assert_eq!(pdf.file, dir.join("Terms of reference.pdf"));
    drop(store);

    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&id).expect("store");
    assert_eq!(
        cc_ingest::search(&store, "estuary", 5)
            .expect("search")
            .len(),
        1,
        "read like any file"
    );

    // Saved before: refused unless fetched again, which replaces it.
    let again = page(
        200,
        "text/html",
        b"<title>Harbour lighting: invitation to quote</title><p>Changed.</p>",
    );
    let err =
        save_in(&store, "https://buyer.example/notices/42", &again, false).expect_err("before");
    assert_eq!(err.entry().problem, "app/web-saved-before");
    assert!(err.entry().next_step.starts_with("Use Fetch again"));
    let replaced =
        save_in(&store, "https://buyer.example/notices/42", &again, true).expect("again");
    assert_eq!(replaced.file, saved.file, "the same file, replaced");
    assert_eq!(std::fs::read(&saved.file).expect("read"), again.body);
}

#[test]
fn a_refusal_a_type_not_read_a_bad_address_or_offline_saves_nothing() {
    let t = TempDir::new("web-fail").expect("temp");
    let (app, id, dir) = project(&t);
    let store = app.open_project(&id).expect("store");
    let err = save_in(
        &store,
        "https://buyer.example/gone",
        &page(404, "text/html", b"Not Found"),
        false,
    )
    .expect_err("refused");
    assert_eq!(
        err.entry().message,
        "https://buyer.example/gone answered 404 (“Not Found”), so nothing was saved."
    );
    let err = save_in(
        &store,
        "https://buyer.example/app.zip",
        &page(200, "application/zip", b"PK"),
        false,
    )
    .expect_err("not read");
    assert_eq!(err.entry().problem, "app/web-type-unread");
    assert_eq!(
        std::fs::read_dir(&dir).expect("dir").count(),
        0,
        "nothing saved"
    );
    drop(store);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let err = rt
        .block_on(app.add_web_address(&id, "ftp://buyer.example/file", false))
        .expect_err("address");
    assert_eq!(err.entry().problem, "app/not-a-web-address");
    app.gateway().set_mode(cc_egress::Mode::Offline);
    let err = rt
        .block_on(app.add_web_address(&id, "https://buyer.example/notices/42", false))
        .expect_err("offline");
    assert_eq!(err.entry().problem, "app/web-offline");
    assert_eq!(
        err.entry().next_step,
        "Change it in Settings › Internet access, then add the address again."
    );
    assert!(app.web_pages(&id).expect("pages").is_empty());
}
