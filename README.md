<div align="center">

<img src="audio_cursor-browser-extention/src/icons/logo.svg" width="96" alt="">

# Audio Cursor

**Select any text, code or terminal output, and listen to it.**

Natural AI speech for your selections, with live word sync, adjustable speed and instant seeking, in the browser, in the code editor and, with the desktop program, in any other app. Two extensions in plain JavaScript and one small Rust program.

![Chrome MV3](https://img.shields.io/badge/Chrome-MV3-1a1b26?style=for-the-badge&logo=googlechrome&logoColor=6b8fe0&labelColor=292e42) ![VS Code](https://img.shields.io/badge/VS_Code-1.80%2B-1a1b26?style=for-the-badge&logo=visualstudiocode&logoColor=7dcfff&labelColor=292e42) ![Voices](https://img.shields.io/badge/voices-340%2B-1a1b26?style=for-the-badge&logo=googlepodcasts&logoColor=bb9af7&labelColor=292e42) ![Dependencies](https://img.shields.io/badge/dependencies-0-1a1b26?style=for-the-badge&logo=javascript&logoColor=e0af68&labelColor=292e42)

[**Features**](#features) &nbsp;·&nbsp; [**Getting started**](#getting-started) &nbsp;·&nbsp; [**Development**](#development)

</div>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Features</h3>
<p align="center">Listening that keeps its place, wherever the text is.</p>

<table>
  <tr>
    <td width="33%" align="center" valign="top"><b>340+ natural voices</b><br><sub>Neural cloud speech in dozens of languages and accents, with an offline fallback.</sub></td>
    <td width="33%" align="center" valign="top"><b>Live word sync</b><br><sub>A word ticker in the browser, the spoken word highlighted in the editor.</sub></td>
    <td width="33%" align="center" valign="top"><b>Seek anywhere</b><br><sub>Drag the progress bar or click a word to jump to it.</sub></td>
  </tr>
  <tr>
    <td align="center" valign="top"><b>All from the keyboard</b><br><sub>Play, pause, stop, skip sentences and move the caret with hotkeys.</sub></td>
    <td align="center" valign="top"><b>Terminal reading</b><br><sub>Listen to compiler errors and logs straight from the VS Code terminal.</sub></td>
    <td align="center" valign="top"><b>MP3 export</b><br><sub>Turn a selection into an MP3 file from the browser extension.</sub></td>
  </tr>
</table>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Getting started</h3>
<p align="center">The extensions are committed ready to load; the desktop program comes from npm.</p>

<table>
  <tr>
    <td width="50%" align="center" valign="top"><b><a href="audio_cursor-browser-extention/">Browser extension</a></b><br><sub>Chrome, Edge, Brave: open <code>chrome://extensions</code>, turn on <b>Developer mode</b>, <b>Load unpacked</b> and pick <code>audio_cursor-browser-extention/release/</code>.</sub></td>
    <td width="50%" align="center" valign="top"><b><a href="audio_cursor-vscode-extention/">VS Code extension</a></b><br><sub>VS Code, Cursor, VSCodium: install <code>release/audio-cursor-0.8.8.vsix</code> from the extension's folder.</sub></td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><b><a href="audio_cursor-cli/">Desktop program</a></b><br><sub>Linux, and Windows as a beta: run <code>npm install -g audio-cursor</code>, then <code>audio-cursor keys</code> to set up the hotkey.</sub></td>
  </tr>
</table>

```sh
git clone https://github.com/sami999khan999/audio-cursor.git
cd audio-cursor/audio_cursor-vscode-extention
code --install-extension release/audio-cursor-0.8.8.vsix --force
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Development</h3>
<p align="center">Each part has its own README with everything else.</p>

```sh
cd audio_cursor-browser-extention && node build.js    # rebuild release/
cd audio_cursor-vscode-extention && npm run package   # rebuild release/audio-cursor-<version>.vsix
cd audio_cursor-cli && cargo build --release         # target/release/audio-cursor
```

```
audio_cursor-browser-extention/   Chrome extension: background, content, offscreen, popup, shared
audio_cursor-vscode-extention/    VS Code extension: controller, chunker, decorations, status bar, neural engine, view
audio_cursor-cli/                 desktop program in Rust: background process, selection, playback, terminal UI
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Audio Cursor</h3>
<p align="center"><a href="#audio-cursor">Back to top</a> &nbsp;·&nbsp; <a href="audio_cursor-browser-extention/README.md">Browser guide</a> &nbsp;·&nbsp; <a href="audio_cursor-vscode-extention/README.md">VS Code guide</a> &nbsp;·&nbsp; <a href="audio_cursor-cli/README.md">Desktop guide</a></p>
<p align="center"><sub>Made by <a href="https://github.com/sami999khan999">sami999khan999</a> &nbsp;·&nbsp; <a href="audio_cursor-vscode-extention/LICENSE">MIT licence</a></sub></p>
