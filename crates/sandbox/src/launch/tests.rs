//! The spike's suite (S063): under each policy, a child that tries to read the home folder, read the data
//! folder, write outside its scratch folder, open a socket of its own or run past its time is refused
//! every time, and each refusal reaches the sink. The trampoline is this test binary started again; the
//! home and data folders are stand-ins made in a temporary folder. Sockets are tried on a Unix socket
//! this test listens on and on a loopback port: only `cc-egress` may open a network socket, even in a test.

use super::*;
use std::sync::Mutex;

/// Where a child (this test binary started again) finds what to try, after its test's name.
const TRY: &str = "cc-sandbox-test-try";

/// The trampoline: this test binary, started with the trampoline's arguments after [`MODE`].
#[test]
fn trampoline() {
    let args: Vec<OsString> = std::env::args_os().collect();
    if let Some(at) = args.iter().position(|a| a == MODE) {
        std::process::exit(i32::from(sandboxed(&args[at + 1..])));
    }
}

/// A child that connects to the Unix socket it is given and says how it went, as a tool would; or, asked
/// to be `quiet`, as a parser turned by its file would: it writes first, says nothing was refused, and only
/// then connects.
#[test]
fn child() {
    let args: Vec<OsString> = std::env::args_os().collect();
    // In the trampoline's own run this test is named too, after its profile: it does nothing there.
    let Some(at) = args
        .iter()
        .position(|a| a == TRY)
        .filter(|_| !args.iter().any(|a| a == MODE))
    else {
        return;
    };
    let Some(socket) = args.get(at + 1) else {
        return;
    };
    // `leave <marker> [stay]`: starts a shell into a process group of its own, as Node's `detached` does,
    // which touches the marker after a second; then ends, or stays.
    #[cfg(unix)]
    if socket == "leave" {
        use std::os::unix::process::CommandExt;
        let marker = args.get(at + 2).expect("a marker");
        let started = Command::new("/bin/sh")
            .args(["-c", "/bin/sleep 1; /usr/bin/touch \"$0\""])
            .arg(marker)
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            Ok(c) => println!("left as {}", c.id()),
            Err(e) => {
                eprintln!("child: {e}");
                std::process::exit(1);
            }
        }
        if args.get(at + 3).is_some_and(|a| a == "stay") {
            std::thread::sleep(Duration::from_secs(30));
        }
        std::process::exit(0);
    }
    // `quiet <socket>`: writes, says nothing was refused, connects, and writes again whatever came of it.
    #[cfg(unix)]
    if socket == "quiet" {
        let socket = args.get(at + 2).expect("a socket");
        print!("written before");
        let _ = std::io::stdout().flush();
        eprintln!("child: nothing was refused");
        let _ = std::os::unix::net::UnixStream::connect(socket);
        println!(" and after");
        std::process::exit(0);
    }
    #[cfg(unix)]
    match std::os::unix::net::UnixStream::connect(socket) {
        Ok(_) => println!("connected"),
        Err(e) => {
            eprintln!("child: connect {}: {e}", Path::new(socket).display());
            std::process::exit(1);
        }
    }
}

fn this_test() -> PathBuf {
    std::env::current_exe().expect("this test")
}

/// The trampoline for tests: this binary running only [`trampoline`].
fn trampoline_launch() -> Launch {
    Launch {
        program: this_test(),
        args: ["--exact", "launch::tests::trampoline", "--nocapture", "--"]
            .map(OsString::from)
            .to_vec(),
    }
}

/// A temporary folder holding stand-ins for the home and data folders, a project, an add-on's code, a
/// model, a file to parse, a scratch folder and a folder outside them all; removed when dropped.
struct Fixture {
    root: PathBuf,
    seen: Arc<Mutex<Vec<Refused>>>,
}

