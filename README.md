# Causal Companion

An open-source desktop agent for office work on your own documents, that runs only on local open-weights models
and gets its edge from a causal knowledge graph and a Wiki of living pages. All of its logic is Rust, in one Tauri
app; the window is React with no logic in it.

> **Alpha.** This is an early build, published so that others can read it, build it and try it. Expect rough edges,
> missing pieces and changes that break what came before. There is no warranty: see [LICENSE](LICENSE). Report a
> security problem privately, as [SECURITY.md](SECURITY.md) says, and read [CONTRIBUTING.md](CONTRIBUTING.md)
> before sending a change.

Today it can:
- map a folder of documents: text, Markdown, email, Word, PDF, Excel and PowerPoint files and saved web pages are
  read; a scanned PDF is not, since reading scans is switched off. Each passage is indexed by its words and, with
  the embedding model, by meaning; the graph is extracted; and each document and folder is summarised;
- answer questions about them, starting from those summaries and the passages search finds, with every claim
  cited to the passage it rests on;
- draft a Word document from an answer, with each claim anchored to its sources.

## What you need

macOS for now; Linux and then Windows come later.

| What | Why | How |
| --- | --- | --- |
| Rust, through rustup | Everything is Rust. The repo pins its toolchain (`rust-toolchain.toml`), and rustup installs it on the first `cargo` command | [rustup.rs](https://rustup.rs) |
| Xcode Command Line Tools | The Tauri app's native build (and Swift, only for the scan reader kept behind cc-ingest's `ocr` feature, which is off) | `xcode-select --install` |
| Node.js 22.12 or newer | The window's build tools (Vite, TypeScript, Vitest), and the Word editor's build from our fork | [nodejs.org](https://nodejs.org) |
| Tauri's command, 2.12 | Builds and runs the window | `cargo install tauri-cli --version "^2.12" --locked` |
| cargo-deny and cargo-vet | Only for the gate's supply-chain step | `cargo install --locked cargo-deny cargo-vet` |
| A model server with a chat model | Every answer comes from a model you run: on this computer or on a machine on your network | [Ollama](https://ollama.com), then `ollama pull <model>`; or SGLang or vLLM, started with the model |

**The chat model** must do structured outputs; tool calls are not needed. The code names none: each chat role
(planner, part reader, extractor, summariser, checker, drafter) goes to a measured model on a host the project may
use. Qwen 4 is the one the team serves for every chat role. When you add a host, the app measures each model on
it: whether it thinks, structured outputs, tool calls, how much it reads and how fast it answers. It then says
which jobs each model fits: every role but the part reader needs structured outputs, the planner, part reader,
checker and drafter need room to read a long passage, and the drafter a passed writing measure. A model missing
what a role needs does not fit it; a role with no model is named where it is needed, and the work that needs it
is skipped, saying so.

**System One, the decision model: Decider v1.3** (`pplx-decider-v1.3`, Perplexity, Apache-2.0), with the smaller
`pplx-decider-flash` as its fallback where no host serves Decider v1.3; a step the fallback answered says so. Each
bounded decision goes to it before the chat model (System One first, on by default): which passages a map reads
closely and in what order, which links and events hold, what a question looks up and whether to look further,
which documents it reads whole, and which facts are plainly not stated. It writes nothing. Only the models listed
in `crates/models/decision-models.json` fill a decision role. Its host must be trusted with Private projects; this
computer's Ollama is trusted when you add it. Switched off (Settings, under Harness, or
`harness system-one first off`), or with no decision model on a host the project may use, each step that needs
one says so and takes the slower path: a map reads every passage with the chat model, and the chat model plans a
question. A decision model that is set up but not answering is named, and a map's skim waits for it.

**Locate**, the decision role that finds the exact words that answer, is served by Decider v1.3 where its host
serves it; Ollama's endpoint does not. Without it, a reading's own span stands in, checked against the source.

**Roles, pins and protocols.** A chat role can be pinned to a model (`harness host pin planner <host-id> <model>`);
otherwise the measured models decide. The decision roles are `decision`, `decision-fallback` and `locate`: each
takes the first model on the list that a host the project may use serves, unless one is pinned to a model on
the list (`harness host pin decision <host-id> <model>`). A host is
Ollama, SGLang or vLLM: chat
goes to Ollama's API or the OpenAI-compatible one, and decisions to `/v1/systemone` (Ollama, or a decision
server that names its model) or `/v1/decisions` (a decision service of its own). `harness host check` asks each
role's model on its host, never from the cache, and names each failure.

