use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value};

use crate::interpolate::{Environment, interpolate_env};
use crate::{normalize, yaml};

#[derive(Default)]
pub struct LoadRequest {
    pub working_directory: PathBuf,
    pub project_directory: Option<PathBuf>,
    pub files: Vec<PathBuf>,
    pub env_files: Vec<PathBuf>,
    pub environment: BTreeMap<String, String>,
    pub project_name: Option<String>,
    pub profiles: Vec<String>,
}

pub struct Project {
    pub name: String,
    model: Map<String, Value>,
    declared_profiles: BTreeSet<String>,
}

impl Project {
    pub fn canonical_json(&self) -> serde_json::Result<String> {
        serde_json::to_string_pretty(&self.model)
    }

    pub fn service_names(&self) -> impl Iterator<Item = &str> {
        self.model
            .get("services")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(Map::keys)
            .map(String::as_str)
    }

    pub fn profiles(&self) -> impl Iterator<Item = &str> {
        self.declared_profiles.iter().map(String::as_str)
    }
}

#[derive(Debug)]
pub struct LoadError(String);

impl fmt::Display for LoadError {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

impl From<String> for LoadError {
    fn from(error: String) -> Self {
        Self(error)
    }
}

pub fn load_project(request: &LoadRequest) -> Result<Project, LoadError> {
    let cwd = &request.working_directory;
    let mut environment = request.environment.clone();
    if request.env_files.is_empty() {
        read_env_file(
            &cwd.join(".env"),
            &mut environment,
            &request.environment,
            false,
        )?;
    } else {
        for path in &request.env_files {
            read_env_file(
                &cwd.join(path),
                &mut environment,
                &request.environment,
                true,
            )?;
        }
    }
    let files = find_files(request, &environment)?;
    let directory = request.project_directory.as_ref().map_or_else(
        || files[0].parent().unwrap_or(cwd).to_path_buf(),
        |directory| clean_path(&cwd.join(directory)),
    );
    if request.env_files.is_empty() && directory != *cwd {
        let precedence = environment.clone();
        read_env_file(
            &directory.join(".env"),
            &mut environment,
            &precedence,
            false,
        )?;
    }

    let mut model = Map::new();
    for file in files {
        let document = load_file(&file, &directory, &environment, &mut Vec::new())?;
        merge(&mut model, document, false)?;
    }
    let configured_name = model.remove("name");
    let name = request
        .project_name
        .as_deref()
        .or_else(|| environment.get("COMPOSE_PROJECT_NAME").map(String::as_str))
        .or_else(|| configured_name.as_ref().and_then(Value::as_str))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            directory
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
                .chars()
                .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
                .collect::<String>()
                .trim_start_matches(['-', '_'])
                .into()
        });
    if !name.starts_with(|ch: char| ch.is_ascii_lowercase() || ch.is_ascii_digit())
        || !name
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '-' | '_'))
    {
        return Err(LoadError(format!("invalid Compose project name {name:?}")));
    }
    let profiles: Vec<_> = if request.profiles.is_empty() {
        environment
            .get("COMPOSE_PROFILES")
            .map_or_else(Vec::new, |value| value.split(',').collect())
    } else {
        request.profiles.iter().map(String::as_str).collect()
    };
    let declared_profiles = model
        .get("services")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
        .filter_map(|service| service.get("profiles").and_then(Value::as_array))
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    normalize::project(&mut model, &name, &profiles)?;
    Ok(Project {
        name,
        model,
        declared_profiles,
    })
}

fn find_files(request: &LoadRequest, environment: &Environment) -> Result<Vec<PathBuf>, String> {
    let cwd = &request.working_directory;
    if !request.files.is_empty() {
        return Ok(request
            .files
            .iter()
            .map(|file| clean_path(&cwd.join(file)))
            .collect());
    }
    if let Some(files) = environment
        .get("COMPOSE_FILE")
        .filter(|files| !files.is_empty())
    {
        let separator = environment
            .get("COMPOSE_PATH_SEPARATOR")
            .filter(|value| !value.is_empty())
            .map_or(if cfg!(windows) { ";" } else { ":" }, String::as_str);
        return Ok(files
            .split(separator)
            .map(|file| clean_path(&cwd.join(file)))
            .collect());
    }
    let search = request
        .project_directory
        .as_ref()
        .map_or_else(|| cwd.clone(), |directory| cwd.join(directory));
    for parent in search.ancestors() {
        let paths = [
            "compose.yaml",
            "compose.yml",
            "docker-compose.yaml",
            "docker-compose.yml",
        ];
        if let Some(file) = paths
            .iter()
            .map(|name| parent.join(name))
            .find(|file| file.is_file())
        {
            let overrides = [
                "compose.override.yaml",
                "compose.override.yml",
                "docker-compose.override.yaml",
                "docker-compose.override.yml",
            ];
            let mut files = vec![file];
            files.extend(
                overrides
                    .iter()
                    .map(|name| parent.join(name))
                    .find(|file| file.is_file()),
            );
            return Ok(files);
        }
    }
    Err("no Compose configuration file found".into())
}

