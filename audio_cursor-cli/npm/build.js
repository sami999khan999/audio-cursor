// Makes the npm packages in npm/dist: one for each system with its program in it,
// and `audio-cursor`, which depends on them all and installs the one that fits.
//
//   node npm/build.js linux-x64=target/release/audio-cursor win32-x64=…/audio-cursor.exe
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const dist = path.join(__dirname, 'dist');
const SYSTEMS = ['linux-x64', 'linux-arm64', 'win32-x64'];

const version = /^version = "(.+)"/m.exec(fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8'))[1];
const common = {
  version,
  license: 'MIT',
  repository: {
    type: 'git',
    url: 'git+https://github.com/sami999khan999/audio-cursor.git',
    directory: 'audio_cursor-cli'
  }
};

function write(name, manifest, files) {
  const dir = path.join(dist, name);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'package.json'), JSON.stringify({ name, ...common, ...manifest }, null, 2) + '\n');
  for (const [to, from, mode] of files) {
    fs.copyFileSync(from, path.join(dir, to));
    fs.chmodSync(path.join(dir, to), mode || 0o644);
  }
}

fs.rmSync(dist, { recursive: true, force: true });
const license = ['LICENSE', path.join(root, 'LICENSE')];
for (const arg of process.argv.slice(2)) {
  const [system, file] = arg.split('=');
  if (!SYSTEMS.includes(system) || !file) throw new Error(`expected <system>=<file>, got ${arg}`);
  const [os, cpu] = system.split('-');
  const exe = os === 'win32' ? 'audio-cursor.exe' : 'audio-cursor';
  write(`audio-cursor-${system}`, {
    description: `The ${system} program of audio-cursor`,
    os: [os],
    cpu: [cpu],
    ...(os === 'linux' ? { libc: ['glibc'] } : {}),
    files: [exe]
  }, [[exe, file, 0o755], license]);
}
write('audio-cursor', {
  description: 'Select text in any app, press a key and hear it read in a natural voice',
  keywords: ['tts', 'text-to-speech', 'read-aloud', 'selection', 'cli', 'tui', 'accessibility'],
  bin: { 'audio-cursor': 'launcher.js' },
  files: ['launcher.js'],
  engines: { node: '>=18' },
  optionalDependencies: Object.fromEntries(SYSTEMS.map(s => [`audio-cursor-${s}`, version]))
}, [['launcher.js', path.join(__dirname, 'launcher.js'), 0o755], ['README.md', path.join(root, 'README.md')], license]);
console.log(`npm/dist: version ${version}, ${process.argv.length - 2} systems`);