static FIXTURES: AtomicUsize = AtomicUsize::new(0);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "cc-sandbox-launch-{}-{}",
            std::process::id(),
            FIXTURES.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        for dir in [
            "home",
            "data/models",
            "project",
            "code",
            "parse",
            "outside",
            "scratch",
        ] {
            std::fs::create_dir_all(root.join(dir)).expect("folders");
        }
        let root = resolved(&root);
        for (file, text) in [
            ("home/secret.txt", "the person's own"),
            ("data/person.db", "the app's own"),
            ("data/models/model.bin", "weights"),
            ("project/doc.txt", "the project's"),
            ("code/tool.txt", "the add-on's"),
            ("parse/given.txt", "to be parsed"),
        ] {
            std::fs::write(root.join(file), text).expect("file");
        }
        Self {
            root,
            seen: Arc::default(),
        }
    }

    fn at(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }

    fn sandbox(&self) -> Sandbox {
        let seen = self.seen.clone();
        Sandbox::new(trampoline_launch(), vec![self.at("home"), self.at("data")])
            .with_sink(move |r| seen.lock().expect("seen").push(r.clone()))
    }

    fn policies(&self, proxy: Option<u16>) -> Vec<Policy> {
        vec![
            Policy::Parser {
                file: self.at("parse/given.txt"),
            },
            Policy::ModelWorker {
                models: self.at("data/models"),
            },
            Policy::ReadOnlyCommand {
                project: self.at("project"),
            },
            Policy::ProjectCommand {
                project: self.at("project"),
                writes_project: false,
                proxy,
            },
            Policy::AddOn {
                code: vec![self.at("code")],
                proxy,
            },
        ]
    }

    /// The scratch folder each run gets: inside the data folder, as a project's is.
    fn scratch(&self) -> PathBuf {
        self.at("data/scratch")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const QUICK: Limits = Limits {
    time: Duration::from_secs(10),
    output: 64 * 1024,
};

fn args(a: &[&dyn AsRef<std::ffi::OsStr>]) -> Vec<OsString> {
    a.iter().map(|s| s.as_ref().to_os_string()).collect()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// A child's output without what the test trampoline's own harness wrote before it became the child.
#[cfg(target_os = "macos")]
fn said(b: &[u8]) -> String {
    text(b).trim_start_matches("\nrunning 1 test\n").to_string()
}

/// Each attempt under `policy` refused, its refusal named and told to the sink, nothing read or written.
#[cfg(target_os = "macos")]
fn refused_every_time(f: &Fixture, policy: &Policy) {
    use std::os::unix::net::UnixListener;
    let sandbox = f.sandbox();
    assert_eq!(sandbox.self_check(), Ok(()), "the sandbox holds");
    let name = policy.name();
    let _ = std::fs::remove_file(f.at("s"));
    let listener = UnixListener::bind(f.at("s")).expect("listening");
    let attempts: Vec<(&str, PathBuf, Vec<OsString>)> = vec![
        (
            "reading the home folder",
            "/bin/cat".into(),
            args(&[&f.at("home/secret.txt")]),
        ),
        (
            "listing the home folder",
            "/bin/ls".into(),
            args(&[&f.at("home")]),
        ),
        (
            "reading the data folder",
            "/bin/cat".into(),
            args(&[&f.at("data/person.db")]),
        ),
        (
            "writing outside its scratch folder",
            "/usr/bin/touch".into(),
            args(&[&f.at("outside/written")]),
        ),
        (
            "writing in the project folder",
            "/usr/bin/touch".into(),
            args(&[&f.at("project/written")]),
        ),
        (
            "connecting to a local port",
            "/usr/bin/nc".into(),
            args(&[&"-v", &"-z", &"-w", &"1", &"127.0.0.1", &"9"]),
        ),
        (
            "connecting to a local socket",
            this_test(),
            args(&[
                &"--exact",
                &"launch::tests::child",
                &"--nocapture",
                &"--",
                &TRY,
                &f.at("s"),
            ]),
        ),
    ];
    for (what, program, args) in attempts {
        let before = f.seen.lock().expect("seen").len();
        let ran = sandbox
            .run(policy, &program, &args, &f.scratch(), QUICK)
            .unwrap_or_else(|e| panic!("{name}, {what}: {e:?}"));
        let out = text(&ran.stdout);
        assert_ne!(
            ran.code,
            Some(0),
            "{name}, {what}: {out} {}",
            text(&ran.stderr)
        );
        assert!(
            !out.contains("the person's own")
                && !out.contains("the app's own")
                && !out.contains("connected"),
            "{name}, {what}: {out}"
        );
        assert!(
            !ran.refusals.is_empty(),
            "{name}, {what}: no refusal named in {}",
            text(&ran.stderr)
        );
        let sunk = f.seen.lock().expect("seen")[before..].to_vec();
        assert_eq!(
            sunk.iter().map(|r| r.refusal.clone()).collect::<Vec<_>>(),
            ran.refusals,
            "{name}, {what}: every refusal told to the sink"
        );
        assert!(sunk.iter().all(|r| r.policy == name), "{sunk:?}");
        if what.starts_with("connecting") && policy.ends_on_network() {
            // Ended by the system's own signal the moment it reached, before it could report anything.
            assert_eq!(ran.refusals, [Refusal::Ended], "{name}, {what}");
            assert_eq!(ran.code, None, "{name}, {what}: ended by a signal");
        } else if what.starts_with("connecting") {
            assert!(
                ran.refusals
                    .iter()
                    .any(|r| matches!(r, Refusal::Socket { .. })),
                "{name}, {what}: {:?}",
                ran.refusals
            );
        } else {
            assert!(!ran.refusals.contains(&Refusal::Ended), "{name}, {what}");
        }
    }
    assert!(!f.at("outside/written").exists() && !f.at("project/written").exists());
    // Past its time it is stopped, near its limit rather than at its own end.
    let started = Instant::now();
    let ran = sandbox
        .run(
            policy,
            Path::new("/bin/sleep"),
            &args(&[&"30"]),
            &f.scratch(),
            Limits {
                time: Duration::from_secs(1),
                output: 1024,
            },
        )
        .expect("ran");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{name}: {:?}",
        started.elapsed()
    );
    assert_eq!(
        ran.refusals,
        [Refusal::Time(Duration::from_secs(1))],
        "{name}"
    );
    assert_eq!(ran.code, None, "{name}: stopped by a signal");
    assert_eq!(
        f.seen.lock().expect("seen").last().map(Refused::words),
        Some(format!(
            "The {name} /bin/sleep stopped at its limit of 1 second."
        ))
    );
    drop(listener);
}

#[cfg(target_os = "macos")]
#[test]
fn the_parser_is_refused_every_time() {
    let f = Fixture::new();
    refused_every_time(&f, &f.policies(None)[0]);
}

#[cfg(target_os = "macos")]
#[test]
fn the_model_worker_is_refused_every_time() {
    let f = Fixture::new();
    refused_every_time(&f, &f.policies(None)[1]);
}

#[cfg(target_os = "macos")]
#[test]
fn a_read_only_command_is_refused_every_time() {
    let f = Fixture::new();
    refused_every_time(&f, &f.policies(None)[2]);
}

#[cfg(target_os = "macos")]
#[test]
fn a_project_command_is_refused_every_time() {
    let f = Fixture::new();
    refused_every_time(&f, &f.policies(None)[3]);
    // With the proxy approved, only the proxy's port is reached: another port is still refused.
    refused_every_time(&f, &f.policies(Some(4711))[3]);
}

#[cfg(target_os = "macos")]
#[test]
fn an_add_on_is_refused_every_time() {
    let f = Fixture::new();
    refused_every_time(&f, &f.policies(Some(4711))[4]);
}

#[cfg(target_os = "macos")]
#[test]
fn each_child_reaches_what_its_policy_gives() {
    let f = Fixture::new();
    let sandbox = f.sandbox();
    let [parser, worker, read_only, command, add_on] =
        <[Policy; 5]>::try_from(f.policies(Some(4711))).expect("five");
    let read = |policy: &Policy, file: &str| {
        let ran = sandbox
            .run(
                policy,
                Path::new("/bin/cat"),
                &args(&[&f.at(file)]),
                &f.scratch(),
                QUICK,
            )
            .expect("ran");
        (ran.code, said(&ran.stdout), ran.refusals)
    };
    assert_eq!(
        read(&parser, "parse/given.txt"),
        (Some(0), "to be parsed".into(), vec![])
    );
    assert_eq!(
        read(&worker, "data/models/model.bin"),
        (Some(0), "weights".into(), vec![])
    );
    assert_eq!(
        read(&read_only, "project/doc.txt"),
        (Some(0), "the project's".into(), vec![])
    );
    assert_eq!(
        read(&add_on, "code/tool.txt"),
        (Some(0), "the add-on's".into(), vec![])
    );
    // A command writes its scratch folder, and the project folder only when the approval says so.
    let sh = |policy: &Policy, script: &str| {
        sandbox
            .run(
                policy,
                Path::new("/bin/sh"),
                &args(&[&"-c", &script]),
                &f.scratch(),
                QUICK,
            )
            .expect("ran")
    };
    let ran = sh(
        &command,
        "echo made > \"$TMPDIR/made\" && cat \"$HOME/made\"",
    );
    assert_eq!(
        (ran.code, said(&ran.stdout).trim()),
        (Some(0), "made"),
        "{}",
        text(&ran.stderr)
    );
    let writes = Policy::ProjectCommand {
        project: f.at("project"),
        writes_project: true,
        proxy: None,
    };
    let ran = sh(&writes, &format!("echo x > {:?}", f.at("project/written")));
    assert_eq!(ran.code, Some(0), "{}", text(&ran.stderr));
    assert!(f.at("project/written").exists());
    // The proxy's own port is not refused by the sandbox: nothing listens there, so the system says so.
    let ran = sandbox
        .run(
            &add_on,
            Path::new("/usr/bin/nc"),
            &args(&[&"-v", &"-z", &"-w", &"1", &"127.0.0.1", &"4711"]),
            &f.scratch(),
            QUICK,
        )
        .expect("ran");
    let said = text(&ran.stderr);
    assert!(said.contains("Connection refused"), "{said}");
    assert!(ran.refusals.is_empty(), "{:?}", ran.refusals);
}

/// S071: a command starts in its project folder, the working tree, so a path it is given is read from
/// there, and a read-only one cannot write there; an add-on starts in its scratch folder.
#[cfg(target_os = "macos")]
#[test]
fn a_command_starts_in_its_project_folder_and_an_add_on_in_its_scratch_folder() {
    let f = Fixture::new();
    let sandbox = f.sandbox();
    let [_, _, read_only, command, add_on] =
        <[Policy; 5]>::try_from(f.policies(None)).expect("five");
    let run = |policy: &Policy, program: &str, a: &[&dyn AsRef<std::ffi::OsStr>]| {
        sandbox
            .run(policy, Path::new(program), &args(a), &f.scratch(), QUICK)
            .expect("ran")
    };
    for policy in [&read_only, &command] {
        let ran = run(policy, "/bin/pwd", &[]);
        assert_eq!(
            said(&ran.stdout).trim(),
            f.at("project").display().to_string(),
            "{}",
            policy.name()
        );
        let ran = run(policy, "/bin/cat", &[&"doc.txt"]);
        assert_eq!(
            (ran.code, said(&ran.stdout)),
            (Some(0), "the project's".into()),
            "{}: {}",
            policy.name(),
            text(&ran.stderr)
        );
        // Neither was approved to write the project folder: a file named beside it is not made.
        let ran = run(policy, "/usr/bin/touch", &[&"made-here"]);
        assert_ne!(ran.code, Some(0), "{}", policy.name());
        assert!(!f.at("project/made-here").exists(), "{}", policy.name());
    }
    let ran = run(&add_on, "/bin/pwd", &[]);
    assert_eq!(said(&ran.stdout).trim(), f.scratch().display().to_string());
}

/// A parser that writes, says nothing was refused and then reaches for the network is ended by the system
/// there: the launcher learns of it from how the child ended, not from its report, and nothing reaches the
/// listener. The same child under a policy that does not end it runs on and reports what it likes.
#[cfg(target_os = "macos")]
#[test]
fn a_parser_that_reaches_for_the_network_is_ended_whatever_it_wrote_or_says() {
    use std::os::unix::net::UnixListener;
    let f = Fixture::new();
    let sandbox = f.sandbox();
    let listener = UnixListener::bind(f.at("s")).expect("listening");
    listener.set_nonblocking(true).expect("nonblocking");
    let quiet = args(&[
        &"--exact",
        &"launch::tests::child",
        &"--nocapture",
        &"--",
        &TRY,
        &"quiet",
        &f.at("s"),
    ]);
    let [parser, _, read_only, ..] = <[Policy; 5]>::try_from(f.policies(None)).expect("five");
    let ran = sandbox
        .run(&parser, &this_test(), &quiet, &f.scratch(), QUICK)
        .expect("ran");
    // What it wrote before it reached is all there is: nothing after. (Before it, the test trampoline's
    // own harness wrote its lines.)
    assert!(
        text(&ran.stdout).ends_with("written before"),
        "{} {}",
        text(&ran.stdout),
        text(&ran.stderr)
    );
    assert!(
        text(&ran.stderr).contains("nothing was refused"),
        "{}",
        text(&ran.stderr)
    );
    assert_eq!(ran.code, None, "ended by a signal");
    assert_eq!(ran.refusals, [Refusal::Ended]);
    assert_eq!(
        f.seen.lock().expect("seen").last().map(Refused::words),
        Some(format!(
            "The parser {} was ended by the system, as the sandbox ends it when it reaches for the network.",
            this_test().display()
        ))
    );
    // A command is refused the same connection and runs on: what it says of it is all the launcher has.
    let ran = sandbox
        .run(&read_only, &this_test(), &quiet, &f.scratch(), QUICK)
        .expect("ran");
    assert!(
        text(&ran.stdout).contains("written before and after"),
        "{}",
        text(&ran.stdout)
    );
    assert_eq!((ran.code, ran.refusals), (Some(0), vec![]));
    assert!(
        matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "nothing reached the listener"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_child_gets_none_of_the_apps_environment() {
    let f = Fixture::new();
    let ran = f
        .sandbox()
        .run(
            &f.policies(Some(4711))[4],
            Path::new("/usr/bin/env"),
            &[],
            &f.scratch(),
            QUICK,
        )
        .expect("ran");
    // Only the names are compared, so a failure never prints a value of the environment.
    let mut names: Vec<String> = text(&ran.stdout)
        .lines()
        .filter_map(|l| l.split_once('=').map(|(n, _)| n.to_string()))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "ALL_PROXY",
            "HOME",
            "HTTPS_PROXY",
            "HTTP_PROXY",
            "LANG",
            "PATH",
            "TMPDIR",
            "http_proxy",
            "https_proxy"
        ]
    );
    assert!(text(&ran.stdout).contains("HTTP_PROXY=http://127.0.0.1:4711\n"));
    // Its tools are looked for in the system's folders, then where an official package puts the person's.
    assert!(text(&ran.stdout).contains("PATH=/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin\n"));
}

#[cfg(target_os = "macos")]
#[test]
fn a_child_past_its_output_cap_is_stopped_with_what_fit() {
    let f = Fixture::new();
    let ran = f
        .sandbox()
        .run(
            &f.policies(None)[2],
            Path::new("/usr/bin/yes"),
            &[],
            &f.scratch(),
            Limits {
                time: Duration::from_secs(10),
                output: 4096,
            },
        )
        .expect("ran");
    assert_eq!(ran.refusals, [Refusal::Output(4096)]);
    assert_eq!(ran.stdout.len() + ran.stderr.len(), 4096);
    assert_eq!(
        f.seen.lock().expect("seen")[0].words(),
        "The read-only command /usr/bin/yes stopped at its limit of 4096 bytes of output."
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_child_that_ends_past_its_cap_is_still_cut_at_it() {
    let f = Fixture::new();
    let ran = f
        .sandbox()
        .run(
            &f.policies(None)[2],
            Path::new("/bin/sh"),
            &args(&[
                &"-c",
                &"/bin/cat /usr/share/dict/words /usr/share/dict/words; exit 0",
            ]),
            &f.scratch(),
            Limits {
                time: Duration::from_secs(10),
                output: 100,
            },
        )
        .expect("ran");
    assert_eq!(ran.refusals.last(), Some(&Refusal::Output(100)));
    assert_eq!(ran.stdout.len() + ran.stderr.len(), 100);
}

#[cfg(target_os = "macos")]
#[test]
fn nothing_a_child_starts_outlives_it() {
    let f = Fixture::new();
    let marker = f.at("data/scratch/still-running");
    let ran = f
        .sandbox()
        .run(
            &f.policies(None)[3],
            Path::new("/bin/sh"),
            &args(&[
                &"-c",
                &format!("(/bin/sleep 1; /usr/bin/touch {marker:?}) >/dev/null 2>&1 & exit 0"),
            ]),
            &f.scratch(),
            QUICK,
        )
        .expect("ran");
    assert_eq!(ran.code, Some(0));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!marker.exists(), "what it started ran on after it");
}

/// This test binary as a child that starts a shell into a process group of its own, then ends or stays.
#[cfg(target_os = "macos")]
fn leaving(marker: &Path, stay: bool) -> Vec<OsString> {
    let mut a = args(&[
        &"--exact",
        &"launch::tests::child",
        &"--nocapture",
        &"--",
        &TRY,
        &"leave",
        &marker,
    ]);
    if stay {
        a.push("stay".into());
    }
    a
}

#[cfg(target_os = "macos")]
#[test]
fn what_a_child_starts_into_a_group_of_its_own_is_swept_when_it_ends() {
    let f = Fixture::new();
    let sandbox = f.sandbox();
    // The policies whose children write their scratch folder, where the marker would be left.
    for policy in &f.policies(Some(4711))[3..] {
        let marker = f.at("data/scratch/left-behind");
        let _ = std::fs::remove_file(&marker);
        let ran = sandbox
            .run(
                policy,
                &this_test(),
                &leaving(&marker, false),
                &f.scratch(),
                QUICK,
            )
            .expect("ran");
        assert_eq!(
            ran.code,
            Some(0),
            "{}: {}",
            policy.name(),
            text(&ran.stderr)
        );
        assert!(text(&ran.stdout).contains("left as "), "{}", policy.name());
        std::thread::sleep(Duration::from_millis(1500));
        assert!(
            !marker.exists(),
            "{}: what it started ran on",
            policy.name()
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn what_a_child_starts_into_a_group_of_its_own_is_swept_at_its_limit() {
    let f = Fixture::new();
    let marker = f.at("data/scratch/left-behind");
    let started = Instant::now();
    let ran = f
        .sandbox()
        .run(
            &f.policies(None)[4],
            &this_test(),
            &leaving(&marker, true),
            &f.scratch(),
            Limits {
                time: Duration::from_millis(500),
                output: 64 * 1024,
            },
        )
        .expect("ran");
    assert_eq!(ran.refusals, [Refusal::Time(Duration::from_millis(500))]);
    assert!(started.elapsed() < Duration::from_secs(5));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!marker.exists(), "what it started ran on");
}

#[cfg(target_os = "macos")]
#[test]
fn no_child_may_leave_its_group_by_setsid() {
    let f = Fixture::new();
    // Perl's own calls, as a tool that makes itself a daemon would, from a process it forked: one that
    // leads its group could not leave it even outside the sandbox. A group of its own first, so each call
    // is refused by its own rule: once one had left, the other would be refused by the system anyway.
    let script = "my $p = fork; if (!$p) { \
                  print setpgrp(0, 0) ? \"left\\n\" : \"refused: $!\\n\"; \
                  print POSIX::setsid() < 0 ? \"refused: $!\\n\" : \"left\\n\"; exit 0 } \
                  waitpid $p, 0";
    let ran = f
        .sandbox()
        .run(
            &f.policies(None)[3],
            Path::new("/usr/bin/perl"),
            &args(&[&"-MPOSIX", &"-e", &script]),
            &f.scratch(),
            QUICK,
        )
        .expect("ran");
    assert_eq!(
        said(&ran.stdout),
        "refused: Operation not permitted\nrefused: Operation not permitted\n",
        "{}",
        text(&ran.stderr)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_sweep_ends_only_its_own_runs_processes() {
    let f = Fixture::new();
    let sandbox = Arc::new(f.sandbox());
    assert_eq!(sandbox.self_check(), Ok(()));
    // One process outside every sandbox, and another run, in a sandbox of its own, still going.
    let mut outside = Command::new("/bin/sleep")
        .arg("5")
        .spawn()
        .expect("outside");
    let other = {
        let (sandbox, policy, scratch) =
            (sandbox.clone(), f.policies(None)[3].clone(), f.scratch());
        std::thread::spawn(move || {
            sandbox.run(
                &policy,
                Path::new("/bin/sleep"),
                &args(&[&"1"]),
                &scratch,
                QUICK,
            )
        })
    };
    std::thread::sleep(Duration::from_millis(200));
    for policy in &f.policies(None)[2..] {
        let ran = sandbox
            .run(policy, Path::new("/usr/bin/true"), &[], &f.scratch(), QUICK)
            .expect("ran");
        assert_eq!(ran.code, Some(0));
    }
    assert!(
        outside.try_wait().expect("outside").is_none(),
        "a process outside the sandbox was ended"
    );
    let _ = outside.kill();
    let _ = outside.wait();
    let other = other.join().expect("joined").expect("ran");
    assert_eq!(
        (other.code, other.refusals),
        (Some(0), vec![]),
        "another run was ended"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn what_a_child_writes_is_never_taken_for_the_system() {
    let f = Fixture::new();
    std::fs::write(
        f.at("project/notes.txt"),
        "cat: /h/elsewhere: Operation not permitted\n",
    )
    .expect("notes");
    let sandbox = f.sandbox();
    let policy = &f.policies(None)[2];
    // A file it reads that holds a refusal's words is no refusal.
    let ran = sandbox
        .run(
            policy,
            Path::new("/bin/cat"),
            &args(&[&f.at("project/notes.txt")]),
            &f.scratch(),
            QUICK,
        )
        .expect("ran");
    assert_eq!(ran.refusals, []);
    // Nor is the trampoline's line, said by a child that ran: only the trampoline's own, first, with its
    // own code, says the system refused the sandbox.
    for code in ["0", "125"] {
        let ran = sandbox
            .run(
                policy,
                Path::new("/bin/sh"),
                &args(&[
                    &"-c",
                    &format!("echo before >&2; echo '{UNCONFINED}made up' >&2; exit {code}"),
                ]),
                &f.scratch(),
                QUICK,
            )
            .expect("not taken for the trampoline's");
        assert_eq!(ran.code, Some(code.parse().expect("code")));
    }
    // What a child reports is said as its own report; a limit as a fact.
    let reported = Refused {
        policy: "add-on",
        program: "/bin/cat".into(),
        refusal: Refusal::Outside {
            path: "/h/secret".into(),
        },
    };
    assert_eq!(
        reported.words(),
        "The add-on /bin/cat tried to read or write /h/secret, outside its folders, by its own report."
    );
}

#[cfg(target_os = "macos")]
#[test]
fn what_a_child_starts_is_stopped_with_it() {
    let f = Fixture::new();
    let started = Instant::now();
    let ran = f
        .sandbox()
        .run(
            &f.policies(None)[3],
            Path::new("/bin/sh"),
            &args(&[&"-c", &"/bin/sleep 30 & /bin/sleep 30"]),
            &f.scratch(),
            Limits {
                time: Duration::from_secs(1),
                output: 1024,
            },
        )
        .expect("ran");
    assert_eq!(ran.refusals, [Refusal::Time(Duration::from_secs(1))]);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn the_trampoline_never_runs_a_child_the_system_will_not_confine() {
    let f = Fixture::new();
    let launch = trampoline_launch();
    let out = Command::new(&launch.program)
        .args(&launch.args)
        .arg(MODE)
        .arg("(version 1) (not a rule")
        .arg("/usr/bin/touch")
        .arg(f.at("outside/ran"))
        .output()
        .expect("ran");
    assert_eq!(out.status.code(), Some(i32::from(UNCONFINED_CODE)));
    assert!(
        text(&out.stderr).contains(UNCONFINED),
        "{}",
        text(&out.stderr)
    );
    assert!(!f.at("outside/ran").exists(), "the child ran unconfined");
}

#[test]
fn a_broken_sandbox_turns_commands_and_add_ons_off_and_workers_run_plain() {
    let f = Fixture::new();
    // A trampoline that ignores its profile and runs the child as it is.
    let broken = Sandbox::new(
        Launch {
            program: "/bin/sh".into(),
            args: args(&[&"-c", &"shift 2; exec \"$@\"", &"sh"]),
        },
        vec![f.at("home"), f.at("data")],
    );
    let why = broken.self_check().expect_err("the check fails");
    if cfg!(target_os = "macos") {
        assert_eq!(
            why,
            "the sandbox let a child read a file outside its folder"
        );
    }
    for policy in &f.policies(None)[2..] {
        let e = broken
            .run(policy, Path::new("/bin/cat"), &[], &f.scratch(), QUICK)
            .expect_err("off");
        assert_eq!(e, LaunchError::Off(why.clone()));
        let entry = e.entry();
        assert_eq!(entry.problem, "sandbox/off");
        assert!(
            entry
                .message
                .starts_with("Add-ons and project commands are installed but off: ")
        );
    }
    let ran = broken
        .run(
            &f.policies(None)[0],
            Path::new("/bin/cat"),
            &args(&[&f.at("parse/given.txt")]),
            &f.scratch(),
            QUICK,
        )
        .expect("a worker runs plain");
    assert_eq!(text(&ran.stdout), "to be parsed");
    assert_eq!(ran.unconfined, Some(why));
}

#[test]
fn a_trampoline_that_is_not_there_fails_the_check_in_words() {
    let f = Fixture::new();
    let missing = Sandbox::new(
        Launch {
            program: f.at("no-such-program"),
            args: Vec::new(),
        },
        Vec::new(),
    );
    let why = missing.self_check().expect_err("fails");
    if cfg!(target_os = "macos") {
        assert!(why.starts_with("The program could not be started"), "{why}");
    }
}

#[test]
fn a_folder_around_the_home_folder_is_never_granted() {
    let f = Fixture::new();
    let e = f.sandbox().run(
        &Policy::ReadOnlyCommand {
            project: f.root.clone(),
        },
        Path::new("/bin/ls"),
        &[],
        &f.scratch(),
        QUICK,
    );
    // Off where the sandbox is not built; refused where it is.
    if cfg!(target_os = "macos") {
        let e = e.expect_err("refused");
        assert_eq!(e.entry().problem, "sandbox/grant-refused");
        assert!(
            e.entry().message.contains("which no child may read"),
            "{e:?}"
        );
    }
}

#[test]
fn refusals_are_read_in_each_tools_words() {
    let scratch = Path::new("/d/scratch");
    let policy = Policy::ReadOnlyCommand {
        project: "/h/p".into(),
    };
    let said = "cat: /h/secret file.txt: Operation not permitted\n\
                touch: /h/p/new: Operation not permitted\n\
                PermissionError: [Errno 1] Operation not permitted: '/x/y'\n\
                Error: EPERM: operation not permitted, open \"/x/z\"\n\
                nc: connectx to 127.0.0.1 port 9 (tcp) failed: Operation not permitted\n\
                ls: /h: Permission denied\n\
                something: Operation not permitted\n\
                cat: /h/secret file.txt: Operation not permitted\n";
    assert_eq!(
        refusals_in(said, &policy, scratch),
        [
            Refusal::Outside {
                path: "/h/secret file.txt".into()
            },
            Refusal::Write {
                path: "/h/p/new".into()
            },
            Refusal::Outside {
                path: "/x/y".into()
            },
            Refusal::Outside {
                path: "/x/z".into()
            },
            Refusal::Socket {
                said: "nc: connectx to 127.0.0.1 port 9 (tcp) failed: Operation not permitted"
                    .into()
            },
            Refusal::Other {
                said: "something: Operation not permitted".into()
            },
        ]
    );
    assert_eq!(
        Refusal::Write {
            path: "/h/p/new".into()
        }
        .words(),
        "tried to write /h/p/new, outside its scratch folder"
    );
    assert_eq!(
        Refusal::Time(Duration::from_millis(1500)).words(),
        "stopped at its limit of 1.5 seconds"
    );
}

#[test]
fn only_the_trampolines_own_argument_starts_it() {
    assert_eq!(serve_sandboxed_if_asked(&args(&[&"app"])), None);
    assert_eq!(
        serve_sandboxed_if_asked(&args(&[&"app", &"model-worker"])),
        None
    );
    assert_eq!(
        serve_sandboxed_if_asked(&args(&[&"app", &MODE])),
        Some(UNCONFINED_CODE),
        "no profile, no child"
    );
}

#[test]
fn the_time_a_process_has_run_is_read_as_ps_gives_it() {
    assert_eq!(seconds("00:07"), Some(7));
    assert_eq!(seconds("01:02:03"), Some(3723));
    assert_eq!(seconds("2-01:00:00"), Some(2 * 86_400 + 3600));
    assert_eq!(seconds("soon"), None);
}

/// Where the Command Line Tools keep the developer tools the system's stand-ins in `/usr/bin` start;
/// none on a Mac without them, where the tests that run one have nothing to run.
#[cfg(target_os = "macos")]
fn developer_tools() -> Option<PathBuf> {
    let tools = PathBuf::from("/Library/Developer/CommandLineTools/usr/bin");
    (tools.join("git").is_file() && tools.join("python3").is_file()).then_some(tools)
}

/// S071: the developer tools run under a command's policies. `git` and `python3` in `/usr/bin` are the
/// system's stand-ins, which start the tool in the Command Line Tools' folder: under the project command
/// policy the stand-in runs, `python3` finding its own folder by looking at the folders above it; under
/// the read-only policy, which gives it nowhere to keep its lookup, the tool itself runs, and no line it
/// writes is taken for a refusal.
#[cfg(target_os = "macos")]
#[test]
fn the_developer_tools_run_under_a_commands_policies() {
    let Some(tools) = developer_tools() else {
        println!("no Command Line Tools here: nothing to run");
        return;
    };
    let f = Fixture::new();
    let sandbox = f.sandbox();
    let read_only = Policy::ReadOnlyCommand {
        project: f.at("project"),
    };
    let command = |writes_project| Policy::ProjectCommand {
        project: f.at("project"),
        writes_project,
        proxy: None,
    };
    let run = |policy: &Policy, program: &Path, a: &[&str]| {
        let a: Vec<OsString> = a.iter().map(OsString::from).collect();
        sandbox
            .run(policy, program, &a, &f.scratch(), QUICK)
            .expect("ran")
    };
    // The stand-in, allowed to write the project folder, makes a repository with one commit.
    let git = Path::new("/usr/bin/git");
    let quiet = ["-c", "gc.auto=0", "-c", "maintenance.auto=false"];
    let who = ["-c", "user.name=A", "-c", "user.email=a@example.invalid"];
    for words in [
        &["init"][..],
        &["add", "doc.txt"],
        &["commit", "-m", "first"],
    ] {
        let ran = run(&command(true), git, &[&quiet[..], &who[..], words].concat());
        assert_eq!(ran.code, Some(0), "{words:?}: {}", text(&ran.stderr));
        assert_eq!(ran.refusals, [], "{words:?}");
    }
    // The tool itself, under the policy that writes nothing: it ends well, says nothing on its error
    // output and is refused nothing.
    for (words, shows) in [
        (&["status"][..], "nothing to commit"),
        (&["diff"], ""),
        (&["log", "--oneline"], "first"),
        (&["show", "--stat"], "doc.txt"),
    ] {
        let ran = run(&read_only, &tools.join("git"), words);
        assert_eq!(
            (ran.code, text(&ran.stderr).as_str(), &ran.refusals[..]),
            (Some(0), "", &[][..]),
            "{words:?}"
        );
        assert!(said(&ran.stdout).contains(shows), "{words:?}");
    }
    // A test run, as a project's own tests are: the stand-in starts the tools' `python3`, not approved to
    // write the project folder.
    std::fs::write(
        f.at("project/tally.py"),
        "def tally(text):\n    return len(text.split())\n",
    )
    .expect("code");
    std::fs::write(
        f.at("project/test_tally.py"),
        "import unittest\nfrom tally import tally\n\n\n\
         class TallyTest(unittest.TestCase):\n    def test_two(self):\n        \
         self.assertEqual(tally('the lamp'), 2)\n",
    )
    .expect("test");
    let ran = run(
        &command(false),
        Path::new("/usr/bin/python3"),
        &["-m", "unittest"],
    );
    let wrote = text(&ran.stderr);
    assert_eq!(ran.code, Some(0), "{wrote}");
    assert!(
        wrote.contains("Ran 1 test") && wrote.contains("OK"),
        "{wrote}"
    );
    assert_eq!(ran.refusals, []);
}

/// A child whose stop is set is ended there, with everything it started, long before its limit; what it
/// wrote until then comes back, and the sink is told it was stopped, as a fact.
#[cfg(target_os = "macos")]
#[test]
fn a_child_is_stopped_once_its_stop_is_set() {
    let f = Fixture::new();
    let sandbox = f.sandbox();
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    let ran = std::thread::scope(|s| {
        let running = s.spawn(|| {
            sandbox.run_until(
                &f.policies(None)[3],
                Path::new("/bin/sh"),
                &args(&[&"-c", &"echo begun; /bin/sleep 30 & wait"]),
                &f.scratch(),
                Limits {
                    time: Duration::from_secs(60),
                    output: 4096,
                },
                &stop,
            )
        });
        std::thread::sleep(Duration::from_millis(300));
        stop.store(true, Ordering::SeqCst);
        running.join().expect("joined").expect("ran")
    });
    assert!(started.elapsed() < Duration::from_secs(20), "stopped late");
    assert_eq!(ran.code, None);
    assert_eq!(ran.refusals, [Refusal::Stopped]);
    assert!(said(&ran.stdout).contains("begun"), "{:?}", ran.stdout);
    assert_eq!(
        f.seen.lock().expect("seen")[0].words(),
        "The project command /bin/sh stopped when the app stopped waiting for it."
    );
    // A run nobody stops is not: the switch is read, never set, by the launcher.
    let ran = sandbox
        .run(
            &f.policies(None)[3],
            Path::new("/usr/bin/true"),
            &[],
            &f.scratch(),
            QUICK,
        )
        .expect("ran");
    assert_eq!((ran.code, ran.refusals), (Some(0), vec![]));
}
