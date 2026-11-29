//! Delegates Windows CLI commands to the managed Linux client.

use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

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
    let exe = env::current_exe().ok();
    let local_app_data = env::var_os("LOCALAPPDATA").map(PathBuf::from);
    distribution_from_paths(exe.as_deref(), local_app_data.as_deref())
}

fn distribution_from_paths(exe: Option<&Path>, local_app_data: Option<&Path>) -> String {
    let local_marker = exe.map(|path| path.with_file_name("bay.wsl-distro"));
    let fallback_marker = local_app_data.map(|dir| dir.join("bay").join("bay.wsl-distro"));
    [local_marker, fallback_marker]
        .into_iter()
        .flatten()
        .find_map(|path| {
            let value = fs::read_to_string(path).ok()?;
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        })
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

#[cfg(test)]
mod tests {
    use super::distribution_from_paths;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::{env, fs, process};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let id = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!("bay-windows-test-{}-{id}", process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn local_marker_takes_precedence_over_fallback() {
        let dir = TempDir::new();
        let exe_dir = dir.0.join("install");
        let local_app_data = dir.0.join("localappdata");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(local_app_data.join("bay")).unwrap();
        fs::write(exe_dir.join("bay.wsl-distro"), "bay-installer-qa\n").unwrap();
        fs::write(local_app_data.join("bay").join("bay.wsl-distro"), "bay\n").unwrap();

        let exe = exe_dir.join("bay.exe");
        assert_eq!(
            distribution_from_paths(Some(&exe), Some(&local_app_data)),
            "bay-installer-qa"
        );
    }

    #[test]
    fn missing_or_whitespace_local_marker_uses_fallback() {
        let dir = TempDir::new();
        let exe_dir = dir.0.join("shim");
        let local_app_data = dir.0.join("localappdata");
        fs::create_dir_all(&exe_dir).unwrap();
        fs::create_dir_all(local_app_data.join("bay")).unwrap();
        fs::write(
            local_app_data.join("bay").join("bay.wsl-distro"),
            "  bay-custom \r\n",
        )
        .unwrap();

        let exe = exe_dir.join("bay.exe");
        assert_eq!(
            distribution_from_paths(Some(&exe), Some(&local_app_data)),
            "bay-custom"
        );

        fs::write(exe_dir.join("bay.wsl-distro"), "   \r\n").unwrap();
        assert_eq!(
            distribution_from_paths(Some(&exe), Some(&local_app_data)),
            "bay-custom"
        );
    }

    #[test]
    fn missing_all_markers_defaults_to_bay() {
        let dir = TempDir::new();
        let exe = dir.0.join("shim").join("bay.exe");
        let local_app_data = dir.0.join("localappdata");
        assert_eq!(
            distribution_from_paths(Some(&exe), Some(&local_app_data)),
            "bay"
        );
        assert_eq!(distribution_from_paths(None, None), "bay");
    }
}
