//! Descriptive metadata validation (`title`, `notes`, `tags`) and read-only
//! Markdown YAML frontmatter extraction.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::registry::RpinError;

/// Validate and trim a single-line asset display title.
///
/// # Errors
///
/// Returns `InvalidReference` if the title is empty after trimming or contains
/// newline characters.
pub fn validate_title(raw: &str) -> Result<String, RpinError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RpinError::invalid("title must not be empty"));
    }
    if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.chars().any(char::is_control) {
        return Err(RpinError::invalid(
            "title must be a single line without control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

/// Validate and trim asset provenance/context notes.
///
/// # Errors
///
/// Returns `InvalidReference` if the notes string is empty after trimming.
pub fn validate_notes(raw: &str) -> Result<String, RpinError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RpinError::invalid("notes must not be empty"));
    }
    Ok(trimmed.to_owned())
}

/// Validate and normalize a single tag token to lowercase ASCII (`a-z`, `0-9`,
/// `-`, `_`, `.`, `/`).
///
/// # Errors
///
/// Returns `InvalidReference` if the tag is empty, longer than 64 characters,
/// starts/ends with punctuation, or contains unsupported characters.
pub fn parse_tag(raw: &str) -> Result<String, RpinError> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized.len() > 64 {
        return Err(RpinError::invalid(
            "tag must be 1..=64 characters after trimming",
        ));
    }
    let bytes = normalized.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() || !bytes[bytes.len() - 1].is_ascii_alphanumeric() {
        return Err(RpinError::invalid(format!(
            "tag '{raw}' must start and end with an ASCII letter or digit"
        )));
    }
    if normalized.contains("..") || normalized.contains("//") {
        return Err(RpinError::invalid(format!(
            "tag '{raw}' must not contain '..' or '//'"
        )));
    }
    if !bytes.iter().all(|b| {
        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.' | b'/')
    }) {
        return Err(RpinError::invalid(format!(
            "tag '{raw}' contains unsupported characters (allowed: a-z, 0-9, -, _, ., /)"
        )));
    }
    Ok(normalized)
}

/// Parse a tag argument that may contain a single tag or a comma/semicolon-separated
/// list of tags (e.g. `okuma` or `plc;okuma,atc`).
///
/// # Errors
///
/// Returns `InvalidReference` if no tags are present or any tag is invalid.
pub fn parse_tag_list(raw: &str) -> Result<Vec<String>, RpinError> {
    let parts: Vec<&str> = raw
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(RpinError::invalid("tag value must not be empty"));
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let tag = parse_tag(part)?;
        if !out.contains(&tag) {
            out.push(tag);
        }
    }
    Ok(out)
}

pub(crate) fn normalize_tags(raw_tags: &[String]) -> Result<Vec<String>, RpinError> {
    let mut set = BTreeSet::new();
    for raw in raw_tags {
        for tag in parse_tag_list(raw)? {
            set.insert(tag);
        }
    }
    Ok(set.into_iter().collect())
}

pub(crate) fn merge_tag_lists(a: &[String], b: &[String], c: &[String]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for item in a.iter().chain(b.iter()).chain(c.iter()) {
        set.insert(item.clone());
    }
    set.into_iter().collect()
}

/// Read-only extraction of `title` and `tags` from Markdown YAML frontmatter
/// (`---\ntitle: ...\ntags: [a, b]\n---`) at the top of `.md` / `.markdown` files.
#[must_use]
pub fn extract_markdown_frontmatter(path: &Path) -> (Option<String>, Vec<String>) {
    let is_md = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown"));
    if !is_md {
        return (None, Vec::new());
    }
    let Ok(file) = File::open(path) else {
        return (None, Vec::new());
    };
    let mut buf = Vec::with_capacity(4096);
    if file.take(4096).read_to_end(&mut buf).is_err() {
        return (None, Vec::new());
    }
    // Decode the longest valid UTF-8 prefix so a 4 KB window that ends in the
    // middle of a multi-byte character still yields the frontmatter above it.
    let text = match std::str::from_utf8(&buf) {
        Ok(text) => text,
        Err(partial) => std::str::from_utf8(&buf[..partial.valid_up_to()]).unwrap_or(""),
    };
    parse_yaml_frontmatter_block(text)
}

fn parse_yaml_frontmatter_block(text: &str) -> (Option<String>, Vec<String>) {
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = stripped.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, Vec::new());
    }
    let mut title: Option<String> = None;
    let mut tags = BTreeSet::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed == "..." {
            return (title, tags.into_iter().collect());
        }
        if let Some(rest) = trimmed.strip_prefix("title:") {
            let unquoted = rest.trim().trim_matches(['"', '\'']);
            if let Ok(valid) = validate_title(unquoted) {
                title = Some(valid);
            }
        } else if let Some(rest) = trimmed.strip_prefix("tags:") {
            let bracket_trimmed = rest.trim().trim_start_matches('[').trim_end_matches(']');
            for token in bracket_trimmed.split([',', ';']) {
                let candidate = token.trim().trim_matches(['"', '\'']);
                if let Ok(valid_tag) = parse_tag(candidate) {
                    tags.insert(valid_tag);
                }
            }
        }
    }
    (None, Vec::new())
}
