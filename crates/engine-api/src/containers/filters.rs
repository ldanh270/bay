//! Docker container-list filters shared by standalone CLI and Compose clients.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct ListFilters {
    labels: Vec<LabelFilter>,
    statuses: Vec<String>,
}

struct LabelFilter {
    key: String,
    value: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FilterValues {
    List(Vec<String>),
    Legacy(BTreeMap<String, bool>),
}

impl ListFilters {
    pub(super) fn parse(query: &str) -> Result<Self, String> {
        let mut filters = Self::default();
        if query.is_empty() {
            return Ok(filters);
        }
        let decoded: BTreeMap<String, FilterValues> =
            serde_json::from_str(query).map_err(|_| "invalid container filters JSON".to_owned())?;
        for (key, values) in decoded {
            let values = match values {
                FilterValues::List(list) => list,
                FilterValues::Legacy(map) => map.into_keys().collect(),
            };
            match key.as_str() {
                "label" => {
                    for selector in values {
                        let (key, value) = match selector.split_once('=') {
                            Some((key, value)) => (key, Some(value.to_owned())),
                            None => (selector.as_str(), None),
                        };
                        if key.is_empty() {
                            return Err("container label filter requires a key".to_owned());
                        }
                        filters.labels.push(LabelFilter {
                            key: key.to_owned(),
                            value,
                        });
                    }
                }
                "status" => filters.statuses = values,
                _ => return Err(format!("unsupported container filter: {key}")),
            }
        }
        Ok(filters)
    }

    pub(super) fn includes_stopped(&self) -> bool {
        !self.statuses.is_empty()
    }

    /// Multiple label selectors are conjunctive, including project ownership.
    pub(super) fn matches(&self, labels: &Value, status: &str) -> bool {
        (self.statuses.is_empty() || self.statuses.iter().any(|value| value == status))
            && self.labels.iter().all(|selector| {
                labels
                    .get(&selector.key)
                    .and_then(Value::as_str)
                    .is_some_and(|value| {
                        selector
                            .value
                            .as_deref()
                            .is_none_or(|expected| expected == value)
                    })
            })
    }
}
