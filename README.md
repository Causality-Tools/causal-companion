# Causal Companion

An open-source desktop agent for office work on your own documents. Its aim is near frontier levels of intelligence
and speed with sovereign AI: it runs only on local open-weights models, on hardware you control, and gets its edge
from code, a decision model, a causal knowledge graph and a Wiki of living pages around them. How near it comes is
not measured yet. All of its logic is Rust, in one Tauri app; the window is React with no logic in it.

> **Alpha.** This is an early build, published so that others can read it, build it and try it. Expect rough edges,
> missing pieces and changes that break what came before. There is no warranty: see [LICENSE](LICENSE). Report a
> security problem privately, as [SECURITY.md](SECURITY.md) says, and read [CONTRIBUTING.md](CONTRIBUTING.md)
> before sending a change.

Today it can:
- **map a folder** of documents: text, Markdown, email, Word, PDF, Excel and PowerPoint files, saved web pages and
  meeting transcripts. It finds what happened, what caused it, who did it, when and where, each link with the quote
  it rests on, and writes a Wiki of the folder. Scanned pages are not read;
- **ask you about a cause it is unsure of**, and draw it only on your yes;
- **answer questions** about the folder, with every claim cited to the passage it rests on and checked against it;
- **edit a Word document with you** as tracked changes, and draft one from an answer.

It has been tested on invented folders of short documents. Real folders, long documents, and causes joined across many
documents are not tested yet.

