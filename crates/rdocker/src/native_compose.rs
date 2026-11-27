use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

use rdocker_compose::{LoadRequest, load_project};

pub fn config(args: &[OsString]) -> Option<Result<String, String>> {
    if env::var_os("RDOCKER_NATIVE_COMPOSE").as_deref() != Some("1".as_ref())
        || args.first()? != "compose"
    {
        return None;
    }
    let mut options = Vec::new();
    let mut args = args[1..].iter();
    loop {
        let arg = args.next()?.to_str()?;
        if arg == "config" {
            break;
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
        ) {
            return None;
        }
        let value = inline
            .map(OsString::from)
            .or_else(|| args.next().cloned())?;
        options.push((flag, value));
    }
    Some(render_config(options, args.as_slice()))
}

fn render_config(options: Vec<(&str, OsString)>, output: &[OsString]) -> Result<String, String> {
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
            "--progress" => {}
            other => return Err(format!("unsupported native Compose option {other}")),
        }
    }
    let project = load_project(&request).map_err(|error| error.to_string())?;
    match output {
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
        _ => Err("native preview supports config --format json, --services and --profiles".into()),
    }
}
