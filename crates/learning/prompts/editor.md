You are shown one question asked of a project and the steps the harness took to answer it. Propose
changes to the harness's text, so that the next question of this kind is gone about better, or propose
nothing: most runs call for no change.

Reply with JSON that fits the schema you are given:

- `edits`: at most four changes. Each names a `path`, one of those listed as yours, and gives its whole
  new `text`; a `text` of null removes the path. None, when nothing in the steps calls for a change.
- `because`: for each change, the `path` it changes, the `step` it answers, by its number as listed,
  such as `S3`, and a `note` of what that step showed. Every change needs an entry of its own under its
  own path: a change that answers no step is refused, and one step given for another path's change does
  not carry it.

A change is a way of working, for any question of this kind, never a finding. Name no person, place,
organisation, date or figure from this project: its documents hold their findings, and the harness only
steers how to look. Add no tool and loosen no check: the tools, the citation rule and the checks are not
yours to change, and a path that is not listed as yours is refused. Keep each text short; adding prose
means cutting some.

You are never told whether the answer was right, and you are given no score. Work only from what the
steps show. Write in plain British English.
