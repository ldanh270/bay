use crate::invalid;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
};

#[derive(Debug, Deserialize)]
pub struct BuildRequest {
    pub context: PathBuf,
    pub dockerfile: PathBuf,
    pub tag: String,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    pub target: Option<String>,
    pub network: Option<String>,
    pub platform: Option<String>,
    #[serde(default)]
    pub no_cache: bool,
    #[serde(default)]
    pub pull: bool,
}

#[derive(Debug)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct BuildGraph {
    pub(crate) stages: Vec<Stage>,
    pub(crate) requested: usize,
    pub(crate) required: BTreeSet<usize>,
    pub(crate) global_args: BTreeMap<String, String>,
    pub(crate) network: Network,
}

#[derive(Debug, Serialize)]
pub(crate) struct Stage {
    pub(crate) name: Option<String>,
    pub(crate) base: Source,
    pub(crate) instructions: Vec<Step>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) enum Source {
    Empty,
    Image(String),
    Stage(usize),
}

#[derive(Debug, Serialize)]
pub(crate) struct Step {
    pub(crate) line: usize,
    pub(crate) instruction: Instruction,
}

#[derive(Debug, Serialize)]
pub(crate) enum Instruction {
    Arg(String, Option<String>),
    Env(Vec<(String, String)>),
    Label(Vec<(String, String)>),
    Run(Command, Option<Network>, Vec<RunMount>),
    Copy {
        source: Option<Source>,
        paths: Vec<String>,
        chmod: Option<String>,
        chown: Option<String>,
        add: bool,
    },
    Command(Command),
    Entrypoint(Command),
    Shell(Vec<String>),
    Workdir(String),
    User(String),
    Expose(Vec<String>),
    Volume(Vec<String>),
    StopSignal(String),
    Maintainer(String),
    HealthCheck(String),
}

#[derive(Debug, Serialize)]
pub(crate) enum Command {
    Exec(Vec<String>),
    Shell(String),
}

#[derive(Debug, Serialize)]
pub(crate) enum RunMount {
    Bind {
        target: String,
        source: String,
    },
    Tmpfs {
        target: String,
        size: Option<String>,
    },
    Cache {
        target: String,
        id: Option<String>,
        locked: bool,
    },
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) enum Network {
    Default,
    None,
}

pub fn compile(request: &BuildRequest) -> io::Result<BuildGraph> {
    #[cfg(target_os = "linux")]
    let recipe = {
        use std::io::Read;
        let file = crate::filesystem::open_file(&request.dockerfile)?;
        let limit = 4 * 1024 * 1024;
        let mut recipe = String::new();
        file.take(limit + 1).read_to_string(&mut recipe)?;
        if recipe.len() as u64 > limit {
            return Err(invalid("Dockerfile exceeds the size limit"));
        }
        recipe
    };
    #[cfg(not(target_os = "linux"))]
    let recipe = std::fs::read_to_string(&request.dockerfile)?;
    let network = parse_network(request.network.as_deref().unwrap_or("default"))?;
    check_platform(request.platform.as_deref().unwrap_or_default())?;
    let mut global_args = platform_args();
    let mut stages: Vec<Stage> = Vec::new();
    let mut names = BTreeMap::new();

    for (line, instruction) in lines(&recipe)? {
        let result = (|| {
            let (keyword, value) = instruction
                .split_once(char::is_whitespace)
                .ok_or_else(|| invalid("missing instruction arguments"))?;
            let value = value.trim();
            if value.is_empty() {
                return Err(invalid("missing instruction arguments"));
            }
            let keyword = keyword.to_ascii_uppercase();
            if keyword == "FROM" {
                let (name, image) = from(value, &global_args)?;
                if let Some(name) = &name {
                    if names.insert(name.clone(), stages.len()).is_some() {
                        return Err(invalid(format!("duplicate stage {name}")));
                    }
                }
                let base = match resolve_source(&image, &names, stages.len())? {
                    Source::Image(name) if name.eq_ignore_ascii_case("scratch") => Source::Empty,
                    source => source,
                };
                stages.push(Stage {
                    name,
                    base,
                    instructions: Vec::new(),
                });
            } else if let Some(stage_index) = stages.len().checked_sub(1) {
                let instruction = parse(&keyword, value, &names, stage_index)?;
                stages[stage_index]
                    .instructions
                    .push(Step { line, instruction });
            } else if keyword == "ARG" {
                let (name, default) = parse_arg(value)?;
                if let Some(value) = request
                    .args
                    .get(&name)
                    .cloned()
                    .or_else(|| default.map(|value| expand(&value, &global_args)))
                {
                    global_args.insert(name, value);
                }
            } else {
                return Err(invalid("only ARG may precede the first FROM"));
            }
            Ok(())
        })();
        result.map_err(|error: io::Error| invalid(format!("Dockerfile line {line}: {error}")))?;
    }

    let requested = match request.target.as_deref() {
        Some(target) => *names
            .get(&target.to_ascii_lowercase())
            .ok_or_else(|| invalid(format!("unknown build target {target:?}")))?,
        None => stages
            .len()
            .checked_sub(1)
            .ok_or_else(|| invalid("Dockerfile has no FROM instruction"))?,
    };
    let mut required = BTreeSet::new();
    let mut pending = vec![requested];
    while let Some(index) = pending.pop() {
        if !required.insert(index) {
            continue;
        }
        let stage = &stages[index];
        if let Source::Stage(previous) = stage.base {
            pending.push(previous);
        }
        for step in &stage.instructions {
            if let Instruction::Copy {
                source: Some(Source::Stage(previous)),
                ..
            } = step.instruction
            {
                pending.push(previous);
            }
        }
    }
    Ok(BuildGraph {
        stages,
        requested,
        required,
        global_args,
        network,
    })
}