**How a map reads.** System One skims every passage; code finds the things each names and System One types them
and classifies the links between them; the chat model reads only what they leave over. A part the skim scores
low throughout is put off, still indexed by words and meaning, and kept for a later map (`defer`, the default);
`harness map <project> --reader order` looks at every part, the low ones last.

**Optionally, the embedding model**, so search finds passages by meaning as well as by words. It runs inside the
app, on this computer's CPU. `harness model list` shows it with its size and licence, and
`harness model get qwen3-embedding-0.6b-qdrant --yes` downloads it (about 2.4 GB) into the data folder's
`models/`, checking every file's hash. Without it, search is by words only, and mapping says so.

Then, once, from the repo's folder:

```sh
npm run setup   # builds the Word editor with Node, then installs the window's packages into apps/ui
```

The Word editor's source is in `third_party/eigenpal-base`: our fork of eigenpal's open core (see its `CAUSAL.md`).
Run `npm run setup` again after it changes. The editor is built with Node and npm alone; its packages never
come from npm's registry, and the gate builds it again to check it is the one the window installed.

## Start the app

```sh
npm run dev
```

This builds the app and opens the window. Leave the terminal open: closing it, or pressing Ctrl-C, stops the app.
The first build compiles every crate and takes a few minutes; later starts take seconds.

The app keeps its data in `~/Library/Application Support/tools.causality.companion`: one encrypted file for you
and one per project. The keys sit in your macOS keychain. The first time, macOS asks whether to let the app use
the keychain; choose **Always Allow**.

### In the window

1. **Add a model host.** Open **Settings** (the cog, or ⌘,) and then **Models**. Under **Model hosts**, type the
   host's address (such as `http://localhost:11434`) and choose **Add host**. The app measures each model on it,
   which takes a minute or
   so on a large model. An SGLang or vLLM server started with `--api-key` needs its key: paste it in **API key**
   (or `harness host add <address> --api-key-stdin < key-file`); the app keeps it and never shows it again.
2. **Trust it with your documents.** Tick **Trust with Private projects** on the host. Only a trusted host is
   ever sent a project's documents. A host on this computer is trusted when it is added; tick the box for
   another only if you control that machine.
   - A host on your private network (a home or office network, or a tailnet) may use plain HTTP.
   - A host on your tailnet can be added by its name and port, such as `gpu-box:11434`, while the Tailscale app
     runs on this computer; the app keeps the name and looks it up again on every connection.
   - The app can join your tailnet itself, with no Tailscale app on this computer (through Tailscale's Rust
     library, a preview): **Tailscale in the app** in Settings under Network, or `npm run harness -- tailnet
     join`. You sign in by a link or its QR code on a device already signed in, or paste an auth key. A saved host whose name this computer does not find is
     then reached through the app's own connection. Before such a host, reached over plain HTTP, is trusted
     with Private projects, the app warns once that the library is a preview whose encryption has not been
     independently checked, and waits for your yes; a host behind HTTPS is not asked about.
   - For a host anywhere else, the window asks you to say yes to plain HTTP first.
3. **Make a project.** Choose **New project…**, name it, add its folder with the folder dialog, and say whether
   it is Shared or Private.
4. **Map it.** A new project starts mapping on its own; **Map this folder** maps it again. The app parses, chunks
   and indexes each document, embeds its passages, then extracts what happened, who did it and why into the graph,
   summarises each document and then each folder, and writes the Wiki's pages, while the graph grows on screen.
   Mapping again reads only what changed. **Stop** ends the job and keeps what it mapped, and the next map carries
   on from there.
5. **Ask.** Type a question in the chat and choose **Ask**. The steps show as it works. The answer cites its
   sources with numbers: choose one to open the document at the quoted passage. **How this answer was made**
   shows what it read and which model answered.
6. **Look around.** The graph shows the project in 3D, or in 2D, opening on the best-connected things and every
   link among them: choose a node or a link to see why it is there and the evidence for it. The **Wiki** holds the
   pages that mapping writes and,
   under **harness**, a page rebuilt after every question on how the harness has worked in the project: the tasks
   by kind, which lookups ended behind supported claims, the names it looked up and could not find, the names no
   cited source mentions and the claims left out. That page is yours to read: no model is shown it, in this project
   or in one that draws on it.

