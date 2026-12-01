//! Preserve the source document while replacing only requested top-level fields.
//!
//! Follows day-kot's span-patching boundary. Parsing and patching never perform I/O
//! or read a clock. A patch is reparsed and compared with the intended field tree
//! before it can be returned. Layouts we cannot splice safely produce an error;
//! there is no fallback to full-document serialization.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::Marker;
use yaml_rust2::{YamlEmitter, YamlLoader};

pub use yaml_rust2::Yaml as Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Keep,
    Set(Value),
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FieldSpan {
    key: String,
    range: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    raw: String,
    yaml_range: Range<usize>,
    body_start: usize,
    fields: BTreeMap<String, Value>,
    spans: Vec<FieldSpan>,
    spliceable: bool,
    line_ending: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentError {
    MissingFrontmatter,
    InvalidYaml(String),
    MappingRequired,
    StringKeysRequired,
    UnsupportedLayout,
    DuplicateEdit(String),
    InvalidValue,
    PreservationFailed,
}

impl fmt::Display for DocumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingFrontmatter => f.write_str("Missing YAML frontmatter delimiters"),
            Self::InvalidYaml(detail) => write!(f, "Invalid YAML frontmatter: {detail}"),
            Self::MappingRequired => f.write_str("Frontmatter must be one mapping"),
            Self::StringKeysRequired => f.write_str("Top-level frontmatter keys must be strings"),
            Self::UnsupportedLayout => f.write_str("This YAML layout cannot be patched safely"),
            Self::DuplicateEdit(key) => write!(f, "Field is edited twice in one patch: {key}"),
            Self::InvalidValue => f.write_str("Patch contains an invalid YAML value"),
            Self::PreservationFailed => {
                f.write_str("Patch changed data outside the requested fields")
            }
        }
    }
}

impl std::error::Error for DocumentError {}

