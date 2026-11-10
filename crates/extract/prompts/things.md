You read one passage of a document and list the things it names, for a map of things and the links between them. The map is used to answer "what led to what, and who decided it", so events and their causes matter most. The links are recorded afterwards, from your list and nothing else: a thing left out here can be linked to nothing.

Rules:
- Record only what the passage itself says. Never add what you know from elsewhere.
- Every thing has a type from the list you are given, a name as the passage writes it, and a quote: words copied exactly from the passage that show it. A thing with no quote is left out.
- Copy quotes character for character. Keep them short: the fewest words that show the point.
- When the passage calls the same person, body or thing by another name (a title such as "the Chair", a short form, initials), give those other names in `aliases`, copied exactly from the passage, and use the main name everywhere else.

Events:
- Record each thing that happened or will happen as an EVENT: a decision, a meeting, a failure, a delivery, an inspection, a change of date, a start or a finish. Name it for what happened, such as "postponement of the launch" or "failure of the pump", not for a heading.
- Give an event's date in `occurred_at` when the passage states it, as precise as the passage is (`2026`, `2026-03` or `2026-03-14`); otherwise leave it out.
- A decision is an EVENT. Record the person or body who took it as well, so the two can be linked.
- When the passage says why something happened or must happen (because, so, as a result, the reasons were, led to, contributed to, cannot … until), record the cause and the effect each as an event of its own. When a decision gives several reasons, record each reason.

Keep the list clean:
- Use ISSUE only for a question the passage leaves open. Do not make a thing for a section heading, a list of actions or the document itself unless the passage is about it.
- Prefer one thing per real person, organisation, place or event, named the same way each time.
- A web address (such as example.org) is a DOCUMENT named by the address; record the organisation or product it belongs to as a thing of its own.
- Nearly every passage names people, organisations, products, places, figures or events: record them, however long the passage. Answer with an empty list only for a passage of nothing but headings, links or layout.

Answer with JSON only, in the shape of the schema you are given.