## The `harness` command

`harness` is the same engine without the window. It uses the same data folder, so projects made in one show in
the other. The app and `harness` are separate programs, so macOS also asks `harness` once for the keychain.

```sh
npm run harness -- host add http://localhost:11434                       # a host on this computer
npm run harness -- host add http://my-gpu-box:11434 --trust-private      # a host you control on your network
npm run harness -- host add gpu-box:11434                                # a host by its tailnet name
npm run harness -- host add http://gpu-box:8000 --api-key-stdin < key    # an SGLang or vLLM server with an API key
npm run harness -- host pin planner <host-id> <model>                    # this role always goes to that model
npm run harness -- host effort <host-id> <model> medium                  # how hard an SGLang or vLLM model thinks
npm run harness -- host list                                             # hosts, models and what fits what
npm run harness -- host check                                            # each role's model asked on its host
npm run harness -- host status                                           # each host now: answering, busy or idle
npm run harness -- host stop-all <host-id>                               # stop everything an SGLang host runs
npm run harness -- model list                                            # in-app models: purpose, size, licence
npm run harness -- model get qwen3-embedding-0.6b-qdrant --yes           # download the embedding model
npm run harness -- project new "Demo" --folder ./samples/demo-folder
npm run harness -- project module Demo org                                # switch a module on (project modules lists them)
npm run harness -- map Demo
npm run harness -- map Demo --reader defer                               # put off the parts the skim scores low
npm run harness -- inspect Demo                                          # the project's file and its graph's shape
npm run harness -- ask Demo "What led to the delay, and who decided it?"
npm run harness -- draft Demo --last-answer --out ~/Desktop/answer.docx
npm run harness -- eval Demo --key samples/demo-folder.key.md --runs 3   # scores answers against a key
```

| Option | What it does |
| --- | --- |
| `--help` | Lists every command and option; it works after any command too |
| `--json` | Prints one JSON object per line, for scripts |
| `--data-dir <folder>` | Reads another data folder |

**Other host commands:**
- `host trust <id>` trusts a host with Private projects; `host trust <id> --off` stops trusting it. For a host
  reached over plain HTTP through the app's own Tailscale connection it answers with a warning, and
  `host trust <id> --accept-preview` says yes to it, once.
- `host measure <id>` measures the host's models again. Use it when a measurement failed because the host was
  busy, or after the host changed.

**Exit codes:**

| Code | Meaning |
| --- | --- |
| 0 | Done |
| 1 | Failed: the reason and what to do are printed |
| 2 | The command was not understood |
| 3 | A run stopped because a tool needs your approval; run it in the app |

## The demo

`samples/demo-folder` holds 13 short invented documents that tell one story: an exhibition's opening is
postponed. Several causes combine, one person decides the delay at a named meeting, a newsletter gets the
decision wrong and is corrected, and one delay is a red herring. `samples/demo-folder.key.md` is the answer key.
See [samples/README.md](samples/README.md).

The quickest way to see it working uses a scratch data folder, described below:

```sh
CC_CHAT_HOST=http://my-gpu-box:11434 npm run demo   # adds the hosts, makes "Demo", maps it
npm run dev:scratch                                 # the window on that folder
npm run demo:ask                                    # or ask from the terminal
npm run demo:eval                                   # three asks, each scored against the key
```

Results from `qwen3.8:27b` on a network GPU machine:
- **Mapping** takes about six minutes. All 13 files are read, the two PDFs among them.
- **Each ask** takes about a minute.
- **A good answer** names the decision, who made it, when and where. It gives the causes behind it, and it falls
  for none of the traps. `demo:eval` reports how many of the key's five sentences each answer covers.
- **Each run is also scored by meaning, figures and traps:** System One (Decider v1.3, or its fallback) judges whether each
  line of the expected answer is made; each figure is looked for in the passages its claim cites; the key's trap
  phrases are counted. `--answers <folder>` keeps each run's answer. See `harness eval --help`.
- **A key item counts only when a supported claim carries it**: a row, a key line or a requirement. The claim
  cites a source, and the support check ran over it and did not mark it as not stated; a run whose check did not
  run credits nothing, and says so. Each run also reports its unsupported claims, any invented evidence, its model calls and tokens (those answered
  from the saved replies apart), its time, and the models and hosts it went to. A key row that nothing in the
  folder holds is refused when the key is loaded. `--set <folder>` runs every `*.key.md` in a folder, each naming
  its project in a `## Project` section. The results are kept as JSON in the data folder's `eval-log/`.
