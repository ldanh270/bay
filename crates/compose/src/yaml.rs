use saphyr::{LoadableYamlNode, Scalar, Yaml};
use serde_json::{Map, Number, Value};

use crate::interpolate::Environment;

pub(crate) type Interpolator = fn(&str, &Environment) -> Result<String, String>;

pub(crate) struct Document {
    pub fields: Map<String, Value>,
    pub replace: Vec<Vec<String>>,
}

pub(crate) fn parse(
    source: &str,
    environment: &Environment,
    interpolate: Interpolator,
) -> Result<Document, String> {
    let mut documents = Yaml::load_from_str(source).map_err(|error| error.to_string())?;
    let [document] = documents.as_mut_slice() else {
        return Err("expected one YAML document".into());
    };
    let mut replace = Vec::new();
    strip_merge_tags(document, &mut Vec::new(), &mut replace)?;
    let Value::Object(fields) = convert(document, environment, interpolate, 0)? else {
        return Err("expected a mapping at the top level of the Compose file".into());
    };
    Ok(Document { fields, replace })
}

fn strip_merge_tags<'a>(
    node: &mut Yaml<'a>,
    path: &mut Vec<String>,
    replace: &mut Vec<Vec<String>>,
) -> Result<(), String> {
    let Yaml::Mapping(fields) = node else {
        return Ok(());
    };
    if path.len() >= 128 {
        return Err("Compose YAML is nested too deeply".into());
    }
    let mut reset = Vec::new();
    for (key, value) in fields.iter_mut() {
        let Some(field) = key.as_str() else { continue };
        path.push(field.into());
        if let Yaml::Tagged(tag, inner) = value {
            match (tag.handle.as_str(), tag.suffix.as_str()) {
                ("!", "reset") => {
                    reset.push(key.clone());
                    replace.push(path.clone());
                    path.pop();
                    continue;
                }
                ("!", "override") => {
                    replace.push(path.clone());
                    *value = std::mem::replace(inner.as_mut(), Yaml::Value(Scalar::Null));
                }
                _ => {}
            }
        }
        strip_merge_tags(value, path, replace)?;
        path.pop();
    }
    for key in reset {
        fields.remove(&key);
    }
    Ok(())
}

fn convert(
    node: &Yaml<'_>,
    environment: &Environment,
    interpolate: Interpolator,
    depth: usize,
) -> Result<Value, String> {
    if depth > 128 {
        return Err("Compose YAML is nested too deeply".into());
    }
    match node {
        Yaml::Value(Scalar::Null) => Ok(Value::Null),
        Yaml::Value(Scalar::Boolean(value)) => Ok(Value::Bool(*value)),
        Yaml::Value(Scalar::Integer(value)) => Ok(Value::from(*value)),
        Yaml::Value(Scalar::FloatingPoint(value)) => Number::from_f64(value.0)
            .map(Value::Number)
            .ok_or_else(|| "expected a finite number in the Compose file".into()),
        Yaml::Value(Scalar::String(value)) => interpolate(value, environment).map(Value::String),
        Yaml::Sequence(items) => items
            .iter()
            .map(|item| convert(item, environment, interpolate, depth + 1))
            .collect(),
        Yaml::Mapping(fields) => {
            let mut mapping = Map::new();
            for (key, value) in fields {
                let key = match key {
                    Yaml::Value(Scalar::String(key)) => key.to_string(),
                    Yaml::Value(Scalar::Boolean(key)) => key.to_string(),
                    Yaml::Value(Scalar::Integer(key)) => key.to_string(),
                    _ => return Err("Compose field names must be scalar strings".into()),
                };
                let value = convert(value, environment, interpolate, depth + 1)?;
                if mapping.insert(key.clone(), value).is_some() {
                    return Err(format!("duplicate Compose field {key:?}"));
                }
            }
            apply_yaml_merge(&mut mapping)?;
            Ok(Value::Object(mapping))
        }
        Yaml::Tagged(tag, _) => Err(format!(
            "YAML tag {}{} is not supported by rdocker compose",
            tag.handle, tag.suffix
        )),
        _ => Err("invalid YAML value in the Compose file".into()),
    }
}

fn apply_yaml_merge(mapping: &mut Map<String, Value>) -> Result<(), String> {
    let Some(inherited) = mapping.remove("<<") else {
        return Ok(());
    };
    let parents = match inherited {
        Value::Array(parents) => parents,
        parent => vec![parent],
    };
    for parent in parents {
        let Value::Object(parent) = parent else {
            return Err("invalid YAML merge key".into());
        };
        for (key, value) in parent {
            mapping.entry(key).or_insert(value);
        }
    }
    Ok(())
}
