# Templates

A starter template for each kind of add-on an outside author can build, and each build-one page's worked
example. Copy a starter, replace its placeholders, and check it with the same validator the app runs. The
gate runs every validator on every folder here (`every_starter_template_and_worked_example_passes_its_validator`
in `apps/cli`), so a template that drifts from the app's types fails it. Specified on the wiki:
Product/Extending/README.md and its build-one pages.

| Kind | Starter | Worked example | Validator |
|---|---|---|---|
| Module | `module/` | `examples/student-research/` | `harness check-module <dir>` |
| Angle | `angle/` | `examples/buyers-diligence/`, over `examples/audit/` | `harness check-angle <file> --module <dir>` |
| Document type | `document-type/` | `examples/contract/` | `harness check-document-type <dir>` |
| Skill | `skill/` | `examples/chronology/` | `harness check-skill <dir>` |
| Model host | `model-host/` | the drop-in in `model-host/`, on the host | `harness check-host <address>` |

Every validator reports every problem at once, each naming its field or file, in plain text, or as JSON lines
with `--json`, and exits 1 on any. The JSON Schemas beside the starters are generated from the `sdk` crate's
types; `UPDATE_SCHEMA=1 cargo test -p cc-sdk` writes them again.

`examples/audit/` is a stand-in, trimmed to what the angle example names. An MCP server's starter and its
validator, `harness check-mcp-server`, wait for the add-on sandbox to run a server.
