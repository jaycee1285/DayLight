//! Shared typed reads; neither queries nor commands normalize the stored source.
use crate::document::{Document, Value};
use crate::habits::parse_day;
use chrono::NaiveDate;
use std::collections::BTreeMap;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FieldError(pub &'static str);

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid document field: {}", self.0)
    }
}

pub(crate) fn text<'a>(
    document: &'a Document,
    key: &'static str,
) -> Result<Option<&'a str>, FieldError> {
    match document.value(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        _ => Err(FieldError(key)),
    }
}

pub(crate) fn sequence(document: &Document, key: &'static str) -> Result<Vec<Value>, FieldError> {
    match document.value(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(values)) => Ok(values.clone()),
        _ => Err(FieldError(key)),
    }
}

pub(crate) fn strings(document: &Document, key: &'static str) -> Result<Vec<String>, FieldError> {
    sequence(document, key)?
        .into_iter()
        .map(|value| match value {
            Value::String(value) => Ok(value),
            _ => Err(FieldError(key)),
        })
        .collect()
}

/// Matches frontmatter.ts's legacy project → projects read fallback. An existing
/// plural list, including an empty one, takes precedence over the singular key.
pub(crate) fn projects(document: &Document) -> Result<Vec<String>, FieldError> {
    match document.value("projects") {
        Some(Value::Array(_)) => strings(document, "projects"),
        None | Some(Value::Null) => Ok(text(document, "project")?
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| vec![value.to_owned()])
            .unwrap_or_default()),
        _ => Err(FieldError("projects")),
    }
}

pub(crate) fn dates(document: &Document, key: &'static str) -> Result<Vec<NaiveDate>, FieldError> {
    strings(document, key)?
        .iter()
        .map(|value| parse_day(value).map_err(|_| FieldError(key)))
        .collect()
}

pub(crate) fn date(
    document: &Document,
    key: &'static str,
) -> Result<Option<NaiveDate>, FieldError> {
    text(document, key)?
        .filter(|value| !value.is_empty())
        .map(|value| parse_day(value).map_err(|_| FieldError(key)))
        .transpose()
}

pub(crate) fn date_map(
    document: &Document,
    key: &'static str,
) -> Result<BTreeMap<NaiveDate, NaiveDate>, FieldError> {
    let mapping = match document.value(key) {
        None | Some(Value::Null) => return Ok(BTreeMap::new()),
        Some(Value::Hash(values)) => values,
        _ => return Err(FieldError(key)),
    };
    mapping
        .iter()
        .map(|(from, to)| {
            let (Value::String(from), Value::String(to)) = (from, to) else {
                return Err(FieldError(key));
            };
            Ok((
                parse_day(from).map_err(|_| FieldError(key))?,
                parse_day(to).map_err(|_| FieldError(key))?,
            ))
        })
        .collect()
}

pub(crate) fn number(value: &Value, key: &'static str) -> Result<f64, FieldError> {
    let value = match value {
        Value::Integer(value) => *value as f64,
        Value::Real(value) => value.parse().map_err(|_| FieldError(key))?,
        _ => return Err(FieldError(key)),
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err(FieldError(key))
    }
}
