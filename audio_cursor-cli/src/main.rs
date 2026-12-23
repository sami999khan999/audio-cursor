#[cfg(target_os = "linux")]
mod autostart;
mod chunk;
mod config;
mod daemon;
mod edge;
mod engine;
mod export;
#[cfg(target_os = "linux")]
mod hyprland;
mod ipc;
mod select;
mod token;
mod tui;
mod voices;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use config::{Config, Mode};
use ipc::{Client, Request};
use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

/// Select text in any app, press a key and hear it.
///
/// Without a command, opens the terminal UI.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Read what is selected; again, to stop. Or read TEXT, or `-` for standard input
    Read { text: Option<String> },
    /// Pause, resume, or read the last text again
    Toggle,
    /// Stop reading
    Stop,
    /// Skip to the next sentence
    Next,
    /// Back to the start of this sentence, or the one before
    Prev,
    /// Save as MP3: what is selected, a text FILE, or `-` for standard input
    Export {
        file: Option<PathBuf>,
        /// Where to save it (with FILE; otherwise the export folder)
        #[arg(short, long, requires = "file")]
        output: Option<PathBuf>,
        /// Replace the output file if it exists
        #[arg(long)]
        force: bool,
    },
    /// Turn automatic mode on or off, or over if you don't say which
    Auto {
        #[arg(value_parser = ["on", "off"])]
        state: Option<String>,
    },
    /// List the voices, or those matching some words: `voices british female`
    Voices { search: Vec<String> },
    /// Change a setting: `set speed 1.25`, `set voice en-GB-SoniaNeural`
    Set { name: String, value: String },
    /// Show the settings and where they are kept
    Config,
    /// Show the hotkeys, and whether they are set
    Keys,
    /// Show what is going on
    Status,
    /// Run the background process here (it starts by itself when needed)
    Daemon,
    /// Stop the background process completely
    Quit,
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        let message = format!("{e:#}");
        eprintln!("audio-cursor: {message}");
        // Run by a hotkey, there is no terminal to see that in.
        if cfg!(target_os = "linux") && !std::io::stderr().is_terminal() && !std::io::stdin().is_terminal() {
            daemon::notify(&message);
        }
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    let ask = |request| Client::connect_or_start()?.ask(request);
    // For what makes no sense to start the background process for
    let ask_running = |request| -> Result<()> {
        if let Ok(mut client) = Client::connect() {
            client.ask(request)?;
        }
        Ok(())
    };
    match cli.command {
        None => tui::run()?,
        Some(Cmd::Read { text: None }) => drop(ask(Request::ReadSelection)?),
        Some(Cmd::Read { text: Some(text) }) => {
            let text = if text == "-" { stdin()? } else { text };
            ask(Request::Read { text, voice: None })?;
        }
        Some(Cmd::Toggle) => drop(ask(Request::Toggle)?),
        Some(Cmd::Stop) => ask_running(Request::Stop)?,
        Some(Cmd::Next) => ask_running(Request::Next)?,
        Some(Cmd::Prev) => ask_running(Request::Previous)?,
        Some(Cmd::Export { file: None, .. }) => {
            println!("{}", ask(Request::ExportSelection)?.message.unwrap_or_default());
        }
        Some(Cmd::Export { file: Some(file), output, force }) => export_file(file, output, force)?,
        Some(Cmd::Auto { state }) => {
            let mut config = Config::load()?;
            config.mode = match state.as_deref() {
                Some("on") => Mode::Auto,
                Some(_) => Mode::Hotkey,
                None if config.mode == Mode::Auto => Mode::Hotkey,
                None => Mode::Auto,
            };
            config.save()?;
            let message = match config.mode {
                Mode::Auto => {
                    // It has to be running to see a selection.
                    ask(Request::Reload)?;
                    "Automatic mode is on: whatever you select is read"
                }
                Mode::Hotkey => {
                    ask_running(Request::Reload)?;
                    "Automatic mode is off"
                }
            };
            println!("{message}");
            if cfg!(target_os = "linux") && !std::io::stdout().is_terminal() {
                daemon::notify(message);
            }
        }
        Some(Cmd::Voices { search }) => {
            let mut out = std::io::stdout().lock();
            for v in voices::search(&search.join(" ")) {
                let line = format!("{:<36} {:<16} {:<8} {}, {}", v.id, v.name, v.gender, v.language, v.country);
                if writeln!(out, "{line}").is_err() {
                    break; // `| head`
                }
            }
        }
        Some(Cmd::Set { name, value }) => {
            Config::load()?.set(&name, &value)?.save()?;
            ask_running(Request::Reload)?;
        }
        Some(Cmd::Config) => {
            println!("# {}\n{}", config::path().display(), toml::to_string_pretty(&Config::load()?)?);
        }
        Some(Cmd::Keys) => print!("{}", keys(&Config::load()?)?),
        Some(Cmd::Status) => match Client::connect() {
            Err(_) => println!("not running"),
            Ok(mut client) => {
                let status = client.ask(Request::Status { text_id: 0 })?.status.context("no status")?;
                println!("{} (version {}, process {})", status.state, status.version, status.pid);
                if status.state != "idle" {
                    println!("{}% of {} characters", status.word.0 * 100 / status.length.max(1), status.length);
                }
                if let Some((done, total)) = status.export {
                    println!("saving an MP3: {done} of {total} parts");
                }
            }
        },
        Some(Cmd::Daemon) => daemon::run()?,
        Some(Cmd::Quit) => ask_running(Request::Quit)?,
    }
    Ok(())
}

