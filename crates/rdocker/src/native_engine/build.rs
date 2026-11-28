use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hyper::Method;
use serde_json::{Map, Value, json};

use super::client::Client;

#[derive(Clone, Default)]
pub(super) struct Build {
    pub context: PathBuf,
    pub dockerfile: Option<PathBuf>,
    pub tag: String,
    pub args: BTreeMap<String, String>,
    pub target: Option<String>,
    pub network: Option<String>,
    pub platform: Option<String>,
    pub no_cache: bool,
}

impl Build {
    pub(super) fn from_compose(
        spec: &Map<String, Value>,
        tag: &str,
        platform: Option<&str>,
    ) -> Result<Self, String> {
        let mut build = Self {
            tag: tag.into(),
            platform: platform.map(str::to_owned),
            ..Self::default()
        };
        for (field, value) in spec {
            match field.as_str() {
                "context" => build.context = as_text(field, value)?.into(),
                "dockerfile" => build.dockerfile = Some(as_text(field, value)?.into()),
                "target" => build.target = Some(as_text(field, value)?.into()),
                "network" => build.network = Some(as_text(field, value)?.into()),
                "no_cache" => {
                    build.no_cache = value.as_bool().ok_or("build.no_cache must be a boolean")?
                }
                "args" => {
                    if let Some(args) = value.as_object() {
                        for (name, value) in args {
                            if let Some(value) = value.as_str() {
                                build.args.insert(name.clone(), value.into());
                            } else if value.is_null() {
                                resolve_arg(&mut build.args, name);
                            } else {
                                return Err(format!("build argument {name} must be a string"));
                            }
                        }
                    } else if let Some(args) = value.as_array() {
                        for arg in args {
                            resolve_arg(&mut build.args, as_text(field, arg)?);
                        }
                    } else {
                        return Err("build.args must be a mapping or list".into());
                    }
                }
                _ => return Err(format!("unsupported build option: {field}")),
            }
        }
        Ok(build)
    }

    pub(super) fn from_cli(input: &[&str]) -> Result<Self, String> {
        let mut build = Self::default();
        let mut arguments = input.iter().copied();
        while let Some(arg) = arguments.next() {
            let (flag, inline) = arg
                .split_once('=')
                .map_or((arg, None), |(flag, value)| (flag, Some(value)));
            let mut value = || {
                inline
                    .or_else(|| arguments.next())
                    .ok_or_else(|| format!("missing value for {flag}"))
            };
            match flag {
                "-t" | "--tag" => build.tag = value()?.into(),
                "-f" | "--file" => build.dockerfile = Some(PathBuf::from(value()?)),
                "--build-arg" => resolve_arg(&mut build.args, value()?),
                "--target" => build.target = Some(value()?.into()),
                "--network" => build.network = Some(value()?.into()),
                "--platform" => build.platform = Some(value()?.into()),
                "--no-cache" if inline.is_none() => build.no_cache = true,
                "--progress" if matches!(value()?, "plain" | "auto" | "quiet") => {}
                _ if !arg.starts_with('-') && build.context.as_os_str().is_empty() => {
                    build.context = arg.into()
                }
                _ => return Err(format!("unsupported build argument: {arg}")),
            }
        }
        if build.context.as_os_str().is_empty() || build.tag.is_empty() {
            return Err("usage: rdocker build -t IMAGE [-f DOCKERFILE] CONTEXT".into());
        }
        if let Some(file) = &mut build.dockerfile {
            *file = std::env::current_dir()
                .map_err(|error| error.to_string())?
                .join(&*file);
        }
        Ok(build)
    }

    pub(super) async fn execute(&self, engine: &Client) -> Result<String, String> {
        let context = self
            .context
            .canonicalize()
            .map_err(|error| format!("{}: {error}", self.context.display()))?;
        let dockerfile = context.join(
            self.dockerfile
                .as_deref()
                .unwrap_or_else(|| Path::new("Dockerfile")),
        );
        let request = json!({ "context": context, "dockerfile": dockerfile, "tag": self.tag,
            "args": self.args, "target": self.target, "network": self.network,
            "platform": self.platform, "no_cache": self.no_cache });
        let result = engine
            .json(Method::POST, &["build"], &[], Some(&request))
            .await?;
        result["image_id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "builder response is missing the image ID".into())
    }
}

fn resolve_arg(args: &mut BTreeMap<String, String>, argument: &str) {
    if let Some((name, value)) = argument.split_once('=') {
        args.insert(name.into(), value.into());
    } else if let Ok(value) = std::env::var(argument) {
        args.insert(argument.into(), value);
    }
}

fn as_text<'a>(field: &str, value: &'a Value) -> Result<&'a str, String> {
    value
        .as_str()
        .ok_or_else(|| format!("build.{field} must be a string"))
}