fn lines(recipe: &str) -> io::Result<Vec<(usize, String)>> {
    let mut result = Vec::new();
    let mut pending = String::new();
    let mut start = 0;
    let mut escape = '\\';
    let mut directives = true;
    for (i, line) in recipe.trim_start_matches('\u{feff}').lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            directives = false;
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix('#') {
            if directives {
                if let Some((key, value)) = comment.trim().split_once('=') {
                    match key.trim().to_ascii_lowercase().as_str() {
                        "escape" => match value.trim() {
                            "\\" => escape = '\\',
                            "`" => escape = '`',
                            _ => {
                                return Err(invalid(
                                    "Dockerfile escape must be a backslash or backtick",
                                ));
                            }
                        },
                        "syntax" => {
                            let reference = value
                                .trim()
                                .split_once(':')
                                .map_or(value.trim(), |(name, _)| name);
                            if !matches!(
                                reference,
                                "docker/dockerfile" | "docker.io/docker/dockerfile"
                            ) {
                                return Err(invalid(
                                    "external Dockerfile frontends are unsupported",
                                ));
                            }
                        }
                        _ => directives = false,
                    }
                } else {
                    directives = false;
                }
            }
            continue;
        }
        directives = false;
        if pending.is_empty() {
            start = i + 1;
        }
        let line = line.trim_end();
        let run = line
            .chars()
            .rev()
            .take_while(|character| *character == escape)
            .count();
        if run % 2 == 1 {
            pending.push_str(
                line.strip_suffix(escape)
                    .expect("continued line has escape"),
            );
        } else {
            pending.push_str(line);
            result.push((start, std::mem::take(&mut pending).trim().to_owned()));
        }
    }
    if !pending.is_empty() {
        return Err(invalid(format!(
            "unterminated Dockerfile continuation at line {start}"
        )));
    }
    Ok(result)
}

fn from(input: &str, globals: &BTreeMap<String, String>) -> io::Result<(Option<String>, String)> {
    let tokens = words(input)?;
    let mut words = tokens.iter().map(String::as_str).peekable();
    while let Some(option) = words.peek().filter(|option| option.starts_with("--")) {
        let Some(platform) = option.strip_prefix("--platform=") else {
            return Err(invalid(format!("unsupported FROM option {option:?}")));
        };
        check_platform(&expand(platform, globals))?;
        words.next();
    }
    let image = expand(
        words
            .next()
            .ok_or_else(|| invalid("FROM is missing an image"))?,
        globals,
    );
    if image.is_empty() {
        return Err(invalid("FROM expanded to an empty image"));
    }
    let name = match (words.next(), words.next(), words.next()) {
        (None, None, None) => None,
        (Some(as_keyword), Some(name), None) if as_keyword.eq_ignore_ascii_case("as") => {
            if name.is_empty()
                || !name.as_bytes()[0].is_ascii_alphabetic()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            {
                return Err(invalid(format!("invalid stage name {name:?}")));
            }
            Some(name.to_ascii_lowercase())
        }
        _ => return Err(invalid("FROM must have the form FROM image [AS stage]")),
    };
    Ok((name, image))
}

