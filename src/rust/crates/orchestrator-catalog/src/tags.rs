use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Error;

#[derive(Deserialize)]
struct TagInput {
    #[serde(alias = "Name")]
    name: String,
    #[serde(default, alias = "Value")]
    value: Option<String>,
    #[serde(default, rename = "type", alias = "Type")]
    kind: Option<TagKind>,
}

#[derive(Deserialize)]
enum TagKind {
    Label,
    KeyValue,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IndexedTag {
    display_name: String,
    display_value: String,
    normalized_name: String,
    normalized_value: String,
    kind: i32,
}

// Tag.Normalize in 23.4 trims, uses en-US lowercase, and collapses whitespace.
fn normalize(input: &str) -> String {
    input
        .split_whitespace()
        .map(|word| {
            word.chars()
                .flat_map(|c| if c == 'İ' { 'I' } else { c }.to_lowercase())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn index(tags: &[Value]) -> Result<Vec<IndexedTag>, Error> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for input in tags {
        let tag: TagInput = serde_json::from_value(input.clone())
            .map_err(|_| Error::Invalid("invalid resource tag name, value or type"))?;
        let value = tag.value.unwrap_or_default();
        let name_key = normalize(&tag.name);
        let value_key = normalize(&value);
        if name_key.is_empty()
            || [&tag.name, &value, &name_key, &value_key]
                .iter()
                .any(|s| s.encode_utf16().count() > 256)
        {
            return Err(Error::Invalid("invalid resource tag name or value"));
        }
        if seen.insert((name_key.clone(), value_key.clone())) {
            let kind = match tag.kind {
                Some(TagKind::Label) => 0,
                Some(TagKind::KeyValue) => 1,
                None => i32::from(!value_key.is_empty()),
            };
            result.push(IndexedTag {
                display_name: tag.name,
                display_value: value,
                normalized_name: name_key,
                normalized_value: value_key,
                kind,
            });
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn tag_keys_match_installed_tag_normalize() {
        for (raw, normalized) in [
            ("", ""),
            (" A  B ", "a b"),
            ("É É", "é é"),
            ("İ I", "i i"),
            ("ΟΣ ΟΣΑ", "οσ οσα"),
            ("a\u{85}b", "a b"),
            ("a\u{1f}b", "a\u{1f}b"),
        ] {
            assert_eq!(normalize(raw), normalized);
        }
    }
}
