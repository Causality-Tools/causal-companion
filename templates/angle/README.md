# A starter angle

An angle is a point of view over one module, a Perspective on screen: a chat framing, a report layout the
module already has, the kinds it attends to, and its own words. It never adds a kind of thing, a check, a
source or a level, and it runs no code. Copy `angle.json`, replace each placeholder, and check it against the
module it sits over:

```sh
harness check-angle path/to/angle.json --module path/to/the-module
```

Without `--module`, the module named in `over` is found among those that load in the app. The check reports
every problem at once, each naming its field, and exits 1 on any. It refuses:

- a field the schema (`angle.schema.json`) does not know, or one that only a module carries (`overlays`,
  `checks`, `sources`, `sensitivity` and the rest);
- an `id` that is not lowercase kebab, or a `handle` that is not `@` and lowercase kebab;
- a `chatFraming` or a string that is empty, or over 8,000 characters (a `voice` string, over 2,000);
  the framing is inline, never a file;
- an `arc` that is not one of the module's report layouts;
- a focus type that is neither a base kind of thing (`PERSON`, `CLAIM` and the rest) nor one of the module's
  own, namespaced as `my-module.TYPE`, or that is a kind of link;
- a skill its module's harness does not hold, under `skills/<name>/`.

`strings` overrides the module's words, key by key, as `report.voice`; a key left out keeps the module's.

The worked example is `../examples/buyers-diligence`, over `../examples/audit`.
