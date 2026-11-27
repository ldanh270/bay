use std::env;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Command;

mod native_compose;

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args == [OsStr::new("--version")] || args == [OsStr::new("-v")] {
        println!("rdocker {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    if let Some(result) = native_compose::config(&args) {
        match result {
            Ok(config) => println!("{config}"),
            Err(error) => {
                eprintln!("rdocker: {error}");
                std::process::exit(1);
            }
        }
        return;
    }

    #[cfg(windows)]
    match args.as_slice() {
        [] => return windows::print_help(),
        [argument] if ["--help", "-h", "help"].iter().any(|flag| argument == flag) => {
            return windows::print_help();
        }
        [argument] if argument == "--wsl-status" => windows::status(),
        _ => {}
    }

    #[cfg(windows)]
    if ["RDOCKER_HOST", "RDOCKER_DOCKER_CLI"]
        .iter()
        .all(|key| env::var_os(key).is_none_or(|value| value.is_empty()))
    {
        windows::run(&args);
    }

    let docker = env::var_os("RDOCKER_DOCKER_CLI").unwrap_or_else(|| "docker".into());
    let mut client = Command::new(docker);
    client
        .env_remove("DOCKER_CONTEXT")
        .env("DOCKER_HOST", backend())
        .args(args);

    #[cfg(unix)]
    let error = {
        use std::os::unix::process::CommandExt;
        client.exec()
    };
    #[cfg(not(unix))]
    let error = match client.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => error,
    };

    eprintln!("rdocker: unable to launch the Docker CLI (RDOCKER_DOCKER_CLI): {error}");
    std::process::exit(if error.kind() == std::io::ErrorKind::NotFound {
        127
    } else {
        126
    });
}

#[cfg(windows)]
mod windows;

fn backend() -> OsString {
    if let Some(host) = env::var_os("RDOCKER_HOST").filter(|host| !host.is_empty()) {
        return host;
    }
    if cfg!(windows) {
        return "npipe:////./pipe/rdocker_engine".into();
    }
    let directory = env::var_os("XDG_RUNTIME_DIR")
        .filter(|path| !path.is_empty())
        .map_or_else(|| PathBuf::from("/run/rdocker"), PathBuf::from);
    let mut host = OsString::from("unix://");
    host.push(directory.join("rdocker.sock"));
    host
}