fn read_env_file(
    path: &Path,
    environment: &mut Environment,
    precedence: &Environment,
    required: bool,
) -> Result<(), String> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if !required && error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    for (index, line) in content.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let (key, value) = line.split_once(['=', ':']).unwrap_or((line, ""));
        let key = key.trim_end();
        if precedence.contains_key(key) {
            continue;
        }
        let fail = |error| format!("{}:{}: {error}", path.display(), index + 1);
        if key.is_empty() || key.contains(char::is_whitespace) {
            return Err(fail("invalid environment variable name"));
        }
        let value = value.trim_start();
        let parsed = match value.as_bytes().first() {
            Some(b'\'' | b'"') => {
                let quote = value.as_bytes()[0] as char;
                let end = value
                    .rfind(quote)
                    .filter(|end| *end > 0)
                    .ok_or_else(|| fail("unterminated quoted environment value"))?;
                if !value[end + 1..].trim().is_empty()
                    && !value[end + 1..].trim_start().starts_with('#')
                {
                    return Err(fail("unexpected text after quoted environment value"));
                }
                let inner = &value[1..end];
                if quote == '\'' {
                    inner.replace("\\'", "'")
                } else {
                    interpolate_env(inner, environment)
                        .map_err(|error| format!("{}:{}: {error}", path.display(), index + 1))?
                }
            }
            _ => {
                let end = value
                    .char_indices()
                    .find(|(at, ch)| {
                        *ch == '#' && (*at == 0 || value[..*at].ends_with(char::is_whitespace))
                    })
                    .map_or(value.len(), |(at, _)| at);
                interpolate_env(value[..end].trim_end(), environment)
                    .map_err(|error| format!("{}:{}: {error}", path.display(), index + 1))?
            }
        };
        environment.insert(key.into(), parsed);
    }
    Ok(())
}

fn load_file(
    file: &Path,
    base: &Path,
    environment: &Environment,
    stack: &mut Vec<PathBuf>,
) -> Result<Map<String, Value>, String> {
    let identity = file
        .canonicalize()
        .map_err(|error| format!("{}: {error}", file.display()))?;
    if stack.len() >= 64 || stack.contains(&identity) {
        return Err(format!(
            "{}: circular or excessively nested Compose include",
            file.display()
        ));
    }
    stack.push(identity);
    let content =
        fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let mut document = yaml::parse(&content, environment)
        .map_err(|error| format!("{}: {error}", file.display()))?;
    normalize::file(&mut document, base, environment)
        .map_err(|error| format!("{}: {error}", file.display()))?;
    if let Some(includes) = document.remove("include") {
        let includes = includes.as_array().ok_or("include must be a list")?;
        for include in includes {
            let path = include
                .as_str()
                .ok_or("native preview supports short-form local include")?;
            let file = file.parent().unwrap_or(base).join(path);
            let base = file.parent().unwrap_or(base);
            let mut included_env = environment.clone();
            read_env_file(&base.join(".env"), &mut included_env, environment, false)?;
            let mut included = load_file(&file, base, &included_env, stack)?;
            included.remove("name");
            merge(&mut document, included, true)?;
        }
    }
    stack.pop();
    Ok(document)
}

fn merge(
    target: &mut Map<String, Value>,
    source: Map<String, Value>,
    include: bool,
) -> Result<(), String> {
    for (key, value) in source {
        match target.entry(key.clone()) {
            serde_json::map::Entry::Vacant(entry) => {
                entry.insert(value);
            }
            serde_json::map::Entry::Occupied(mut entry) if include => {
                if let (Some(resources), Value::Object(incoming)) =
                    (entry.get_mut().as_object_mut(), value)
                {
                    for (name, value) in incoming {
                        if let Some(current) = resources.get(&name) {
                            if current != &value {
                                return Err(format!("conflicting included resource {key}.{name}"));
                            }
                        } else {
                            resources.insert(name, value);
                        }
                    }
                } else {
                    return Err(format!("conflicting include field {key}"));
                }
            }
            serde_json::map::Entry::Occupied(mut entry) => {
                merge_value(entry.get_mut(), value, &key)?
            }
        }
    }
    Ok(())
}

fn merge_value(target: &mut Value, source: Value, key: &str) -> Result<(), String> {
    match (target, source) {
        (Value::Object(target), Value::Object(source)) => merge(target, source, false),
        (Value::Array(target), Value::Array(source)) if key == "volumes" => {
            for item in source {
                if let Some(path) = item.get("target").and_then(Value::as_str)
                    && let Some(previous) = target
                        .iter_mut()
                        .find(|entry| entry.get("target").and_then(Value::as_str) == Some(path))
                {
                    *previous = item;
                } else {
                    target.push(item);
                }
            }
            Ok(())
        }
        (Value::Array(target), Value::Array(mut source))
            if !matches!(key, "command" | "entrypoint" | "test") =>
        {
            target.append(&mut source);
            Ok(())
        }
        (target, source) => {
            *target = source;
            Ok(())
        }
    }
}

pub(crate) fn clean_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if normalized.file_name().is_some_and(|name| name != "..") => {
                normalized.pop();
            }
            Component::ParentDir if normalized.has_root() => {}
            component => normalized.push(component),
        }
    }
    normalized
}
