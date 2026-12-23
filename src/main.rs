#![windows_subsystem = "windows"]

#[cfg(not(windows))]
compile_error!(
    "Porofessor Standalone is a Windows app, so porofessor-patch only builds for Windows"
);

mod system;
mod ui;

use std::{path::PathBuf, process::ExitCode};

use porofessor_patch::{Error, State, Storage};

const USAGE: &str = "\
Usage: porofessor-patch [COMMAND] [--storage <DIR>]

Without a command, opens the window.

Commands:
  patch     Remove the ads
  restore   Bring the ads back
  status    Show the current state (exit code 0 removed, 3 shown, 4 no profile yet)

Options:
  --storage <DIR>  Use this 'Local Storage\\leveldb' folder instead of Porofessor's
  --version        Show the version
  --help           Show this help";

fn main() -> ExitCode {
    let mut command = None;
    let mut dir = None;
    let mut bad_usage = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--storage") => match args.next() {
                Some(path) => dir = Some(PathBuf::from(path)),
                None => bad_usage = true,
            },
            Some(text) if command.is_none() => command = Some(text.to_owned()),
            _ => bad_usage = true,
        }
    }
    let storage = Storage::new(dir.unwrap_or_else(system::storage_dir));

    if command.is_none() && !bad_usage {
        return match ui::run(storage) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                system::error_box(&format!("The window could not be opened: {error}"));
                ExitCode::FAILURE
            }
        };
    }

    system::attach_console();
    let result = match command.as_deref() {
        Some("patch") if !bad_usage => set(&storage, true),
        Some("restore") if !bad_usage => set(&storage, false),
        Some("status") if !bad_usage => storage.state(),
        Some("--version" | "-V") if !bad_usage => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h") if !bad_usage => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(state) => {
            println!(
                "{}",
                match state {
                    State::AdsRemoved => "ads removed",
                    State::AdsShown => "ads shown",
                    State::NotCreated => "no profile yet, open Porofessor once",
                }
            );
            match (command.as_deref(), state) {
                (Some("status"), State::AdsShown) => ExitCode::from(3),
                (Some("status"), State::NotCreated) => ExitCode::from(4),
                _ => ExitCode::SUCCESS,
            }
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn set(storage: &Storage, remove_ads: bool) -> Result<State, Error> {
    if system::porofessor_is_running() {
        return Err(Error::Running);
    }
    storage.set(remove_ads)?;
    storage.state()
}