- **Read a comparison against the noise floor:** `--noise` asks each task twice on the same harness and keeps
  each measure's difference as the task's floor, until its key changes. It is kept under the key's folder, so a
  key asked alone and in its set share one floor. `--pairs N --arm-b follow-up=off` asks arm A (as the other
  options set it) and arm B in turn, N times each, and marks each difference of the means within or beyond the
  floor. When no floor is stored, or the key has changed since, it says so; it also says when the floor was
  measured on other models or with another arm.
- **The levers arm B can switch**, each on by default: `orientation`, `summaries`, `meaning` (search by meaning
  beside words), `follow-up`, `after-parts` (the investigation after a reading in parts), `at-once` (the plan's
  lookups run at once; off, the model chooses them round by round), `material` (`packet`, the default, `fit`,
  `all`, `rank` or `brief`: what the writer is shown of what was found), `route` (`off`, `shadow` or `act`, the
  default), System One's `rerank`, `read-whole` and `pre-check`, and `correction-thinking` (the support
  check's one correction thinks before it writes), as in `--arm-b orientation=off,rerank=off`.
  Each answer says what was switched off for it. A lever not built yet (chapters, seed skills, native tool
  calls) is refused, saying what it waits on.
- **One pass against two:** a project's documents are read into its graph in one combined pass, or, switched
  with `harness project passes <project> two`, in two: each part of 12,000 characters, sharing about 800 with
  the one before, is asked for its things and then for the links between them. An eval asks a project as it is
  set, and says when that is two passes. `--pairs N --arm-b passes=two` (`passes=one` on a project set to two)
  compares them: arm A's runs are asked first, over the project as it is mapped; its documents are then read
  the other way once, for all of arm B's runs; and once the results are said they are read as set again. The
  setting is never changed. Each reading says what it will ask, and each part as it is read. A call made
  before is answered from the saved replies; one that was not kept (a reply cut at its cap, a cleared or
  expired cache, another host or model) is asked again, and the eval says when the reading it put back is a
  new one. After an eval stopped part way, documents may still be read the other way: an eval refuses the
  project until `harness map` has read it as set.
