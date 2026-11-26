# A starter module

Copy this folder, rename it, and replace every placeholder. `module.json` holds every required field and every
optional part, empty but for one placeholder report layout, `my-layout`, which the angle template chooses.
`module.schema.json` is the JSON Schema generated from the `sdk` crate's types, so an editor checks each field
as you type. Check the folder with the validator the app loads every module through:

```sh
harness check-module path/to/my-module
```

It reports every problem at once, each naming its field, and exits 1 on any.

The rules every module follows:

- **`id` is lowercase kebab** and namespaces every kind the module adds: a kind of thing is `my-module.TYPE`,
  names the base type it refines and inherits its apex; a kind of link carries `link`, with what it may join.
- **The core never names a domain.** The module's words live here, never in the app's crates.
- **Prompts are files** beside the manifest (`prompts/`), or a short line inline.
- **Tier D is data**: its checks are templates (`missing-attribute`), never code.
- **A module sets no sensitivity level.** A project has one level, set by the person; a manifest carrying
  `sensitivityFloor` is refused.
- **Sources** are plain host names, used only through the app's web tools, and need `web` in `requires` or
  `optional`.

To make it a tier X module, set `tier` to `X` and add a `server` section: the stdio command to start, the hosts
it may reach, and each tool's definition, hashed at approval. A tier X module stays installed but off until
its server can run in the add-on sandbox.

The worked example is `../examples/student-research`.