impl Document {
    pub fn parse(raw: impl Into<String>) -> Result<Self, DocumentError> {
        let raw = raw.into();
        let beginning = raw.strip_prefix('\u{feff}').map_or(0, |_| 3);
        let mut lines = raw[beginning..].split_inclusive('\n');
        let opening = lines.next().ok_or(DocumentError::MissingFrontmatter)?;
        if opening.trim_end_matches(['\r', '\n']) != "---" || !opening.ends_with('\n') {
            return Err(DocumentError::MissingFrontmatter);
        }
        let yaml_start = beginning + opening.len();
        let mut position = yaml_start;
        let mut closing = None;
        for line in lines {
            if line.trim_end_matches(['\r', '\n', ' ', '\t']) == "---" {
                closing = Some((position, position + line.len()));
                break;
            }
            position += line.len();
        }
        let (yaml_end, body_start) = closing.ok_or(DocumentError::MissingFrontmatter)?;
        let source = &raw[yaml_start..yaml_end];
        let mut roots = YamlLoader::load_from_str(source)
            .map_err(|error| DocumentError::InvalidYaml(error.to_string()))?;
        let empty = source.lines().all(|line| {
            let line = line.trim();
            line.is_empty() || line.starts_with('#')
        });
        let root = if empty {
            Value::Hash(Default::default())
        } else if roots.len() == 1 {
            roots.remove(0)
        } else {
            return Err(DocumentError::MappingRequired);
        };
        let Value::Hash(mapping) = root else {
            return Err(DocumentError::MappingRequired);
        };
        let mut fields = BTreeMap::new();
        for (key, value) in mapping {
            let Value::String(key) = key else {
                return Err(DocumentError::StringKeysRequired);
            };
            if !valid_value(&value) {
                return Err(DocumentError::InvalidValue);
            }
            fields.insert(key, value);
        }
        let (spans, spliceable) = field_spans(source, &fields, empty)?;
        let line_ending = if opening.ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        Ok(Self {
            raw,
            yaml_range: yaml_start..yaml_end,
            body_start,
            fields,
            spans,
            spliceable,
            line_ending,
        })
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub fn body(&self) -> &str {
        &self.raw[self.body_start..]
    }

    pub fn fields(&self) -> &BTreeMap<String, Value> {
        &self.fields
    }

    pub fn value(&self, key: &str) -> Option<&Value> {
        self.fields.get(key)
    }

    /// Empty optional values remove their key. Keep and semantically identical
    /// edits preserve the original bytes. Body replacement is exact and separate.
    pub fn patch(&self, edits: &[(&str, Edit)], body: Option<&str>) -> Result<Self, DocumentError> {
        let mut expected = self.fields.clone();
        let mut changed = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for (key, edit) in edits {
            if !seen.insert(*key) {
                return Err(DocumentError::DuplicateEdit((*key).into()));
            }
            let edit = match edit {
                Edit::Set(value) if is_empty(value) => Edit::Remove,
                edit => edit.clone(),
            };
            match edit {
                Edit::Keep => {}
                Edit::Remove if expected.remove(*key).is_some() => {
                    changed.insert(*key, None);
                }
                Edit::Remove => {}
                Edit::Set(value) => {
                    if !valid_value(&value) {
                        return Err(DocumentError::InvalidValue);
                    }
                    if expected.get(*key) != Some(&value) {
                        expected.insert((*key).into(), value.clone());
                        changed.insert(*key, Some(value));
                    }
                }
            }
        }
        if changed.is_empty() && body.is_none_or(|body| body == self.body()) {
            return Ok(self.clone());
        }
        let mut yaml = self.raw[self.yaml_range.clone()].to_string();
        if !changed.is_empty() {
            if !self.spliceable {
                return Err(DocumentError::UnsupportedLayout);
            }
            for span in self.spans.iter().rev() {
                if let Some(value) = changed.remove(span.key.as_str()) {
                    let replacement = match value {
                        Some(value) => render_field(&span.key, &value, self.line_ending)?,
                        None => String::new(),
                    };
                    yaml.replace_range(span.range.clone(), &replacement);
                }
            }
            // Append new fields in the caller's order, not map order.
            for (key, _) in edits {
                if let Some(Some(value)) = changed.remove(key) {
                    if !yaml.is_empty() && !yaml.ends_with('\n') {
                        yaml.push_str(self.line_ending);
                    }
                    yaml.push_str(&render_field(key, &value, self.line_ending)?);
                }
            }
        }
        let mut raw = String::with_capacity(self.raw.len() + yaml.len());
        raw.push_str(&self.raw[..self.yaml_range.start]);
        raw.push_str(&yaml);
        raw.push_str(&self.raw[self.yaml_range.end..self.body_start]);
        raw.push_str(body.unwrap_or_else(|| self.body()));
        let updated = Self::parse(raw)?;
        if updated.fields != expected || updated.body() != body.unwrap_or_else(|| self.body()) {
            return Err(DocumentError::PreservationFailed);
        }
        Ok(updated)
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(value) => value.is_empty(),
        Value::Array(value) => value.is_empty(),
        Value::Hash(value) => value.is_empty(),
        _ => false,
    }
}

fn valid_value(value: &Value) -> bool {
    match value {
        Value::BadValue | Value::Alias(_) => false,
        Value::Array(values) => values.iter().all(valid_value),
        Value::Hash(values) => values
            .iter()
            .all(|(key, value)| valid_value(key) && valid_value(value)),
        _ => true,
    }
}

fn render_field(key: &str, value: &Value, ending: &str) -> Result<String, DocumentError> {
    let mut mapping = yaml_rust2::yaml::Hash::new();
    mapping.insert(Value::String(key.into()), value.clone());
    let mut output = String::new();
    YamlEmitter::new(&mut output)
        .dump(&Value::Hash(mapping))
        .map_err(|_| DocumentError::InvalidValue)?;
    let rendered = output
        .strip_prefix("---\n")
        .ok_or(DocumentError::InvalidValue)?;
    Ok(format!("{}{ending}", rendered.replace('\n', ending)))
}

#[derive(Default)]
struct KeyEvents {
    depth: usize,
    expecting_key: bool,
    keys: Vec<(String, usize)>,
    unsupported: bool,
}

impl MarkedEventReceiver for KeyEvents {
    fn on_event(&mut self, event: Event, marker: Marker) {
        match event {
            Event::MappingStart(..) | Event::SequenceStart(..) => {
                if self.depth == 0 {
                    self.expecting_key = true;
                } else if self.depth == 1 && self.expecting_key {
                    self.unsupported = true;
                }
                self.depth += 1;
            }
            Event::MappingEnd | Event::SequenceEnd => {
                self.depth = self.depth.saturating_sub(1);
                if self.depth == 1 {
                    self.expecting_key = true;
                }
            }
            Event::Scalar(key, ..) if self.depth == 1 => {
                if self.expecting_key {
                    self.keys.push((key, marker.index()));
                }
                self.expecting_key = !self.expecting_key;
            }
            Event::Alias(..) if self.depth == 1 => {
                if self.expecting_key {
                    self.unsupported = true;
                }
                self.expecting_key = !self.expecting_key;
            }
            _ => {}
        }
    }
}

fn field_spans(
    source: &str,
    fields: &BTreeMap<String, Value>,
    empty: bool,
) -> Result<(Vec<FieldSpan>, bool), DocumentError> {
    if empty {
        return Ok((Vec::new(), true));
    }
    let mut events = KeyEvents::default();
    Parser::new(source.chars())
        .load(&mut events, true)
        .map_err(|error| DocumentError::InvalidYaml(error.to_string()))?;
    // yaml-rust2 0.8's marker implementation counts Unicode characters despite
    // its index() method's byte wording. Convert before slicing UTF-8 source.
    let offsets: Vec<_> = source
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([source.len()])
        .collect();
    let mut starts = Vec::new();
    for (key, character) in events.keys {
        let byte = *offsets
            .get(character)
            .ok_or(DocumentError::UnsupportedLayout)?;
        let line = source[..byte]
            .rfind('\n')
            .map_or(0, |position| position + 1);
        // Whole-entry splicing requires block mapping keys starting at column 0.
        if byte != line || !fields.contains_key(&key) {
            events.unsupported = true;
        }
        starts.push((key, line));
    }
    if starts.len() != fields.len() || starts.is_empty() {
        events.unsupported = true;
    }
    let mut spans = Vec::new();
    for (index, (key, start)) in starts.iter().enumerate() {
        let mut end = starts
            .get(index + 1)
            .map_or(source.len(), |(_, start)| *start);
        // Root comments/blank lines between fields do not belong to the edited
        // field. Indented '# ...' inside a block scalar is actual value content.
        loop {
            let text = &source[*start..end];
            let without_newline = text.strip_suffix('\n').unwrap_or(text);
            let line_start = without_newline
                .rfind('\n')
                .map_or(*start, |offset| *start + offset + 1);
            let line = &source[line_start..end];
            if line_start <= *start || !(line.trim().is_empty() || line.starts_with('#')) {
                break;
            }
            end = line_start;
        }
        spans.push(FieldSpan {
            key: key.clone(),
            range: *start..end,
        });
    }
    Ok((spans, !events.unsupported))
}
