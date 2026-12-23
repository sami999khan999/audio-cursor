// Where a word sits: positions are in UTF-16 units of the whole text, as JavaScript counts.
const sentences = new Intl.Segmenter(undefined, { granularity: 'sentence' });

// the line of the text around `at`, and the sentence in it
export function sentenceAt(text, at) {
  const from = text.lastIndexOf('\n', at - 1) + 1;
  const newline = text.indexOf('\n', at);
  const line = text.slice(from, newline < 0 ? text.length : newline);
  for (const { index, segment } of sentences.segment(line)) {
    if (at < from + index + segment.length) {
      const said = segment.trimEnd();
      return { start: from + index, end: from + index + said.length };
    }
  }
  return { start: from, end: from + line.length };
}
