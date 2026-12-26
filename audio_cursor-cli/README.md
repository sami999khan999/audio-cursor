<div align="center">

<img src="docs/logo.svg" width="96" alt="">

# Audio Cursor for the desktop

**Select text in any app, press a key and hear it.**

A small background program that reads whatever you have selected, in the browser, the terminal or anywhere else, in the same natural voices as the Audio Cursor extensions. Pick the voice and change the settings in its app window or in the terminal.

![Rust](https://img.shields.io/badge/Rust-2024-1a1b26?style=for-the-badge&logo=rust&logoColor=e0af68&labelColor=292e42) ![Linux](https://img.shields.io/badge/Linux-Wayland%20%2B%20X11-1a1b26?style=for-the-badge&logo=linux&logoColor=c0caf5&labelColor=292e42) ![Windows](https://img.shields.io/badge/Windows-beta-1a1b26?style=for-the-badge&logo=gitforwindows&logoColor=6b8fe0&labelColor=292e42) ![npm](https://img.shields.io/badge/npm-0.5.2-6b8fe0?style=for-the-badge&logo=npm&logoColor=f7768e&labelColor=292e42)

[**Features**](#features) &nbsp;·&nbsp; [**Screenshots**](#screenshots) &nbsp;·&nbsp; [**Getting started**](#getting-started) &nbsp;·&nbsp; [**How it works**](#how-it-works) &nbsp;·&nbsp; [**Development**](#development)

</div>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Features</h3>
<p align="center">One key, in every app.</p>

<table>
  <tr>
    <td width="33%" align="center" valign="top"><b>Any app</b><br><sub>It reads the selection in browsers, terminals, editors and other desktop apps.</sub></td>
    <td width="33%" align="center" valign="top"><b>322 natural voices</b><br><sub>Search them by name, language or country, and listen before you choose.</sub></td>
    <td width="33%" align="center" valign="top"><b>Live word sync</b><br><sub>The window and the terminal UI mark each word as it is said.</sub></td>
  </tr>
  <tr>
    <td align="center" valign="top"><b>MP3 export</b><br><sub>Save the selection, a recent text or a whole file, and watch it get there.</sub></td>
    <td align="center" valign="top"><b>Automatic mode</b><br><sub>Turn it on and each new selection is read without pressing anything.</sub></td>
    <td align="center" valign="top"><b>Careful around games</b><br><sub>It uses no injection, keyboard hooks or admin rights, and nothing is shown over a fullscreen window.</sub></td>
  </tr>
</table>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Screenshots</h3>
<p align="center">The app, opened with <code>audio-cursor gui</code>, and the terminal UI, opened with <code>audio-cursor</code>.</p>

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/app-now.png" alt="The app: Now"></td>
    <td width="50%"><img src="docs/screenshots/app-voices.png" alt="The app: Voices"></td>
  </tr>
  <tr>
    <td align="center"><b>Now</b><br><sub>Type, paste or open a text, and click any word to go on from there.</sub></td>
    <td align="center"><b>Voices</b><br><sub>Listen before you choose, and keep your favourites at the top.</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="docs/screenshots/app-settings.png" alt="The app: Settings"></td>
    <td width="50%"><img src="docs/screenshots/now.png" alt="The terminal UI"></td>
  </tr>
  <tr>
    <td align="center"><b>Settings</b><br><sub>Every change applies at once, in a light or a dark theme.</sub></td>
    <td align="center"><b>Terminal UI</b><br><sub>A cassette deck with everything the app has, for the keyboard and the mouse.</sub></td>
  </tr>
</table>

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Getting started</h3>
<p align="center">Install it, open it once, select something.</p>

> [!NOTE]
> Needs Node 18+ to install, and the internet to speak: the text you listen to is sent to Microsoft's Edge voice service. The hotkeys are set by themselves on Hyprland and Windows; on other Linux desktops, `audio-cursor keys` prints what to add. On Linux the app window needs WebKitGTK 4.1 (`webkit2gtk-4.1`, or `libwebkit2gtk-4.1-0` on Debian and Ubuntu); everything else works without it. On Windows, close the app and run `audio-cursor quit` before updating, because Windows locks a program that is running.

```sh
npm install -g audio-cursor
audio-cursor gui        # opens the app and sets the hotkeys
audio-cursor            # or the terminal UI
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Usage</h3>
<p align="center">The hotkeys below are for Linux; on Windows they are Ctrl+Alt+R, P and M.</p>

<table>
  <tr>
    <td width="25%" align="center" valign="top"><b>1 &nbsp;·&nbsp; Select</b><br><sub>Mark some text in any app, without copying it.</sub></td>
    <td width="25%" align="center" valign="top"><b>2 &nbsp;·&nbsp; Super+R</b><br><sub>It is read to you, and the same key stops it.</sub></td>
    <td width="25%" align="center" valign="top"><b>3 &nbsp;·&nbsp; Super+Shift+R</b><br><sub>Pause and go on, or read the new text if you selected another.</sub></td>
    <td width="25%" align="center" valign="top"><b>4 &nbsp;·&nbsp; Super+Shift+E</b><br><sub>Save the selection as an MP3 in your music folder.</sub></td>
  </tr>
</table>

```sh
audio-cursor read "Some words"               # or `-` for standard input
audio-cursor export notes.txt -o notes.mp3   # a whole file
audio-cursor recent 2                        # the text before the last, again
audio-cursor seek 50%                        # go to a place in the text
audio-cursor volume -10                      # or 80; `speed` works the same way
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
  A[Hotkey, command, app or terminal UI] --> B[Background process]
  C[Selection in any app] --> B
  B --> D[Edge voice service]
  D --> E[Speakers or MP3]
```

<table>
  <tr>
    <td width="33%" align="center" valign="top"><b>Linux</b><br><sub>Shared selections are read directly. On Hyprland, an app that shares nothing is asked to copy, and your clipboard is put back.</sub></td>
    <td width="33%" align="center" valign="top"><b>Windows</b><br><sub>The selection is copied for a moment and your clipboard is put back.</sub></td>
    <td width="33%" align="center" valign="top"><b>Games</b><br><sub>A fullscreen window or a game on your list is never sent a copy key.</sub></td>
  </tr>
</table>

> [!NOTE]
> Where text cannot be read directly, such as in a fullscreen window, copy it yourself and press the hotkey within ten seconds. If Hyprland has `middle_click_paste` off, automatic mode reads only what you copy. Windows is a beta that has not been tried on a real machine yet. No anti-cheat has approved this program, so run `audio-cursor quit` before a game if you want to be sure.

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Configuration</h3>
<p align="center">The app and the terminal UI change these, or edit <code>~/.config/audio-cursor/config.toml</code> (<code>%APPDATA%</code> on Windows).</p>

```toml
voice = "en-US-JennyNeural"
speed = 1.0                    # 0.5 to 2
pitch = 1.0                    # 0 to 2
volume = 1.0                   # 0 to 1
favorites = []                 # voices kept at hand in the app
mode = "hotkey"                # or "auto"
auto_delay_ms = 600            # automatic mode waits this long for the selection to settle
auto_min_chars = 12            # and leaves shorter ones alone
ignored_apps = ["keepassxc"]   # no reading in these, and no copy key on Linux
games = []                     # programs no key is ever sent to
speak_code = false             # say === as "strictly equals"
markdown = true                # read Markdown as prose
export_dir = "/home/me/Music/Audio Cursor"
start_at_login = false         # have the hotkeys from login on
remember_texts = false         # keep the last texts in a file, for after a restart
theme = "system"               # the app's: or "light", "dark"
text_size = 1.0                # 0.6 to 2, in the app
screen = "deck"                # the colours of the terminal UI and the display: or "green", "amber"

[hotkeys]
read = "Super+R"
pause = "Super+Shift+R"
export = "Super+Shift+E"
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Development</h3>
<p align="center">Needs Rust 1.91+; on Linux also the ALSA headers, and those of WebKitGTK 4.1 for the app.</p>

```sh
cargo run                         # the terminal UI
cargo run --features gui --bin audio-cursor-gui   # the app
cargo test --all-features         # tests
cargo test -- --ignored           # the one that needs the internet
node tests/parity/generate.js     # after a change to the extension's edgeToken.js or chunk.js
node npm/build.js linux-x64=target/release   # the npm packages, in npm/dist
```

```
src/
  main.rs             commands
  lib.rs              what the command and the app share
  daemon.rs, ipc.rs   the background process, and how it is talked to
  engine.rs           playback, word by word
  sound.rs            softening S sounds, and the sample rate of the speakers
  edge.rs, token.rs   the voice service
  chunk.rs            splitting text, Markdown and code as speech
  hyprland.rs         hotkeys on Hyprland
  notify.rs           desktop notifications, and how a saving goes
  autostart*.rs       starting at login, and the menu entry
  select/             the selection on Wayland, X11 and Windows
  library.rs          the saved MP3s, and reading text files
  tui/                the terminal UI: its pages, the deck, colours and settings
  gui/                the app window
ui/                   its pages: plain HTML, CSS and JavaScript
npm/                  the launcher and the package builder
tests/windows.ps1     the real thing on Windows: Notepad, hotkeys, the app window
tests/parity/         what the extension's JavaScript gives, for the Rust to match
```

<p align="center"><img src="docs/readme/divider.svg" width="100%" height="48" alt=""></p>

<h3 align="center">Audio Cursor for the desktop</h3>
<p align="center"><a href="#audio-cursor-for-the-desktop">Back to top</a> &nbsp;·&nbsp; <a href="../README.md">Audio Cursor</a> &nbsp;·&nbsp; <a href="https://github.com/sami999khan999/audio-cursor/issues">Report an issue</a></p>
<p align="center"><sub>Made by <a href="https://github.com/sami999khan999">sami999khan999</a> &nbsp;·&nbsp; <a href="LICENSE">MIT licence</a></sub></p>