fn stdin() -> Result<String> {
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn export_file(file: PathBuf, output: Option<PathBuf>, force: bool) -> Result<()> {
    let config = Config::load()?;
    let text = if file.as_os_str() == "-" {
        stdin()?
    } else {
        let bytes = std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        String::from_utf8(bytes).with_context(|| format!("{} is not a text file", file.display()))?
    };
    let output = match output {
        Some(path) if path.exists() && !force => bail!("{} exists: add --force to replace it", path.display()),
        Some(path) => path,
        None => export::name_for(&text, &config.export_dir),
    };
    let live = std::io::stderr().is_terminal();
    let outcome = export::export(&text, &config, &output, &|done, total| {
        if live {
            let filled = done * 30 / total;
            eprint!("\r\x1b[K\x1b[34m{}\x1b[90m{}\x1b[0m {done}/{total}", "━".repeat(filled), "─".repeat(30 - filled));
        }
    });
    if live {
        eprint!("\r\x1b[K");
    }
    println!("{}", outcome?.describe());
    Ok(())
}

/// The hotkeys, and on Linux the lines that make the desktop run them.
fn keys(config: &Config) -> Result<String> {
    let hotkeys = &config.hotkeys;
    let rows = [
        (&hotkeys.read, "read", "read the selection, or stop"),
        (&hotkeys.pause, "toggle", "pause or resume"),
        (&hotkeys.export, "export", "save the selection as MP3"),
    ];
    let mut out = String::new();
    for (keys, _, what) in rows {
        out += &format!("{keys:<16} {what}\n");
    }
    if cfg!(windows) {
        out += "\nThey work while the background process runs. Change them with `audio-cursor set hotkeys.read Ctrl+Alt+R`.\n";
        return Ok(out);
    }
    #[cfg(target_os = "linux")]
    if hyprland::running() {
        let problem = Client::connect_or_start()?.ask(Request::Status { text_id: 0 })?.status.unwrap_or_default().hotkeys;
        out += &if problem.is_empty() { "\nThey are set and ready to use.\n".to_string() } else { format!("\n{problem}\n") };
        out += "Change them in the terminal UI, or with `audio-cursor set hotkeys.read Super+R`.\n";
        return Ok(out);
    }
    // In full: a desktop often starts programs without your shell's PATH.
    let exe = std::env::current_exe()?;
    let exe = exe.display();
    out += "\nYour desktop has to run them. Sway:\n\n";
    for (keys, command, _) in rows {
        let (modifiers, key) = keys.rsplit_once('+').unwrap_or(("", keys));
        let modifiers = modifiers.replace("Super", "Mod4").replace("Alt", "Mod1");
        out += &format!("bindsym {modifiers}+{} exec {exe} {command}\n", key.to_lowercase());
    }
    out += "\nElsewhere, add a custom shortcut for each in the desktop's keyboard settings:\n\n";
    for (keys, command, _) in rows {
        out += &format!("{keys:<16} {exe} {command}\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn commands_are_consistent() {
        <super::Cli as clap::CommandFactory>::command().debug_assert();
    }
}
