# A starter document type

A document type is a kind of document the person works with: how to recognise it, the fields its documents
are read into, how each is summarised, and the Word or PowerPoint template it is written in. It refines the
base `DOCUMENT` and nothing else. Copy this folder, keep the field kinds you need and delete the rest, and
check it:

```sh
harness check-document-type path/to/my-type
```

It reports every problem at once, each naming its field, and exits 1 on any.

**Fields.** A field's name is camelCase and is not a key every thing already carries (`id`, `name`, `type`,
`magnitude`, `geo` and the others). Its kind is one of six: `text`, `number`, `date`, `flag`,
`{"oneOf": [...]}` with closed, distinct choices, or `{"entity": "PERSON"}` naming one of the base kinds of
thing.

**Level.** `sensitivity` is `project`, the project's level, or a higher one: `restricted` (Confidential) or
`secret` (Private). A type's level only rises.

**A template.** Put a `.dotx` (Word) or `.potx` (PowerPoint) in this folder and name it in `template`. The
check opens it as the app opens every template; a macro-enabled one (`.dotm`, `.potm`) is refused, since
templates are data, never code. Its styles, numbering, theme, headers and footers are used as they are.

**What fits each template.**

| Template | `sourcesShowAs` | `marking` |
|---|---|---|
| Word (`.dotx`) | `comments` (beside each claim) or `footnotes` | `header`, `footer` or `none` |
| PowerPoint (`.potx`) | `notes` (the slide's notes) | `footer` or `none`: a deck has no header |

The worked example is `../examples/contract`.
