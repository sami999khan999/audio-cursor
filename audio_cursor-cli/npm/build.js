// Makes the npm packages in npm/dist: one for each system with its programs in it,
// and `audio-cursor`, which depends on them all and installs the one that fits.
//
//   node npm/build.js linux-x64=target/release win32-x64=…/release
//
// after the =, the folder with both programs.
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const dist = path.join(__dirname, 'dist');
const PACKAGES = {
  'linux-x64': 'audio-cursor-linux-x64',
  'linux-arm64': 'audio-cursor-linux-arm64',
  // npm's spam filter refused the plain name, so it is under the owner's scope.
  'win32-x64': '@sami9999/audio-cursor-win32-x64'
};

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

function write(folder, name, manifest, files) {
  const dir = path.join(dist, folder);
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
  const [system, folder] = arg.split('=');
  if (!PACKAGES[system] || !folder) throw new Error(`expected <system>=<folder>, got ${arg}`);
  const [os, cpu] = system.split('-');
  // The window looks for the reader beside it, and the other way round.
  const programs = ['audio-cursor', 'audio-cursor-gui'].map(name => (os === 'win32' ? `${name}.exe` : name));
  write(`audio-cursor-${system}`, PACKAGES[system], {
    description: `The ${system} programs of audio-cursor`,
    os: [os],
    cpu: [cpu],
    ...(os === 'linux' ? { libc: ['glibc'] } : {}),
    files: programs
  }, [...programs.map(name => [name, path.join(folder, name), 0o755]), license]);
}
write('audio-cursor', 'audio-cursor', {
  description: 'Select text in any app, press a key and hear it read in a natural voice',
  keywords: ['tts', 'text-to-speech', 'read-aloud', 'selection', 'cli', 'tui', 'gui', 'accessibility'],
  bin: { 'audio-cursor': 'launcher.js' },
  files: ['launcher.js'],
  engines: { node: '>=18' },
  optionalDependencies: Object.fromEntries(Object.values(PACKAGES).map(name => [name, version]))
}, [['launcher.js', path.join(__dirname, 'launcher.js'), 0o755], ['README.md', path.join(root, 'README.md')], license]);
console.log(`npm/dist: version ${version}, ${process.argv.length - 2} systems`);
