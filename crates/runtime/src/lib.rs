use serde::Deserialize;
use std::collections::HashSet;
use std::io;

pub mod bundle;
#[cfg(target_os = "linux")]
pub mod network;

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProcessOptions {
    pub entrypoint: Option<Vec<String>>,
    pub cmd: Option<Vec<String>>,
    pub env: Option<Vec<String>>,
    pub working_dir: Option<String>,
    pub user: Option<String>,
}

#[derive(Debug)]
pub struct Process {
    pub args: Vec<String>,
    pub env: Vec<String>,
    pub cwd: String,
    pub user: String,
}

impl Process {
    pub fn resolve(image: ProcessOptions, overrides: ProcessOptions) -> io::Result<Self> {
        let explicit_entrypoint = overrides
            .entrypoint
            .as_ref()
            .is_some_and(|entrypoint| !entrypoint.is_empty());
        let mut args = overrides
            .entrypoint
            .or(image.entrypoint)
            .unwrap_or_default();
        if args == [""] {
            args.clear();
        }
        let mut command = overrides.cmd.unwrap_or_default();
        if command.is_empty() && !explicit_entrypoint {
            command = image.cmd.unwrap_or_default();
        }
        args.extend(command);
        if args.first().is_none_or(String::is_empty)
            || args.iter().any(|argument| argument.contains('\0'))
        {
            return Err(invalid("invalid or missing container command"));
        }

        let cwd = overrides
            .working_dir
            .filter(|directory| !directory.is_empty())
            .or_else(|| image.working_dir.filter(|directory| !directory.is_empty()))
            .unwrap_or_else(|| "/".to_owned());
        if !cwd.starts_with('/') || cwd.contains('\0') {
            return Err(invalid(
                "container working directory must be an absolute path",
            ));
        }
        let user = overrides
            .user
            .filter(|user| !user.is_empty())
            .or(image.user)
            .unwrap_or_default();
        Ok(Self {
            args,
            env: environment(
                image.env.unwrap_or_default(),
                overrides.env.unwrap_or_default(),
            )?,
            cwd,
            user,
        })
    }
}

fn environment(image: Vec<String>, overrides: Vec<String>) -> io::Result<Vec<String>> {
    let mut seen = HashSet::new();
    let values = overrides.into_iter().rev().chain(image.into_iter().rev());
    let mut result = Vec::new();
    for assignment in values {
        let name = assignment
            .split_once('=')
            .map_or(assignment.as_str(), |(name, _)| name);
        if name.is_empty() || assignment.contains('\0') {
            return Err(invalid("invalid container environment assignment"));
        }
        if seen.insert(name.to_owned()) && assignment.contains('=') {
            result.push(assignment);
        }
    }
    result.reverse();
    Ok(result)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