fn resolve_source(
    name: &str,
    names: &BTreeMap<String, usize>,
    current: usize,
) -> io::Result<Source> {
    if let Some(&index) = names.get(&name.to_ascii_lowercase()) {
        if index >= current {
            return Err(invalid(format!("circular dependency on stage {name}")));
        }
        return Ok(Source::Stage(index));
    }
    Ok(Source::Image(name.to_owned()))
}

fn parse(
    keyword: &str,
    input: &str,
    names: &BTreeMap<String, usize>,
    current: usize,
) -> io::Result<Instruction> {
    Ok(match keyword {
        "ARG" => {
            let (name, value) = parse_arg(input)?;
            Instruction::Arg(name, value)
        }
        "ENV" => Instruction::Env(assignments(input)?),
        "LABEL" => Instruction::Label(assignments(input)?),
        "RUN" => {
            let (options, command) = flags(input)?;
            let mut network = None;
            let mut mounts = Vec::new();
            for (name, value) in options {
                match name {
                    "network" => network = Some(parse_network(value)?),
                    "mount" => mounts.push(parse_mount(value)?),
                    _ => return Err(invalid(format!("unsupported RUN option --{name}"))),
                }
            }
            if command.is_empty() || command.starts_with("<<") {
                return Err(invalid(
                    "RUN requires a command and does not support heredocs",
                ));
            }
            Instruction::Run(command_form(command)?, network, mounts)
        }
        "COPY" | "ADD" => {
            let (options, operands) = flags(input)?;
            let add = keyword == "ADD";
            let mut source = None;
            let mut chmod = None;
            let mut chown = None;
            for (name, value) in options {
                match name {
                    "from" if !add => {
                        source = Some(if let Ok(index) = value.parse::<usize>() {
                            if index >= current {
                                return Err(invalid(format!("invalid COPY stage index {index}")));
                            }
                            Source::Stage(index)
                        } else {
                            resolve_source(value, names, current)?
                        });
                    }
                    "chmod" => chmod = Some(value.to_owned()),
                    "chown" => chown = Some(value.to_owned()),
                    _ => return Err(invalid(format!("unsupported {keyword} option --{name}"))),
                }
            }
            let paths = list(operands)?;
            if paths.len() < 2 {
                return Err(invalid(format!(
                    "{keyword} requires source and destination paths"
                )));
            }
            if paths.iter().any(|path| path.starts_with("<<")) {
                return Err(invalid(format!("{keyword} heredocs are unsupported")));
            }
            Instruction::Copy {
                source,
                paths,
                chmod,
                chown,
                add,
            }
        }
        "CMD" => Instruction::Command(command_form(input)?),
        "ENTRYPOINT" => Instruction::Entrypoint(command_form(input)?),
        "SHELL" if input.starts_with('[') => {
            let shell = list(input)?;
            if shell.is_empty() || shell[0].is_empty() {
                return Err(invalid("SHELL requires a non-empty JSON array"));
            }
            Instruction::Shell(shell)
        }
        "WORKDIR" => Instruction::Workdir(input.to_owned()),
        "USER" => Instruction::User(input.to_owned()),
        "EXPOSE" => Instruction::Expose(words(input)?),
        "VOLUME" => Instruction::Volume(list(input)?),
        "STOPSIGNAL" => Instruction::StopSignal(input.to_owned()),
        "MAINTAINER" => Instruction::Maintainer(input.to_owned()),
        "HEALTHCHECK" => Instruction::HealthCheck(input.to_owned()),
        _ => {
            return Err(invalid(format!(
                "unsupported Dockerfile instruction {keyword}"
            )));
        }
    })
}

