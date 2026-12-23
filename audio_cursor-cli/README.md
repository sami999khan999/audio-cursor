<div align="center">

<img src="docs/logo.svg" width="96" alt="">

# Audio Cursor for the desktop

**Select text in any app, press a key and hear it.**

A small background program that reads whatever you have selected, in the browser, the terminal or anywhere else, in the same natural voices as the Audio Cursor extensions. A terminal UI picks the voice and changes the settings.

![Rust](https://img.shields.io/badge/Rust-2024-1a1b26?style=for-the-badge&logo=rust&logoColor=e0af68&labelColor=292e42) ![Linux](https://img.shields.io/badge/Linux-Wayland%20%2B%20X11-1a1b26?style=for-the-badge&logo=linux&logoColor=c0caf5&labelColor=292e42) ![Windows](https://img.shields.io/badge/Windows-beta-1a1b26?style=for-the-badge&logo=gitforwindows&logoColor=6b8fe0&labelColor=292e42) ![npm](https://img.shields.io/badge/npm-0.1.1-6b8fe0?style=for-the-badge&logo=npm&logoColor=f7768e&labelColor=292e42)

[**Features**](#features) &nbsp;·&nbsp; [**Screenshots**](#screenshots) &nbsp;·&nbsp; [**Getting started**](#getting-started) &nbsp;·&nbsp; [**How it works**](#how-it-works) &nbsp;·&nbsp; [**Development**](#development)

</div>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Features</h3>
<p align="center">One key, in every app.</p>

<table>
  <tr>
    <td width="33%" align="center" valign="top"><b>Any app</b><br><sub>It reads the selection in browsers, terminals, editors and other desktop apps.</sub></td>
    <td width="33%" align="center" valign="top"><b>322 natural voices</b><br><sub>Search them by name, language or country, and listen before you choose.</sub></td>
    <td width="33%" align="center" valign="top"><b>Live word sync</b><br><sub>The terminal UI marks each word as it is said and scrolls along.</sub></td>
  </tr>
  <tr>
    <td align="center" valign="top"><b>MP3 export</b><br><sub>Save the selection, a recent text or a whole text file as one MP3.</sub></td>
    <td align="center" valign="top"><b>Automatic mode</b><br><sub>Turn it on and each new selection is read without pressing anything.</sub></td>
    <td align="center" valign="top"><b>Careful around games</b><br><sub>It uses no injection, keyboard hooks, overlays or admin rights.</sub></td>
  </tr>
</table>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Screenshots</h3>
<p align="center">The terminal UI, opened with <code>audio-cursor</code>.</p>

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/now.png" alt="Now"></td>
    <td width="50%"><img src="docs/screenshots/voices.png" alt="Voices"></td>
  </tr>
  <tr>
    <td align="center"><b>Now</b><br><sub>Follow the text, pause, skip sentences and change the speed.</sub></td>
    <td align="center"><b>Voices</b><br><sub>Type to search, press the right arrow to listen and Enter to use.</sub></td>
  </tr>
</table>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Getting started</h3>
<p align="center">Install it, open it once, select something.</p>

> [!NOTE]
> Needs Node 18+ to install, and the internet to speak: the text you listen to is sent to Microsoft's Edge voice service. The hotkeys are set by themselves on Hyprland and Windows; on other Linux desktops, `audio-cursor keys` prints what to add.

```sh
npm install -g audio-cursor
audio-cursor            # opens the terminal UI and sets the hotkeys
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Usage</h3>
<p align="center">The hotkeys below are for Linux; on Windows they are Ctrl+Alt+R, P and M.</p>

<table>
  <tr>
    <td width="25%" align="center" valign="top"><b>1 &nbsp;·&nbsp; Select</b><br><sub>Mark some text in any app, without copying it.</sub></td>
    <td width="25%" align="center" valign="top"><b>2 &nbsp;·&nbsp; Super+R</b><br><sub>It is read to you, and the same key stops it.</sub></td>
    <td width="25%" align="center" valign="top"><b>3 &nbsp;·&nbsp; Super+Shift+R</b><br><sub>Pause, and press it again to go on.</sub></td>
    <td width="25%" align="center" valign="top"><b>4 &nbsp;·&nbsp; Super+Shift+E</b><br><sub>Save the selection as an MP3 in your music folder.</sub></td>
  </tr>
</table>

```sh
audio-cursor read "Some words"               # or `-` for standard input
audio-cursor export notes.txt -o notes.mp3   # a whole file
audio-cursor voices british female           # find a voice
audio-cursor set voice en-GB-SoniaNeural     # any setting, by its name
audio-cursor auto                            # automatic mode on or off
audio-cursor quit                            # stop the background process
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">How it works</h3>
<p align="center">A hotkey asks the background process, which starts by itself the first time.</p>

```mermaid
flowchart LR
  A[Hotkey, command or terminal UI] --> B[Background process]
  C[Selection in any app] --> B
  B --> D[Edge voice service]
  D --> E[Speakers or MP3]
```

<table>
  <tr>
    <td width="33%" align="center" valign="top"><b>Linux</b><br><sub>Apps share their selection with the desktop, so it is read from there and no key is ever pressed for you.</sub></td>
    <td width="33%" align="center" valign="top"><b>Windows</b><br><sub>The selection is copied for a moment and your clipboard is put back.</sub></td>
    <td width="33%" align="center" valign="top"><b>Games</b><br><sub>On Windows no key is sent while a fullscreen program or a game on your list is in front.</sub></td>
  </tr>
</table>

> [!NOTE]
> Google Docs and some terminal programs keep their selection to themselves: copy the text first, then press the hotkey (Linux). Windows is a beta that has not been tried on a real machine yet. No anti-cheat has approved this program, so run `audio-cursor quit` before a game if you want to be sure.

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Configuration</h3>
<p align="center">The terminal UI changes these, or edit <code>~/.config/audio-cursor/config.toml</code> (<code>%APPDATA%</code> on Windows).</p>

```toml
voice = "en-US-JennyNeural"
speed = 1.0                    # 0.5 to 2
pitch = 1.0                    # 0 to 2
mode = "hotkey"                # or "auto"
auto_delay_ms = 600            # automatic mode waits this long for the selection to settle
auto_min_chars = 12            # and leaves shorter ones alone
ignored_apps = ["keepassxc"]   # and never reads in these
games = []                     # Windows: programs no key is ever sent to
speak_code = false             # say === as "strictly equals"
markdown = true                # read Markdown as prose
export_dir = "/home/me/Music/Audio Cursor"
start_at_login = false         # Linux: have the hotkeys from login on

[hotkeys]
read = "Super+R"
pause = "Super+Shift+R"
export = "Super+Shift+E"
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Development</h3>
<p align="center">Needs Rust 1.91+, and the ALSA headers on Linux.</p>

```sh
cargo run                         # the terminal UI
cargo test                        # tests
cargo test -- --ignored           # the one that needs the internet
node tests/parity/generate.js     # after a change to the extension's edgeToken.js or chunk.js
node npm/build.js linux-x64=target/release/audio-cursor   # the npm packages, in npm/dist
```

```
src/
  main.rs             commands
  daemon.rs, ipc.rs   the background process, and how it is talked to
  engine.rs           playback, word by word
  edge.rs, token.rs   the voice service
  chunk.rs            splitting text, Markdown and code as speech
  hyprland.rs         hotkeys on Hyprland
  autostart.rs        starting at login
  select/             the selection on Wayland, X11 and Windows
  tui.rs              the terminal UI
npm/                  the launcher and the package builder
tests/parity/         what the extension's JavaScript gives, for the Rust to match
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Audio Cursor for the desktop</h3>
<p align="center"><a href="#audio-cursor-for-the-desktop">Back to top</a> &nbsp;·&nbsp; <a href="../README.md">Audio Cursor</a> &nbsp;·&nbsp; <a href="https://github.com/sami999khan999/audio-cursor/issues">Report an issue</a></p>
<p align="center"><sub>Made by <a href="https://github.com/sami999khan999">sami999khan999</a> &nbsp;·&nbsp; <a href="LICENSE">MIT licence</a></sub></p>
