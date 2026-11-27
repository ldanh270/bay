use saphyr::{LoadableYamlNode, Scalar, Yaml};
use serde_json::{Map, Number, Value};

use crate::interpolate::{Environment, interpolate};

pub(crate) fn parse(source: &str, environment: &Environment) -> Result<Map<String, Value>, String> {
    let documents = Yaml::load_from_str(source).map_err(|error| error.to_string())?;
    let [document] = documents.as_slice() else {
        return Err("expected one YAML document".into());
    };
    let Value::Object(document) = convert(document, environment, 0)? else {
        return Err("expected a mapping at the top level of the Compose file".into());
    };
    Ok(document)
}

fn convert(node: &Yaml<'_>, environment: &Environment, depth: usize) -> Result<Value, String> {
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
            .map(|item| convert(item, environment, depth + 1))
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
                let value = convert(value, environment, depth + 1)?;
                if mapping.insert(key.clone(), value).is_some() {
                    return Err(format!("duplicate Compose field {key:?}"));
                }
            }
            apply_yaml_merge(&mut mapping)?;
            Ok(Value::Object(mapping))
        }
        Yaml::Tagged(tag, _) => Err(format!(
            "YAML tag {}{} is not supported by native preview",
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
