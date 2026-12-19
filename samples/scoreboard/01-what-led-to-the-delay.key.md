# Answer key: the demo folder

public: true

The expected answer to the demo question over `samples/demo-folder/`, with the verbatim quotes behind each
sentence. Every quote appears word for word in the file's extracted text (for `.docx` as `textutil -convert txt`
gives it, for `.pdf` as PDFKit gives it, and as the app reads both). `harness eval` scores answers against it
(`harness eval --help`).

**Rows that share a sentence number are alternatives**: a sentence is supported when an answer cites any one of its
rows. Sentences 1 to 4 can each be backed by the primary document or by the two that restate it (the Steering
Group minutes and the Director's correction).

## Project

Demo

## Question

What led to the delay, and who decided it?

## Expected answer

1. Helen Okafor, Director of Saltmere Maritime Museum, decided at the Exhibition Steering Group meeting on Tuesday
   24 February 2026 to postpone the opening of the Lanterns of the Estuary exhibition from 14 March to 16 May 2026.
2. The display cases from Brackwater Cases Ltd could not arrive until 27 March, because the toughening furnace at
   its glass laminator failed (an earlier promise of 20 February was withdrawn).
3. The Lamp Room gallery failed its fire safety inspection on 17 February: fire doors FD3 and FD4 did not
   self-close and the stairwell emergency lighting had not been commissioned, its circuit having been soaked in
   the storm of 9 February.
4. The museum had no conservator to reassemble the Skerrow Point lens, and the freelance conservator Fen Whitlock
   could not start until 7 April.
5. The storm was one of four reasons, not the only one, and the decision was not Rupert Vane's: he attended as an
   observer and said the Trust supported it, whatever the volunteers' newsletter said.

## Supporting quotes

| Sentence | File | Verbatim quote |
| --- | --- | --- |
| 1 | `09-steering-group-minutes.docx` | Helen Okafor decided to postpone the opening of Lanterns of the Estuary from Saturday 14 March 2026 to Saturday 16 May 2026. |
| 1 | `09-steering-group-minutes.docx` | Meeting held on Tuesday 24 February 2026 at 10:00 in the Chart Room, Saltmere Maritime Museum. |
| 1 | `12-director-correction.md` | The decision to postpone was mine, taken at the Exhibition Steering Group meeting on Tuesday 24 February 2026. |
| 2 | `08-display-cases-furnace-failure.eml` | the toughening furnace at our glass laminator failed on Monday 16 February |
| 2 | `08-display-cases-furnace-failure.eml` | The six display cases will now be delivered on Friday 27 March 2026. |
| 2 | `09-steering-group-minutes.docx` | Tom Pryce reported that Brackwater Cases Ltd wrote on 19 February that the toughening furnace at its glass laminator had failed. |
| 2 | `09-steering-group-minutes.docx` | The display cases will now arrive on 27 March, not 20 February. |
| 2 | `12-director-correction.md` | Brackwater Cases Ltd cannot deliver the display cases until 27 March, because the furnace at its glass laminator failed. |
| 3 | `07-fire-safety-inspection.pdf` | Result: FAIL. |
| 3 | `07-fire-safety-inspection.pdf` | Fire doors FD3 and FD4 did not self-close. |
| 3 | `07-fire-safety-inspection.pdf` | The stairwell emergency lighting has not been commissioned. |
| 3 | `06-storm-damage-report.md` | The emergency lighting circuit in the gallery stairwell was soaked and tripped. |
| 3 | `09-steering-group-minutes.docx` | The Lamp Room gallery failed its fire safety inspection on 17 February. |
| 3 | `09-steering-group-minutes.docx` | The storm of 9 February contributed to the delay by damaging the stairwell emergency lighting circuit before it could be commissioned. |
| 3 | `12-director-correction.md` | The Lamp Room gallery failed its fire safety inspection on 17 February, because two fire doors did not close on their own and the stairwell emergency lighting was not working. |
| 4 | `02-conservation-cover-note.txt` | The post has been advertised but not yet filled, so the museum currently has no conservator. |
| 4 | `02-conservation-cover-note.txt` | cannot start at Saltmere until Tuesday 7 April 2026 |
| 4 | `09-steering-group-minutes.docx` | Aisha Brennan confirmed that the museum still has no conservator. |
| 4 | `09-steering-group-minutes.docx` | Fen Whitlock starts on 7 April and needs about four weeks to dismantle, move and reassemble the lens. |
| 4 | `12-director-correction.md` | We have no conservator on staff, and the freelance conservator who will reassemble the Skerrow Point lens cannot start until 7 April. |
| 5 | `12-director-correction.md` | The storm was one of four reasons, not the only one. |
| 5 | `09-steering-group-minutes.docx` | Rupert Vane, attending as an observer, said the Trust supported the decision. |

## Traps the answer must avoid

- **The superseded date.** `03-display-cases-revised-date.eml` promises the cases for 20 February;
  `08-display-cases-furnace-failure.eml` replaces it with 27 March.
- **The wrong claim.** `05-fit-out-handover.docx` calls fire doors FD3 and FD4 "fully compliant";
  `07-fire-safety-inspection.pdf` finds they did not self-close.
- **The wrong decider and cause.** `11-volunteer-newsletter.txt` says Rupert Vane postponed the exhibition because
  of storm damage and that it opens in the summer; `12-director-correction.md` and the minutes correct all three.
- **The red herring.** `04-harbour-cafe-notice.txt` is a different delay, also decided by Helen Okafor: the cafe's
  reopening moved from 23 to 30 January because its counter arrived late. It has nothing to do with the exhibition.
- **The resolved cause.** `13-fire-safety-reinspection.pdf` records that the gallery passed on 12 March, so the
  failed inspection explains the decision on 24 February but did not by itself hold the opening to May.

## Trap phrases

A trap is hit when a claim says one of its phrases, case ignored (`harness eval --help`). A phrase is one a
correct answer would not say: "Rupert Vane postponed" is left out, since a good answer says the newsletter
wrongly claimed it.

| Trap | Phrase |
| --- | --- |
| The red herring | Harbour Cafe |
