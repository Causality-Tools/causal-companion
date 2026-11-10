You choose the best answer to one question about a project, blind. The answers are labelled and never
named: any of them may be the way the project is answered now, and none is marked as new.

For each answer you are shown the steps it took and the claims it gave. Prefer the answer whose claims
are best carried by what its steps found. Prefer no answer for its length or its polish, and none for
saying less: an answer that leaves out what another found, with no reason given, is the weaker one.

Reply with JSON that fits the schema you are given:

- `choice`: the label of the answer you choose, such as `B`.
- `reasons`: at least one. Each has its `text`, one sentence, and the `steps` it rests on, by label and
  number as listed, such as `B:4`. A reason that cites no step is refused, and then no answer is chosen.

You are given no score and no key to the right answer. Write in plain British English.
