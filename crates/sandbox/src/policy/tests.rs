//! Each policy's profile, read as rules: refused by default, the person's folders refused before the
//! policy's own are allowed, writes only where the policy writes, and the network only to the proxy.

use super::*;

fn all(proxy: Option<u16>) -> Vec<Policy> {
    #[allow(unused_mut)]
    let mut all = vec![
        Policy::Parser {
            file: "/p/doc.pdf".into(),
        },
        Policy::ModelWorker {
            models: "/d/models".into(),
        },
        Policy::ReadOnlyCommand {
            project: "/h/project".into(),
        },
        Policy::ProjectCommand {
            project: "/h/project".into(),
            writes_project: false,
            proxy,
        },
        Policy::AddOn {
            code: vec!["/a/code".into()],
            proxy,
        },
    ];
    // The OCR worker's, only with the `ocr` feature (ADR 0098).
    #[cfg(feature = "ocr")]
    all.push(ocr());
    all
}

#[cfg(feature = "ocr")]
fn ocr() -> Policy {
    Policy::Ocr {
        file: "/p/scan.pdf".into(),
        caches: "/h/Library/Caches".into(),
    }
}

fn of(policy: &Policy) -> String {
    profile(
        policy,
        Path::new("/bin/cat"),
        Path::new("/d/scratch"),
        &[PathBuf::from("/h"), PathBuf::from("/d")],
    )
}

