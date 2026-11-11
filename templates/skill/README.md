# A starter skill

A skill is written know-how, in the agentskills.io shape: a folder named as the skill, holding its `SKILL.md`.
The model sees its name and description until it is used; its body loads only then. Copy this folder, rename
it and the `name` together, replace each placeholder, and check it as its install does:

```sh
harness check-skill path/to/my-skill
```

The loader honours five fields: `name`, `description`, `disable-model-invocation`, `paths` and
`argument-hint`. The check reports:

- a `description` over 60 characters, with the short form the install would offer: the catalogue carries 60;
- every part it never honours: `allowed-tools`, and each `` !`cmd` `` line, which another agent would run
  before the model reads the body; here a command runs only as a call that asks by its class;
- and refuses `hooks`, which run commands on their own, outside the steps a person approves;
- every script, and a hash over the whole file set, since a changed file set voids the approval.

There is no `scripts/` folder here, so the skill runs everywhere. A `scripts/` folder makes it sandboxed: its
scripts run only in the add-on sandbox, are off wherever that sandbox is not proven, and ask on every call.

The worked example is `../examples/chronology`.
