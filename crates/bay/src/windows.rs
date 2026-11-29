//! Delegates Windows CLI commands to the managed Linux client.

use std::{env, ffi::OsString, fs, path::PathBuf, process::Command};

pub(super) fn print_help() {
    println!(
        "bay {} on Windows\n\
         Usage: bay <COMMAND> [ARGS...]\n\n\
         Install Bay Desktop with Setup.exe to prepare its private WSL 2 engine.\n\
         Open bay PowerShell from the Start menu to run commands such as:\n\
         \x20 bay ps\n\
         \x20 bay compose up -d --build\n\
         \x20 bay version\n\n\
         --wsl-status   Check WSL and the managed distribution from Windows.\n\
         --version      Print the bay version.\n\
         --help         Show this help.\n\n\
         Keep Bay Desktop open while you need background containers.",
        env!("CARGO_PKG_VERSION")
    );
}

fn distribution() -> String {
    env::current_exe()
        .ok()
        .and_then(|exe| fs::read_to_string(exe.with_file_name("bay.wsl-distro")).ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "bay".into())
}

fn wsl() -> Command {
    let executable = env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32/wsl.exe"))
        .unwrap_or_else(|| PathBuf::from("wsl.exe"));
    Command::new(executable)
}

fn wsl_text(bytes: &[u8]) -> String {
    // Older WSL builds emit UTF-16 on pipes. Newer builds can emit UTF-8.
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.contains(&0);
    if utf16 {
        let units: Vec<_> = bytes
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_start_matches('\u{feff}')
            .to_owned()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn check_distribution(distro: &str) -> bool {
    match wsl().args(["--list", "--quiet"]).output() {
        Ok(output) if output.status.success() => {
            if wsl_text(&output.stdout)
                .lines()
                .any(|line| line.trim().eq_ignore_ascii_case(distro))
            {
                return true;
            }
            eprintln!(
                "bay: WSL distribution '{distro}' is missing. Run Bay Desktop Setup to prepare it."
            );
        }
        Ok(output) => {
            eprintln!(
                "bay: Windows could not list WSL distributions. Run `wsl --status` in PowerShell and check that WSL 2 is enabled and available to this account."
            );
            for bytes in [&output.stderr, &output.stdout] {
                let details = wsl_text(bytes);
                if !details.trim().is_empty() {
                    eprintln!("{}", details.trim());
                }
            }
        }
        Err(error) => {
            eprintln!(
                "bay: could not start wsl.exe: {error}. Run Bay Desktop Setup to enable WSL 2."
            );
        }
    }
    false
}

pub(super) fn status() -> ! {
    let distro = distribution();
    if check_distribution(&distro) {
        println!("WSL is available. Managed distribution: {distro}.");
        println!("Open Bay Desktop to start the engine, then run `bay info` to check it.");
        std::process::exit(0);
    }
    std::process::exit(1);
}

pub(super) fn run(args: &[OsString]) -> ! {
    let distro = distribution();
    let directory = match env::current_dir() {
        Ok(directory) => directory,
        Err(error) => {
            eprintln!("bay: could not read the current directory: {error}");
            std::process::exit(1);
        }
    };
    match wsl()
        .args(["--distribution", &distro, "--user", "bay", "--cd"])
        .arg(directory)
        .args(["--exec", "/usr/local/bin/bay"])
        .args(args)
        .status()
    {
        Ok(status) => {
            if !status.success() {
                check_distribution(&distro);
            }
            std::process::exit(status.code().unwrap_or(1));
        }
        Err(error) => {
            eprintln!(
                "bay: could not start wsl.exe: {error}. Run `bay --wsl-status` for setup help."
            );
            std::process::exit(1);
        }
    }
}
