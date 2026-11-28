use std::env;
use std::ffi::OsStr;
#[cfg(unix)]
use std::ffi::OsString;
#[cfg(unix)]
use std::path::PathBuf;

mod native_compose;
#[cfg(unix)]
mod native_engine;

fn main() {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args == [OsStr::new("--version")] || args == [OsStr::new("-v")] {
        println!("rdocker {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    if let Some(result) = native_compose::config(&args) {
        match result {
            Ok(config) if !config.is_empty() => println!("{config}"),
            Ok(_) => {}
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
    windows::run(&args);

    #[cfg(unix)]
    match native_engine::run(&args) {
        Ok(0) => {}
        Ok(code) => std::process::exit(i32::from(code)),
        Err(error) => {
            eprintln!("rdocker: {error}");
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
mod windows;

#[cfg(unix)]
fn backend() -> OsString {
    if let Some(host) = env::var_os("RDOCKER_HOST").filter(|host| !host.is_empty()) {
        return host;
    }
    let directory = env::var_os("XDG_RUNTIME_DIR")
        .filter(|path| !path.is_empty())
        .map_or_else(|| PathBuf::from("/run/rdocker"), PathBuf::from);
    let mut host = OsString::from("unix://");
    host.push(directory.join("rdocker.sock"));
    host
}