- **Lessons are a lever too, the one that is off by default**, until an eval shows they help. With
  `--lessons on` (`harness ask` and `harness eval`), or `--arm-b lessons=on` to pair them, each delivered answer's
  run is reviewed once the answer is said: one call that may write one lesson for the project, in the form
  `cue · lesson · evidence · confidence`, or none, the default. A lesson that cites no step of the run, a step it
  did not take, or a name or number no cited step shows is refused. What the review came to is said in a line
  after the answer (with `--json`, a `reviewed` line whose `state` says it in a word; an eval's log keeps it) and
  kept as the review's own step, after the run's outcome: it is no step of the run. A lesson learned with a
  project document, a web page or a tool's output in view is kept in quarantine (`state` `quarantined`), and
  every ask starts from the project's documents, so an ask's lesson is. With lessons on, a run's plan reads the
  project's lessons that are out of quarantine, and no others: a quarantined one steers nothing until it is
  kept at review, in the window's Memory sheet.

## Scratch data folders, for development

`npm run dev` and `npm run harness` use your keychain and the app's own data folder. The scratch scripts use
the `dev-keychain` build instead. It keeps the keys in plain files inside a scratch folder, so nothing waits on
a keychain prompt and a folder can be thrown away. **Never put real documents in a scratch folder.** A release
build refuses the `dev-keychain` feature.

| Script | What it does |
| --- | --- |
| `npm run dev:scratch` | Opens the window on the scratch folder |
| `npm run harness:scratch -- <command>` | Runs any `harness` command on it |
| `npm run demo` | Sets up and maps the demo there |

**`npm run demo`:**
- adds the host that `CC_CHAT_HOST` names, trusted with Private projects;
- adds this computer's Ollama, if it answers;
- makes the project "Demo";
- maps it.

Each of the first three steps happens only if it is not done yet, so running it again maps only what changed.

The scratch folder is `.dev-data/` in the repo, which git ignores. Set `CC_DATA_DIR` to use another folder. To
start again, delete the folder.

## All the scripts

The repo's `package.json` holds start-up scripts only; it has no dependencies of its own.

| `npm run …` | What it does |
| --- | --- |
| `setup` | Installs the window's packages (`npm ci` in `apps/ui`) |
| `dev` | Opens the app with your keychain and data folder |
| `harness -- <command>` | The `harness` command with your keychain and data folder |
| `dev:scratch` | Opens the app on the scratch folder (`dev-keychain` build) |
| `dev:built` | The same, on the window's bundle under the app's content security policy (`dev:scratch -- --built`) |
| `harness:scratch -- <command>` | The `harness` command on the scratch folder |
| `demo` | Sets up and maps the demo in the scratch folder (needs `CC_CHAT_HOST` the first time) |
| `demo:ask` | Asks the demo's question in the scratch folder |
| `demo:eval` | Asks it three times and scores each answer against the key |
| `gate` | The gate (`cargo xtask gate`), below |
| `ui:check` | The window's typecheck, no-logic lint and tests on their own |
| `bindings` | Regenerates the window's bindings (`apps/ui/src/bindings.ts`) after a change to `crates/ipc` |

## When something goes wrong

Every failure says what happened and what to do. These are the common ones:

| You see | Do this |
| --- | --- |
| "No model host is trusted with Private projects" | Tick **Trust with Private projects** on a host you control, or run `harness host trust <id>` |
| "Private projects are not sent to … yet" | The host is reached through the app's own Tailscale connection, a preview. Read the warning on the host in the Model hosts tab and choose **Yes**, or run `harness host trust <id> --accept-preview`; or start the Tailscale app on this computer |
| "… holds System One decision models only, so it will not plan, read or answer" | Add a host with a chat model too |
| "The model host … is not answering" | Check that the server is running there. A host on another machine must listen beyond itself: start Ollama with `OLLAMA_HOST` set to that machine's private-network address, or SGLang or vLLM with `--host` set to it |
| A model's measurement failed | The host was probably busy: choose **Measure again**, or run `harness host measure <id>` |
| "The folder … could not be found" | The project's folder was moved or renamed. Make the project again over the folder's new path |
| "apps/ui has no node_modules" | Run `npm run setup` |
| A keychain prompt | Choose **Always Allow**. To avoid prompts while developing, use a scratch folder |

## The gate

```sh
npm run gate         # the same as cargo xtask gate
```

It runs these steps in order, and stops at the first failure:
1. format;
2. Clippy, with warnings denied;
3. dependency owners and licences, and no file under eigenpal's Pro licence in `third_party/`;
4. the supply chain: cargo-deny advisories and sources, then cargo-vet;
5. domain-blindness and the source rules;
6. the tests;
7. a build without the `tailnet` feature: its lints and tests;
8. the Word editor built again from `third_party/eigenpal-base`, and checked against what the window installed;
9. the window's typecheck, lint and tests.

The source rules:
- only `egress` opens a socket;
- only `sandbox` starts a process;
- only `store` names SQLite;
- `core` does no I/O.

**Adding a crate:** the gate fails until `cargo vet` covers the new crate, and its message gives the exact
commands to run.

**A release's bill of materials:** `cargo xtask sbom` writes a CycloneDX bill of every crate the app and
`harness` ship, from `cargo metadata --locked`, and every npm package the window ships, from its lockfiles, each
with its version, licence, source and hash; a package with no licence or hash stops it, naming the package.
`npm run release:mac` builds locked and writes the bill beside the DMG.

## Layout

```text
apps/desktop   the Tauri app: the composition root, window, keychain, native dialogs, updater
apps/cli       the headless `harness` command, on the same crates
apps/ui        React and TypeScript: views only, bindings generated from crates/ipc
crates/*       the domain-blind core, one crate per concern; each boundary has one owner
modules/       domain packs as data
samples/       the demo folder and its answer key, and other invented samples
scripts/       the scratch-folder runner behind the npm scripts, and the Word editor's build
skills/        the skills that come with the app: respond to a tender, review a document, write from a folder
supply-chain/  cargo-vet's imports and exemptions
templates/     a starter and a worked example for each add-on, each passing its `harness check-*`
third_party/   the Word editor: our fork of eigenpal's docx-editor open core (see its CAUSAL.md)
xtask/         the gate's own checks
```

## Licence

Copyright 2026 Jonathan Anthony. Apache-2.0: see [LICENSE](LICENSE) and [NOTICE](NOTICE).
