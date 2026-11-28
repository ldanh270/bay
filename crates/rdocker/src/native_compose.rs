use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

use rdocker_compose::{LoadRequest, load_project};

pub fn config(args: &[OsString]) -> Option<Result<String, String>> {
    if args.first()? != "compose" {
        return None;
    }
    let (options, command) = split_options(&args[1..])?;
    if command.first()? != "config" {
        return None;
    }
    Some(render_config(options, &command[1..]))
}

type Options<'a> = Vec<(&'a str, OsString)>;

pub fn split_options(args: &[OsString]) -> Option<(Options<'_>, &[OsString])> {
    let mut options = Vec::new();
    let mut cursor = args.iter();
    loop {
        let rest = cursor.as_slice();
        let arg = cursor.next()?.to_str()?;
        if !arg.starts_with('-') {
            return Some((options, rest));
        }
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(key, value)| (key, Some(value)));
        if !matches!(
            flag,
            "-f" | "--file"
                | "--env-file"
                | "--project-directory"
                | "-p"
                | "--project-name"
                | "--profile"
                | "--progress"
                | "--ansi"
        ) {
            return None;
        }
        let value = inline
            .map(OsString::from)
            .or_else(|| cursor.next().cloned())?;
        options.push((flag, value));
    }
}

pub fn load_request(options: Options<'_>) -> Result<LoadRequest, String> {
    let mut request = LoadRequest {
        working_directory: env::current_dir().map_err(|error| error.to_string())?,
        environment: env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
            .collect(),
        ..LoadRequest::default()
    };
    for (flag, value) in options {
        match flag {
            "-f" | "--file" => request.files.push(PathBuf::from(value)),
            "--env-file" => request.env_files.push(PathBuf::from(value)),
            "--project-directory" => request.project_directory = Some(PathBuf::from(value)),
            "-p" | "--project-name" => {
                request.project_name =
                    Some(value.into_string().map_err(|_| "invalid project name")?)
            }
            "--profile" => request
                .profiles
                .push(value.into_string().map_err(|_| "invalid profile")?),
            "--progress" | "--ansi" => {}
            other => return Err(format!("unsupported native Compose option {other}")),
        }
    }
    Ok(request)
}

fn render_config(options: Options<'_>, output: &[OsString]) -> Result<String, String> {
    let project = load_project(&load_request(options)?).map_err(|error| error.to_string())?;
    match output {
        [flag] if flag == "--quiet" || flag == "-q" => Ok(String::new()),
        [flag] if flag == "--services" => {
            Ok(project.service_names().collect::<Vec<_>>().join("\n"))
        }
        [flag] if flag == "--profiles" => Ok(project.profiles().collect::<Vec<_>>().join("\n")),
        [flag, format] if flag == "--format" && format == "json" => {
            project.canonical_json().map_err(|error| error.to_string())
        }
        [flag] if flag == "--format=json" => {
            project.canonical_json().map_err(|error| error.to_string())
        }
        _ => Err(
            "rdocker compose config supports --format json, --services, --profiles and --quiet"
                .into(),
        ),
    }
}