fn parse_mount(input: &str) -> io::Result<RunMount> {
    let mut options = BTreeMap::new();
    for option in input.split(',') {
        let (key, value) = option.split_once('=').unwrap_or((option, "true"));
        let key = match key {
            "target" | "dst" | "destination" => "target",
            "source" | "src" => "source",
            "ro" | "readonly" => "readonly",
            "rw" | "readwrite" => "readwrite",
            key => key,
        };
        if key.is_empty() || value.is_empty() || options.insert(key, value).is_some() {
            return Err(invalid("invalid or duplicate RUN mount option"));
        }
    }
    let target = options
        .remove("target")
        .ok_or_else(|| invalid("RUN mount requires a target"))?
        .to_owned();
    let mount = match options.remove("type").unwrap_or("bind") {
        "bind" => {
            if options
                .remove("readwrite")
                .is_some_and(|value| value != "false")
                || options
                    .remove("readonly")
                    .is_some_and(|value| value != "true")
            {
                return Err(invalid("RUN context bind mounts must be read-only"));
            }
            let source = options.remove("source").unwrap_or(".").to_owned();
            RunMount::Bind { target, source }
        }
        "tmpfs" => {
            let size = options.remove("size").map(str::to_owned);
            RunMount::Tmpfs { target, size }
        }
        "cache" => {
            let id = options.remove("id").map(str::to_owned);
            let locked = match options.remove("sharing").unwrap_or("shared") {
                "shared" => false,
                "locked" => true,
                kind => return Err(invalid(format!("unsupported RUN cache sharing {kind:?}"))),
            };
            RunMount::Cache { target, id, locked }
        }
        kind => return Err(invalid(format!("unsupported RUN mount type {kind:?}"))),
    };
    if let Some(name) = options.keys().next() {
        return Err(invalid(format!("unsupported RUN mount option {name:?}")));
    }
    Ok(mount)
}

pub(crate) fn flags(mut value: &str) -> io::Result<(Vec<(&str, &str)>, &str)> {
    let mut options = Vec::new();
    while let Some(flag) = value.strip_prefix("--") {
        let end = flag.find(char::is_whitespace).unwrap_or(flag.len());
        let option = &flag[..end];
        let (name, argument) = option.split_once('=').unwrap_or((option, ""));
        if name.is_empty()
            || (name != "mount" && options.iter().any(|(existing, _)| *existing == name))
        {
            return Err(invalid(format!("invalid or duplicate option --{name}")));
        }
        value = flag[end..].trim_start();
        options.push((name, argument));
    }
    Ok((options, value))
}

pub(crate) fn command_form(value: &str) -> io::Result<Command> {
    if value.starts_with('[') {
        Ok(Command::Exec(list(value)?))
    } else {
        Ok(Command::Shell(value.to_owned()))
    }
}

fn list(value: &str) -> io::Result<Vec<String>> {
    if value.starts_with('[') {
        serde_json::from_str(value).map_err(|error| invalid(format!("invalid JSON array: {error}")))
    } else {
        words(value)
    }
}

fn assignments(input: &str) -> io::Result<Vec<(String, String)>> {
    let tokens = words(input)?;
    if tokens.first().is_none_or(|token| !token.contains('=')) {
        let (_, rest) = input
            .split_once(char::is_whitespace)
            .ok_or_else(|| invalid("missing assignment value"))?;
        return Ok(vec![(tokens[0].clone(), words(rest)?.join(" "))]);
    }
    tokens
        .into_iter()
        .map(|token| {
            let (key, value) = token
                .split_once('=')
                .ok_or_else(|| invalid(format!("expected key=value, got {token:?}")))?;
            if key.is_empty() {
                return Err(invalid("assignment key is empty"));
            }
            Ok((key.to_owned(), value.to_owned()))
        })
        .collect()
}

fn parse_arg(value: &str) -> io::Result<(String, Option<String>)> {
    let (name, default) = value
        .split_once('=')
        .map_or((value, None), |(name, value)| (name, Some(value)));
    if !identifier(name) {
        return Err(invalid(format!("invalid ARG name {name:?}")));
    }
    Ok((
        name.to_owned(),
        default
            .map(|value| words(value).map(|words| words.join(" ")))
            .transpose()?,
    ))
}

fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub(crate) fn words(input: &str) -> io::Result<Vec<String>> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quote = None;
    let mut started = false;
    let mut characters = input.chars();
    while let Some(ch) = characters.next() {
        if Some(ch) == quote {
            quote = None;
        } else if quote.is_none() && matches!(ch, '\'' | '"') {
            quote = Some(ch);
        } else if ch == '\\' && quote != Some('\'') {
            let escaped = characters
                .next()
                .ok_or_else(|| invalid("trailing escape"))?;
            if matches!(escaped, '$' | '\\') {
                token.push('\\');
            }
            token.push(escaped);
        } else if ch.is_whitespace() && quote.is_none() {
            if started {
                tokens.push(std::mem::take(&mut token));
            }
            started = false;
            continue;
        } else {
            if ch == '$' && quote == Some('\'') {
                token.push('\\');
            }
            token.push(ch);
        }
        started = true;
    }
    if quote.is_some() {
        return Err(invalid("unterminated quote"));
    }
    if started {
        tokens.push(token);
    }
    Ok(tokens)
}

pub(crate) fn expand(input: &str, values: &BTreeMap<String, String>) -> String {
    expand_nested(input, values, 0)
}

fn expand_nested(input: &str, values: &BTreeMap<String, String>, level: u16) -> String {
    if level > 32 {
        return input.to_owned();
    }
    let mut result = String::new();
    let mut input = input;
    while let Some(index) = input.find(['$', '\\']) {
        result.push_str(&input[..index]);
        input = &input[index..];
        if let Some(rest) = input.strip_prefix("\\$") {
            result.push('$');
            input = rest;
        } else if let Some(rest) = input.strip_prefix("\\\\") {
            result.push('\\');
            input = rest;
        } else if let Some(rest) = input.strip_prefix("${") {
            let mut depth = 1;
            let end = rest.char_indices().find_map(|(index, ch)| {
                match ch {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                (depth == 0).then_some(index)
            });
            if let Some(end) = end {
                let expression = &rest[..end];
                let suffix = expression.find([':', '-', '+']).unwrap_or(expression.len());
                let (name, operation) = expression.split_at(suffix);
                let value = values.get(name);
                let active = if operation.starts_with(':') {
                    value.is_some_and(|value| !value.is_empty())
                } else {
                    value.is_some()
                };
                let operation = operation.strip_prefix(':').unwrap_or(operation);
                if let Some(substitute) = operation.strip_prefix('+') {
                    if active {
                        result.push_str(&expand_nested(substitute, values, level + 1));
                    }
                } else if let Some(substitute) = operation.strip_prefix('-').filter(|_| !active) {
                    result.push_str(&expand_nested(substitute, values, level + 1));
                } else {
                    result.push_str(value.map(String::as_str).unwrap_or_default());
                }
                input = &rest[end + 1..];
            } else {
                result.push('$');
                input = &input[1..];
            }
        } else {
            let marker = input.as_bytes()[0];
            let name = &input[1..];
            let end = name
                .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                .unwrap_or(name.len());
            if marker == b'$' && identifier(&name[..end]) {
                result.push_str(
                    values
                        .get(&name[..end])
                        .map(String::as_str)
                        .unwrap_or_default(),
                );
                input = &name[end..];
            } else {
                result.push(char::from(marker));
                input = name;
            }
        }
    }
    result.push_str(input);
    result
}

fn parse_network(network: &str) -> io::Result<Network> {
    match network {
        "" | "default" => Ok(Network::Default),
        "none" => Ok(Network::None),
        _ => Err(invalid(format!("unsupported build network {network:?}"))),
    }
}

fn check_platform(platform: &str) -> io::Result<()> {
    let native = architecture();
    if platform.is_empty()
        || platform == format!("linux/{native}")
        || (native == "arm64" && platform == "linux/arm64/v8")
    {
        Ok(())
    } else {
        Err(invalid(format!(
            "unsupported build platform {platform:?}; native platform is linux/{native}"
        )))
    }
}

fn platform_args() -> BTreeMap<String, String> {
    let architecture = architecture();
    let mut values = BTreeMap::new();
    for kind in ["BUILD", "TARGET"] {
        for (key, value) in [
            ("PLATFORM", format!("linux/{architecture}")),
            ("OS", "linux".to_owned()),
            ("ARCH", architecture.to_owned()),
            ("VARIANT", String::new()),
        ] {
            values.insert(format!("{kind}{key}"), value);
        }
    }
    values
}

pub(crate) fn architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        native => native,
    }
}
