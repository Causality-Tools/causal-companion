# Contributing

Thank you for looking. Causal Companion is an alpha with one maintainer, so please open an issue to talk about a
change before sending a large pull request.

## The licence of what you send

Causal Companion is licensed under the Apache License, Version 2.0 ([LICENSE](LICENSE)). As its section 5 says, a
contribution you submit for inclusion is under the same licence, with no further terms, unless you say otherwise
when you send it.

## Before you send a change

- Build it and run it, as the [README](README.md) says.
- Add a test for what you change.
- Run the gate, `npm run gate`, and send the change only when it passes. It checks the format, Clippy with warnings
  denied, the dependencies' owners and licences, the supply chain (a new crate needs `cargo vet` to cover it, and the
  gate's message says how), the source rules, the tests, the Word editor's build and the window's checks.
- Keep to the source rules: only `egress` opens a socket, only `sandbox` starts a process, only `store` names
  SQLite, `core` does no I/O, and the window holds no logic. Words of a particular kind of work belong in a module
  under `modules/`, never in a crate.
- One change per pull request, its message saying in plain words what it does.

## Nothing private in a commit

This repository is public, and what is pushed stays published. Never commit a real document, a client's or a
person's name, a key or token, the real address or name of a machine on your network, or a path from your own
computer. Test fixtures and samples are invented (see [samples/README.md](samples/README.md)), and their email
addresses use `.example` domains.

## The Word editor

`third_party/eigenpal-base` is our fork of eigenpal's docx-editor open core, under Apache-2.0. Nothing under
eigenpal's Pro licence may be added to it, and the gate refuses a file that is. Each change to upstream's files is
listed in its `CAUSAL.md`. The editor is built with Node and npm alone.