The [wiki](https://github.com/Causality-Tools/causal-companion/wiki) says how it works, what is built and what is not.

## What you need

Two separate things: Causal Companion itself, which is the app, and the model hosts it calls.

**The app runs on your own desktop.** It is being tested on Mac and Windows, built from source; Linux comes after.

> **On Windows, use invented or public documents for now.** Its sandbox is not built, so your files are read outside one,
> and every map says so. Its keychain is not built either, so only a development build opens its data, and it keeps its
> keys in plain files.

**The models run on hosts of your own**: for now, two NVIDIA DGX Sparks with 128 GB of memory each, one for the decision
model and one for the chat model. No other model host has been tested
([What to run it on](https://github.com/Causality-Tools/causal-companion/wiki/Models-and-Hosts#what-to-run-it-on)).

| Host | Serves | With |
| --- | --- | --- |
| First | Decider v1.3 (27B, Perplexity, Apache-2.0), the decision model | Our decision service, in [services/decider](services/decider/README.md). Ollama can serve it too, without Locate, and nobody has timed that |
| Second | A chat model that does structured outputs: we run Qwen 4 (`Qwen/Qwen4-35B-A3B-FP8`) | SGLang; vLLM and Ollama work too |

To build the app, with the steps as they are on a Mac:

| What | Why | How |
| --- | --- | --- |
| Rust, through rustup | Everything is Rust. The repo pins its toolchain (`rust-toolchain.toml`), and rustup installs it on the first `cargo` command | [rustup.rs](https://rustup.rs) |
| Xcode Command Line Tools | The Tauri app's native build (and Swift, only for the scan reader kept behind cc-ingest's `ocr` feature, which is off) | `xcode-select --install` |
| Node.js 22.12 or newer | The window's build tools (Vite, TypeScript, Vitest), and the Word editor's build from our fork | [nodejs.org](https://nodejs.org) |
| Tauri's command, 2.12 | Builds and runs the window | `cargo install tauri-cli --version "^2.12" --locked` |
| cargo-deny and cargo-vet | Only for the gate's supply-chain step | `cargo install --locked cargo-deny cargo-vet` |

### What each model does

- **The decision model directs.** It skims every passage, finds the things, the causes and who, when and where, chooses
  what a question looks up, and judges whether enough was found. It writes nothing. This is **System One first**, on by default.
- **The chat model writes**: summaries, answers, drafts, and the reading of what the decision model leaves over. It also
  judges most facts of a checked answer.
- **Optionally, an embedding model** finds passages by meaning as well as by words. It runs inside the app, on this
  computer's CPU. The window offers it, or `harness model get qwen3-embedding-0.6b-qdrant --yes` downloads it (about
  2.4 GB), checking every file's hash.

The app measures each chat model as its host is added, and says which jobs it fits. With no decision model, or with System
One first switched off (Settings, under Harness, or `harness system-one first off`), a map reads every part with the chat
model and takes far longer. Roles, pins, protocols and what happens when a model is missing are on
[Models and hosts](https://github.com/Causality-Tools/causal-companion/wiki/Models-and-Hosts).

### Set it up

Once, from the repo's folder:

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

1. **Get ready.** The Start screen says what the app still needs, with one button to **Settings › Models**, where all of it
   is set up.
2. **Add both model hosts**, each in one step: its address (such as `http://gpu-box:8000`), its API key if it has one, and
   **Trust with Private projects** if you control the machine. The app then measures its models, which takes a minute
   or so.
   - A host on your private network (a home or office network, or a tailnet) may use plain HTTP. For one anywhere else,
     the window asks you to say yes to plain HTTP first.
   - A host on your tailnet can be added by its name and port, such as `gpu-box:11434`, while the Tailscale app runs on
     this computer.
   - The app can also join your tailnet itself, with no Tailscale app here: **Tailscale in the app**, in Settings under
     Network. It uses Tailscale's Rust library, a preview whose encryption has not been independently checked, so the
     app asks once before it sends a Private project to a plain-HTTP host that way.
3. **Check models** asks each job's model on its host for real, and says in a line each what answered.
4. **Make a project.** Choose **New project…**: one sheet takes the folder, Shared or Private, and, if you want one, a Word
   document to work on. **Make the project** makes it and starts the first map.
5. **Watch it map.** The graph grows on screen as the Wiki is written beside it. **Carry on working** closes the view while
   the map goes on. **Stop** keeps what it has mapped, and the next map carries on from there. **Map this folder** maps
   again, reading only what changed.
6. **Check the causes it was unsure of.** Above the graph, "12 causes to check" lists each with why it waits and the
   document's words. **It is a cause** draws it; **It is not** keeps it out; either can be undone.
7. **Ask.** Type a question in the chat and choose **Ask**. The steps show as it works. The answer cites its sources with
   numbers: choose one to open the document at the quoted passage. **How this answer was made** shows what it read and
   which model answered.
8. **Look around.** The graph opens in 3D or 2D: choose a node or a link to see why it is there and the evidence for it.
   The **Wiki** holds the pages that mapping wrote, in a folder named `wiki` beside your documents.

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
npm run harness -- map Demo --reader order                               # look at every part, the low-scoring ones too
npm run harness -- project proposals Demo                                # links not drawn, and why each waits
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
npm run harness:scratch -- host add http://my-decider:8000 --trust-private --api-key-stdin < decider-key
npm run harness:scratch -- host add http://my-chat-host:8000 --trust-private --api-key-stdin < chat-key
npm run demo          # makes "Demo" and maps it
npm run dev:scratch   # the window on that folder
npm run demo:ask      # or ask from the terminal
npm run demo:eval     # three asks, each scored against the key
```

Leave out `--api-key-stdin` and the file for a host with no key. If Ollama answers on this computer, `npm run demo` adds it too.

On two DGX Sparks, one run on 16 December 2026 mapped the sample afresh in 4 minutes 49 seconds, with no embedding model
loaded and nothing left for the chat model to read. `demo:ask`'s question then took 4 minutes 32 seconds,
its checks included. The answer made 13 claims, each citing a passage; 12 were found stated by their sources and 1 was
marked as not. Those times need our decision service
([services/decider](services/decider/README.md)); expect others with Ollama.

`demo:eval` and `harness eval` score answers against an answer key, pair one setting against another, and read the
difference against a noise floor:
[Testing and evaluation](https://github.com/Causality-Tools/causal-companion/wiki/Testing-and-Evaluation#harness-eval).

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
- adds the host that `CC_CHAT_HOST` names, trusted with Private projects, when no chat host is there yet;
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
| `dev:look` | `dev:scratch` for a script to drive (`scripts/look.mjs`): file and folder dialogs are answered by the script, not shown |
| `harness:scratch -- <command>` | The `harness` command on the scratch folder |
| `demo` | Sets up and maps the demo in the scratch folder (needs your hosts added there first, or `CC_CHAT_HOST` for one with no key) |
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
| "Private projects are not sent to … yet" | The host is reached through the app's own Tailscale connection, a preview. Read the warning on the host in Settings, Models, and choose **Yes**, or run `harness host trust <id> --accept-preview`; or start the Tailscale app on this computer |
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

It takes about ten minutes, runs these steps in order, and stops at the first failure:
1. the build folder kept small;
2. format;
3. Clippy, with warnings denied;
4. dependency owners and licences, and no file under eigenpal's Pro licence in `third_party/`;
5. the supply chain: cargo-deny advisories and sources, then cargo-vet;
6. domain-blindness and the source rules;
7. the call-site ledger, where the wiki is cloned beside this repository: each place the chat model is called has its row;
8. the tests;
9. the tests of our patched copy of Tailscale's runtime, in `third_party/ts_runtime`;
10. a build without the `tailnet` feature: its lints and tests;
11. the Word editor built again from `third_party/eigenpal-base`, and checked against what the window installed;
12. the window's typecheck, lint and tests.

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
third_party/   the Word editor, our fork of eigenpal's docx-editor open core, and a patched Tailscale runtime (see each CAUSAL.md)
xtask/         the gate's own checks
```

## Licence

Copyright 2026 Jonathan Anthony. Apache-2.0: see [LICENSE](LICENSE) and [NOTICE](NOTICE).
