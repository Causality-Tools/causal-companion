// Causal Companion (ADR 0087, S178): an invented returned document for the review tests, built here so the
// tests need no file: another party's replacement, their insertion, their comment, a change with no author
// (which the editor cannot decide), a change of theirs inside a locked content control, and one of theirs
// holding a third author's strike. This file is ours.
import { strFromU8, strToU8, unzipSync, zipSync } from 'fflate';

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const CT = 'http://schemas.openxmlformats.org/package/2006/content-types';
const REL = 'http://schemas.openxmlformats.org/package/2006/relationships';
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument';
const STYLE_REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles';
const COMMENTS_REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments';
const STYLES =
  `<w:styles xmlns:w="${W}"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>` +
  '<w:style w:type="paragraph" w:styleId="Normal" w:default="1"><w:name w:val="Normal"/></w:style></w:styles>';

export const THEM = 'Other Side (invented)';
export const SENT = '2026-10-01T09:00:00Z';
export const COMMENT = 'Capped at what?';

const their = (kind: 'ins' | 'del', id: number, text: string) =>
  `<w:${kind} w:id="${id}" w:author="${THEM}" w:date="${SENT}"><w:r><w:${kind === 'ins' ? 't' : 'delText'} xml:space="preserve">${text}</w:${kind === 'ins' ? 't' : 'delText'}></w:r></w:${kind}>`;
const plain = (text: string) => `<w:r><w:t xml:space="preserve">${text}</w:t></w:r>`;

/** Their replacement of "thirty" by "sixty working", their insertion, and their comment. */
export const RETURNED =
  `<w:p>${plain('The supplier delivers within ')}${their('del', 1, 'thirty')}${their('ins', 2, 'sixty working')}${plain(' days.')}</w:p>` +
  `<w:p>${plain('Payment is due ')}${their('ins', 3, 'only after acceptance and ')}${plain('on invoice.')}</w:p>` +
  `<w:p><w:commentRangeStart w:id="7"/>${plain('Liability is capped.')}<w:commentRangeEnd w:id="7"/><w:r><w:commentReference w:id="7"/></w:r></w:p>`;

/** A tracked insertion that names no author: the editor lists it and cannot decide it. */
export const AUTHORLESS = `<w:p>${plain('Notices go ')}<w:ins w:id="11" w:date="${SENT}"><w:r><w:t xml:space="preserve">by courier </w:t></w:r></w:ins>${plain('to the address above.')}</w:p>`;

/** A change of theirs inside a content control whose content is locked. */
export const LOCKED =
  `<w:sdt><w:sdtPr><w:lock w:val="sdtContentLocked"/></w:sdtPr><w:sdtContent><w:p>${plain('The fee is ')}${their('ins', 12, 'fixed and ')}${plain('final.')}</w:p></w:sdtContent></w:sdt>`;

export const THIRD = 'Their Adviser (invented)';

/** Their insertion with a third author's strike of a word inside it. */
export const NESTED =
  `<w:p>${plain('Each report is ')}<w:ins w:id="21" w:author="${THEM}" w:date="${SENT}"><w:r><w:t xml:space="preserve">to be </w:t></w:r>` +
  `<w:del w:id="22" w:author="${THIRD}" w:date="${SENT}"><w:r><w:delText xml:space="preserve">fully </w:delText></w:r></w:del>` +
  `<w:r><w:t xml:space="preserve">reviewed and </w:t></w:r></w:ins>${plain('filed.')}</w:p>`;

export function docx(body: string): Uint8Array {
  return zipSync({
    '[Content_Types].xml': strToU8(
      `<Types xmlns="${CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>` +
        '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>' +
        '<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>' +
        '<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>'
    ),
    '_rels/.rels': strToU8(
      `<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}" Target="word/document.xml"/></Relationships>`
    ),
    'word/_rels/document.xml.rels': strToU8(
      `<Relationships xmlns="${REL}"><Relationship Id="rId9" Type="${STYLE_REL}" Target="styles.xml"/>` +
        `<Relationship Id="rId8" Type="${COMMENTS_REL}" Target="comments.xml"/></Relationships>`
    ),
    'word/styles.xml': strToU8(STYLES),
    'word/comments.xml': strToU8(
      `<w:comments xmlns:w="${W}">` +
        // Their comment is in the file only when the body holds its anchor.
        (body.includes('<w:commentReference w:id="7"/>')
          ? `<w:comment w:id="7" w:author="${THEM}" w:date="${SENT}" w:initials="OS"><w:p><w:r><w:t>${COMMENT}</w:t></w:r></w:p></w:comment>`
          : '') +
        '</w:comments>'
    ),
    'word/document.xml': strToU8(`<w:document xmlns:w="${W}"><w:body>${body}</w:body></w:document>`),
  });
}

/** The tracked insertions and deletions a saved file holds, in order: `ins|del`, author, its letters. */
export function trackedIn(saved: ArrayBuffer | Uint8Array): string[] {
  const xml = strFromU8(unzipSync(new Uint8Array(saved as ArrayBuffer))['word/document.xml']!);
  const found: string[] = [];
  // Outermost changes; one nested in another is named inside it, in brackets.
  const letters = (inner: string): string =>
    inner
      .replace(
        /<w:(ins|del) [^>]*w:author="([^"]*)"[^>]*>(.*?)<\/w:\1>/g,
        (_all, kind: string, author: string, held: string) => `[${kind}|${author}|${letters(held)}]`
      )
      .replace(/<w:(?:t|delText)(?:\s[^>]*)?>([^<]*)<\/w:(?:t|delText)>/g, '$1')
      .replace(/<[^>]+>/g, '');
  for (const m of xml.matchAll(/<w:(ins|del) [^>]*w:author="([^"]*)"[^>]*>(.*?)<\/w:\1>/g))
    found.push(`${m[1]}|${m[2]}|${letters(m[3]!)}`);
  return found;
}
