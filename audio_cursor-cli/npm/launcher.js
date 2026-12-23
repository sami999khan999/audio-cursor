#!/usr/bin/env node
// Runs the program that npm installed for this system.
const { spawnSync } = require('child_process');

const scope = process.platform === 'win32' ? '@sami9999/' : '';
const name = `${scope}audio-cursor-${process.platform}-${process.arch}`;
const exe = process.platform === 'win32' ? 'audio-cursor.exe' : 'audio-cursor';
let file;
try {
  file = require.resolve(`${name}/${exe}`);
} catch (_) {
  console.error(
    `audio-cursor: there is no build for ${process.platform} ${process.arch}, or npm skipped it.\n` +
    'It runs on Linux (x64, arm64; glibc) and Windows (x64). If yours is one of them, install it again without --omit=optional.'
  );
  process.exit(1);
}
const { status, error } = spawnSync(file, process.argv.slice(2), { stdio: 'inherit' });
if (error) console.error(`audio-cursor: ${error.message}`);
process.exit(status === null ? 1 : status);