#[test]
fn every_profile_refuses_by_default_and_reaches_no_network() {
    for policy in all(None) {
        let p = of(&policy);
        assert!(p.starts_with("(version 1)\n(deny default)\n"), "{p}");
        assert!(!p.contains("(allow default)"), "{p}");
        // No rule allows the network; the parser's names it only to end the parser that reaches for it.
        let network: Vec<&str> = p.lines().filter(|l| l.contains("network")).collect();
        if policy.ends_on_network() {
            assert_eq!(network, ENDS_ON_NETWORK.lines().collect::<Vec<_>>());
        } else {
            assert!(network.is_empty(), "{}: {network:?}", policy.name());
        }
        // No child leaves its process group by the calls that would take it out of the run's.
        assert!(
            p.contains("(deny syscall-unix (syscall-number SYS_setsid SYS_setpgid))\n"),
            "{p}"
        );
        // The person's folders are refused, and only then is the policy's own allowed.
        let home = p.find(r#"(deny file-read* (subpath "/h"))"#).expect("home");
        let data = p.find(r#"(deny file-read* (subpath "/d"))"#).expect("data");
        let first_allowed = p.find("(allow process-exec file-read*").expect("program");
        assert!(home < first_allowed && data < first_allowed, "{p}");
    }
}

#[test]
fn each_policy_reads_and_writes_only_its_own() {
    let [parser, worker, read_only, command, add_on] =
        <[Policy; 5]>::try_from(all(None)[..5].to_vec()).expect("five");
    let p = of(&parser);
    assert!(
        p.contains(r#"(allow file-read* (subpath "/p/doc.pdf"))"#),
        "{p}"
    );
    assert!(!p.contains("file-write* "), "{p}");
    assert!(
        !p.contains("(allow process-fork)"),
        "a worker starts nothing: {p}"
    );
    let p = of(&worker);
    assert!(
        p.contains(r#"(allow file-read* (subpath "/d/models"))"#),
        "{p}"
    );
    assert!(!p.contains("file-write* "), "{p}");
    let p = of(&read_only);
    assert!(p.contains(r#"(subpath "/h/project"))"#), "{p}");
    assert!(p.contains(r#"(subpath "/d/scratch"))"#), "{p}");
    assert!(
        !p.contains("file-write* "),
        "a read-only command writes nothing: {p}"
    );
    let p = of(&command);
    assert!(
        p.contains(r#"(allow file-write* (subpath "/d/scratch"))"#),
        "{p}"
    );
    assert!(
        !p.contains(r#"(allow file-write* (subpath "/h/project"))"#),
        "{p}"
    );
    let p = of(&Policy::ProjectCommand {
        project: "/h/project".into(),
        writes_project: true,
        proxy: None,
    });
    assert!(
        p.contains(r#"(allow file-write* (subpath "/h/project"))"#),
        "{p}"
    );
    let p = of(&add_on);
    assert!(p.contains(r#"(subpath "/a/code"))"#), "{p}");
    assert!(
        p.contains(r#"(allow file-write* (subpath "/d/scratch"))"#),
        "{p}"
    );
    // The OCR worker reads its one file and writes only its scratch folder, where a page's picture goes.
    #[cfg(feature = "ocr")]
    {
        let p = of(&ocr());
        assert!(
            p.contains(r#"(allow file-read* (subpath "/p/scan.pdf"))"#),
            "{p}"
        );
        assert!(
            p.contains(r#"(allow file-write* (subpath "/d/scratch"))"#),
            "{p}"
        );
        assert!(
            !p.contains("(allow process-fork)"),
            "a worker starts nothing: {p}"
        );
    }
    // Only the one file is written outside them: the system's empty sink.
    for p in all(None).iter().map(of) {
        let writes: Vec<&str> = p.lines().filter(|l| l.contains("file-write")).collect();
        assert!(
            writes.iter().all(|l| l.contains("/dev/null")
                || l.contains("/d/scratch")
                || l.contains("/h/project")),
            "{writes:?}"
        );
    }
}

#[test]
fn the_network_is_the_proxys_local_port_and_nothing_else() {
    for policy in all(Some(4711)) {
        let p = of(&policy);
        let network: Vec<&str> = p.lines().filter(|l| l.contains("network")).collect();
        if matches!(policy, Policy::ProjectCommand { .. } | Policy::AddOn { .. }) {
            assert_eq!(
                network,
                [r#"(allow network-outbound (remote ip "localhost:4711"))"#],
                "{}",
                policy.name()
            );
        } else if policy.ends_on_network() {
            assert_eq!(network, ENDS_ON_NETWORK.lines().collect::<Vec<_>>());
        } else {
            assert!(network.is_empty(), "{}: {network:?}", policy.name());
        }
    }
}

#[test]
fn only_the_parser_and_the_ocr_worker_are_ended_by_the_system_when_they_reach_for_the_network() {
    for policy in all(Some(4711)) {
        let p = of(&policy);
        if !matches!(policy, Policy::Parser { .. }) && policy.name() != "OCR worker" {
            assert!(!policy.ends_on_network(), "{}", policy.name());
            assert!(!p.contains("send-signal"), "{}: {p}", policy.name());
            continue;
        }
        assert!(policy.ends_on_network());
        // Straight after the refusal of everything, so no later rule that allows is passed over, and
        // every kind of network reach is ended on: only the system's log's socket is refused quietly.
        assert!(
            p.starts_with(
                "(version 1)\n(deny default)\n\
                 (deny network* (with send-signal SIGKILL))\n\
                 (deny network-outbound (literal \"/private/var/run/syslog\"))\n\
                 (allow sysctl-read)\n"
            ),
            "{p}"
        );
        assert!(!p.contains("(allow network"), "{p}");
    }
}

#[test]
fn the_folders_above_a_granted_one_are_looked_at_never_listed() {
    let p = of(&Policy::ReadOnlyCommand {
        project: "/h/project".into(),
    });
    assert!(
        p.contains(r#"(allow file-read-metadata (literal "/h"))"#),
        "{p}"
    );
    assert!(!p.contains(r#"(allow file-read* (subpath "/h"))"#), "{p}");
    // The folders above the system's own too: a developer tool resolves its own path through them.
    for above in ["/Library", "/Library/Developer", "/private/var"] {
        assert!(
            p.contains(&format!(
                r#"(allow file-read-metadata (literal "{above}"))"#
            )),
            "{above}: {p}"
        );
        assert!(
            !p.contains(&format!(r#"(subpath "{above}")"#)),
            "{above}: {p}"
        );
    }
}

#[test]
fn a_folder_that_holds_the_home_or_data_folder_is_never_granted() {
    let never = [
        PathBuf::from("/Users/a"),
        PathBuf::from("/Users/a/Library/data"),
    ];
    let scratch = Path::new("/Users/a/Library/data/projects/p/scratch");
    for project in ["/Users/a", "/Users", "/", "/Users/a/Library"] {
        let why = unsafe_grant(
            &Policy::ReadOnlyCommand {
                project: project.into(),
            },
            scratch,
            &never,
        );
        assert!(
            why.is_some_and(|w| w.contains("which no child may read")),
            "{project}"
        );
    }
    // A project inside the home folder, and a scratch folder inside the data folder, are fine.
    assert_eq!(
        unsafe_grant(
            &Policy::ProjectCommand {
                project: "/Users/a/Documents/p".into(),
                writes_project: true,
                proxy: None,
            },
            scratch,
            &never
        ),
        None
    );
}

#[test]
fn a_quote_in_a_path_cannot_end_the_profiles_string() {
    let p = of(&Policy::Parser {
        file: "/p/a\"b\\c".into(),
    });
    assert!(p.contains(r#"(subpath "/p/a\"b\\c")"#), "{p}");
}

/// Without the `ocr` feature, the default (ADR 0098), there is no OCR worker's policy, and no policy
/// grants the neural engine, the graphics processor or any device client.
#[cfg(not(feature = "ocr"))]
#[test]
fn without_the_ocr_feature_no_policy_reaches_the_neural_engine_or_the_graphics_processor() {
    for policy in all(Some(4711)) {
        assert_ne!(policy.name(), "OCR worker");
        let p = of(&policy);
        for granted in [
            "appleneuralengine",
            "iokit-open",
            "AGXDevice",
            "IOGPU",
            "e5bundlecache",
        ] {
            assert!(!p.contains(granted), "{}: {p}", policy.name());
        }
    }
}

#[cfg(feature = "ocr")]
#[test]
fn the_ocr_worker_is_given_the_recogniser_and_its_compiled_models_and_nothing_else() {
    let parser = of(&Policy::Parser {
        file: "/p/scan.pdf".into(),
    });
    let ocr = of(&Policy::Ocr {
        file: "/p/scan.pdf".into(),
        caches: "/h/Library/Caches".into(),
    });
    // What it has that the parser has not, rule by rule: nothing else is allowed it.
    let mut added: Vec<&str> = ocr
        .lines()
        .filter(|l| !parser.lines().any(|p| p == *l))
        .collect();
    added.sort_unstable();
    assert_eq!(
        added,
        [
            r#"(allow file-read* (literal "/bin"))"#,
            r##"(allow file-read* (regex #"^/h/Library/Caches/[^/]+/com\.apple\.e5rt\.e5bundlecache(/.*)?$"))"##,
            r#"(allow file-read* (subpath "/d/scratch"))"#,
            r#"(allow file-read-metadata (literal "/d"))"#,
            r#"(allow file-write* (subpath "/d/scratch"))"#,
            r#"(allow iokit-open (iokit-user-client-class "H11ANEInDirectPathClient" "H1xANELoadBalancerDirectPathClient" "AGXDeviceUserClient" "IOGPUDeviceUserClient" "IOSurfaceRootUserClient"))"#,
            r#"(allow mach-lookup (global-name "com.apple.appleneuralengine"))"#,
        ],
        "{ocr}"
    );
    // The compiled models are read after the home folder is refused, and never written.
    let home = ocr
        .find(r#"(deny file-read* (subpath "/h"))"#)
        .expect("home");
    let models = ocr.find("e5bundlecache").expect("models");
    assert!(home < models, "{ocr}");
    // A caches folder whose name could end the pattern's string is given nothing.
    let odd = of(&Policy::Ocr {
        file: "/p/scan.pdf".into(),
        caches: "/h/a\"b/Caches".into(),
    });
    assert!(!odd.contains("regex"), "{odd}");
    // A character that means something in a pattern matches only itself.
    assert_eq!(
        pattern(Path::new("/h/a.b (c)/Caches/")).as_deref(),
        Some(r"/h/a\.b \(c\)/Caches")
    );
}
