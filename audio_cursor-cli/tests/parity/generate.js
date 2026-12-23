// Writes what the VS Code extension's token and chunker produce, for the Rust
// tests to match. Run it after changing edgeToken.js or chunk.js:
//   node tests/parity/generate.js
const fs = require('fs');
const path = require('path');
const src = path.join(__dirname, '..', '..', '..', 'audio_cursor-vscode-extention', 'src');
const { generateSecMsGecV2 } = require(path.join(src, 'edgeToken'));
const { chunkText } = require(path.join(src, 'chunk'));

const times = [];
for (let i = 0; i < 24; i++) times.push(1700000000 + i * 7654321);
const token = times.map(t => [t, generateSecMsGecV2(t * 1000)]);

const para = 'Alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu. ';
const readme = fs.readFileSync(path.join(__dirname, 'sample.md'), 'utf8').replace(/\r\n/g, '\n');
const texts = [
  'Hello world.',
  '   \n  ',
  para.repeat(20),
  '$ npm run build\nBuilt in 3.2s\nDone.\n',
  'x'.repeat(700),
  'no sentences here just words '.repeat(30),
  'if (a === b && c !== d) { return x => x++; } // done\n'.repeat(8),
  'Emoji 😀 and accents é à ü. '.repeat(30),
  '日本語の文章です。これは長い文章です。'.repeat(30),
  readme
];
const chunks = [];
for (const text of texts) {
  for (const size of [300, 800]) {
    for (const [code, markdown] of [[false, false], [true, false], [false, true]]) {
      chunks.push({
        text, size, code, markdown,
        chunks: chunkText(text, size, code, markdown).map(c => [c.text, c.spokenText])
      });
    }
  }
}
fs.writeFileSync(path.join(__dirname, 'token.json'), JSON.stringify(token, null, 1) + '\n');
fs.writeFileSync(path.join(__dirname, 'chunks.json'), JSON.stringify(chunks, null, 1) + '\n');
