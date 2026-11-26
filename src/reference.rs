//! Parse portable `rpin:` references without accessing the filesystem.
//!
//! Wire format is documented in `docs/contracts/reference-syntax.md`.
//! This module performs no filesystem or network I/O.

use std::fmt;

use serde::{Deserialize, Serialize};

const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub asset: String,
    pub revision: Option<String>,
    pub members: Vec<String>,
    pub fragment: Option<Fragment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Fragment {
    PdfPage {
        page: u32,
    },
    PdfAnnotation {
        page: u32,
        fingerprint: String,
    },
    Lines {
        start: u32,
        end: u32,
    },
    Time {
        start_ms: u64,
        end_ms: Option<u64>,
    },
    ImageRegion {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Usage,
    InvalidReference,
    UnsupportedFragment,
    UnknownAsset,
    UnmappedRoot,
    MissingFile,
    AmbiguousRelocation,
    AmbiguousAsset,
    HandlerUnavailable,
    PolicyDenied,
    StorageError,
}

impl ErrorKind {
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Usage => 2,
            Self::InvalidReference => 10,
            Self::UnsupportedFragment => 11,
            Self::UnknownAsset => 20,
            Self::UnmappedRoot => 21,
            Self::MissingFile => 22,
            Self::AmbiguousRelocation => 23,
            Self::AmbiguousAsset => 24,
            Self::HandlerUnavailable => 30,
            Self::PolicyDenied => 31,
            Self::StorageError => 40,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Usage => "usage_error",
            Self::InvalidReference => "invalid_reference",
            Self::UnsupportedFragment => "unsupported_fragment",
            Self::UnknownAsset => "unknown_asset",
            Self::UnmappedRoot => "unmapped_root",
            Self::MissingFile => "missing_file",
            Self::AmbiguousRelocation => "ambiguous_relocation",
            Self::AmbiguousAsset => "ambiguous_asset",
            Self::HandlerUnavailable => "handler_unavailable",
            Self::PolicyDenied => "policy_denied",
            Self::StorageError => "storage_error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    pub detail: &'static str,
}

impl ParseError {
    #[must_use]
    pub const fn invalid(detail: &'static str) -> Self {
        Self {
            kind: ErrorKind::InvalidReference,
            detail,
        }
    }

    #[must_use]
    pub const fn unsupported() -> Self {
        Self {
            kind: ErrorKind::UnsupportedFragment,
            detail: "unknown fragment selector",
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind.name(), self.detail)
    }
}

impl std::error::Error for ParseError {}

/// Parse a standalone `rpin:` URI.
///
/// Canonical `rpin:` URIs are opaque (`rpin:<asset>...`). Because note
/// applications such as Logseq rewrite custom schemes to `rpin://<asset>...`
/// and Windows `ShellExecute` canonicalizes an empty authority path by
/// inserting a single `/`, the parser accepts `rpin://` on input and strips a
/// single empty root slash immediately after `<asset>[@<revision>]`. Output
/// formatting always emits the canonical opaque `rpin:` form.
///
/// # Errors
///
/// Returns a typed error for invalid or unsupported URI syntax.
pub fn parse(raw: &str) -> Result<Reference, ParseError> {
    let (body, authority_form) = if let Some(rest) = raw.strip_prefix("rpin://") {
        (rest, true)
    } else if let Some(rest) = raw.strip_prefix("rpin:") {
        (rest, false)
    } else {
        return Err(ParseError::invalid("expected rpin: scheme"));
    };
    if body.is_empty() || raw.len() > 4096 {
        return Err(ParseError::invalid("empty or excessively long reference"));
    }

    let (head, fragment_raw) = match body.split_once('#') {
        Some((left, right)) if !right.is_empty() && !right.contains('#') => (left, Some(right)),
        Some(_) => return Err(ParseError::invalid("empty or repeated fragment separator")),
        None => (body, None),
    };

    let mut parts = head.split('/');
    let name_and_revision = parts.next().unwrap_or_default();
    let (asset, revision) = match name_and_revision.split_once('@') {
        Some((name, revision)) => (name, Some(parse_revision(revision)?)),
        None => (name_and_revision, None),
    };
    let asset = parse_asset(asset)?;

    let remaining: Vec<&str> = parts.collect();
    let mut members = Vec::new();
    if !(authority_form && remaining.as_slice() == [""]) {
        for part in remaining {
            members.push(decode_member(part)?);
        }
    }

    let fragment = fragment_raw.map(parse_fragment).transpose()?;
    Ok(Reference {
        asset,
        revision,
        members,
        fragment,
    })
}

/// Validate a lowercase ASCII identifier used as an alias or storage root name.
///
/// # Errors
///
/// Returns `InvalidReference` when the name is not `[a-z][a-z0-9_-]{0,63}`.
pub fn parse_alias(raw: &str) -> Result<String, ParseError> {
    let bytes = raw.as_bytes();
    if bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes.len() <= 64
        && bytes[1..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-' || *c == b'_')
    {
        Ok(raw.to_owned())
    } else {
        Err(ParseError::invalid("invalid alias or root name"))
    }
}

/// Parse an asset alias or 26-character Crockford Base32 ID, optionally
/// prefixed with `rpin:`.
///
/// # Errors
///
/// Returns `InvalidReference` if the input is not a bare asset alias or ID.
pub fn parse_asset_ident(raw: &str) -> Result<String, ParseError> {
    let stripped = raw.strip_prefix("rpin:").unwrap_or(raw);
    parse_asset(stripped)
}

/// Returns `true` when a canonical asset identifier is a 26-character
/// Crockford Base32 asset ID rather than a human-readable alias.
#[must_use]
pub fn is_asset_id(asset: &str) -> bool {
    asset.as_bytes().first().is_some_and(u8::is_ascii_digit)
}

/// Encode 128 random bits into a 26-character uppercase Crockford Base32 ID.
#[must_use]
pub fn encode_asset_id(bytes: [u8; 16]) -> String {
    let value = u128::from_be_bytes(bytes);
    let mut out = String::with_capacity(26);
    let first = ((value >> 125) & 0x07) as usize;
    out.push(char::from(CROCKFORD_ALPHABET[first]));
    for index in 0..25 {
        let shift = 120 - (index * 5);
        let symbol = ((value >> shift) & 0x1F) as usize;
        out.push(char::from(CROCKFORD_ALPHABET[symbol]));
    }
    out
}

/// Generate a fresh 128-bit random asset ID.
///
/// # Errors
///
/// Returns an error if the OS random number generator fails.
pub fn generate_asset_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("failed to generate random asset ID: {e}"))?;
    Ok(encode_asset_id(bytes))
}

/// Parse and normalize an asset identifier (either a lowercase alias or a
/// 26-character Crockford Base32 ID).
///
/// # Errors
///
/// Returns [`ParseError`] if `raw` is neither a valid alias nor a valid
/// 26-character Crockford Base32 ID.
pub fn parse_asset(raw: &str) -> Result<String, ParseError> {
    if let Ok(alias) = parse_alias(raw) {
        return Ok(alias);
    }

    let bytes = raw.as_bytes();
    // 128 random bits fit in 26 Crockford Base32 symbols; the first symbol
    // can only be 0..7 because the encoding has two unused high bits.
    if bytes.len() == 26 && matches!(bytes[0], b'0'..=b'7') {
        let uppercase = raw.to_ascii_uppercase();
        if uppercase.bytes().all(|c| CROCKFORD_ALPHABET.contains(&c)) {
            return Ok(uppercase);
        }
    }
    Err(ParseError::invalid("invalid asset alias or ID"))
}

fn parse_revision(raw: &str) -> Result<String, ParseError> {
    if (7..=64).contains(&raw.len()) && raw.bytes().all(|c| c.is_ascii_hexdigit()) {
        Ok(raw.to_ascii_lowercase())
    } else {
        Err(ParseError::invalid(
            "revision must be 7..64 hexadecimal digits",
        ))
    }
}

fn is_raw_member_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~')
}

fn decode_member(raw: &str) -> Result<String, ParseError> {
    if raw.is_empty() {
        return Err(ParseError::invalid("empty member segment"));
    }
    let input = raw.as_bytes();
    let mut bytes = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'%' => {
                let hex = input
                    .get(index + 1..index + 3)
                    .ok_or(ParseError::invalid("incomplete percent encoding"))?;
                let encoded = std::str::from_utf8(hex)
                    .map_err(|_| ParseError::invalid("invalid percent encoding"))?;
                let decoded = u8::from_str_radix(encoded, 16)
                    .map_err(|_| ParseError::invalid("invalid percent encoding"))?;
                bytes.push(decoded);
                index += 3;
            }
            value if is_raw_member_byte(value) => {
                bytes.push(value);
                index += 1;
            }
            _ => return Err(ParseError::invalid("member contains unencoded character")),
        }
    }
    let member =
        String::from_utf8(bytes).map_err(|_| ParseError::invalid("member is not valid UTF-8"))?;
    validate_member(&member)?;
    Ok(member)
}

/// Validate a decoded portable filename segment.
///
/// # Errors
///
/// Returns `InvalidReference` if the segment is not a portable filename on
/// both Windows and Linux.
pub fn validate_member(name: &str) -> Result<(), ParseError> {
    if name.is_empty()
        || name.len() > 255
        || name == "."
        || name == ".."
        || (name.ends_with('.') || name.ends_with(' '))
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
    {
        return Err(ParseError::invalid("member is not a portable filename"));
    }

    // Windows reserves device basenames even with extensions or superscript
    // digits 1, 2, and 3 (U+00B9, U+00B2, U+00B3).
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || upper
            .strip_prefix("COM")
            .or_else(|| upper.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(suffix.as_bytes(), [b'0'..=b'9']) || matches!(suffix, "¹" | "²" | "³")
            });
    if device {
        return Err(ParseError::invalid("reserved Windows device name"));
    }
    Ok(())
}

fn positive(raw: &str) -> Result<u32, ParseError> {
    let value = digits(raw)?;
    if value == 0 {
        return Err(ParseError::invalid("expected positive integer"));
    }
    Ok(value)
}

fn digits(raw: &str) -> Result<u32, ParseError> {
    if raw.is_empty() || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return Err(ParseError::invalid("expected unsigned integer"));
    }
    raw.parse()
        .map_err(|_| ParseError::invalid("integer out of range"))
}

fn parse_npt_seconds(whole: &str) -> Result<u64, ParseError> {
    let parts: Vec<&str> = whole.split(':').collect();
    match parts.as_slice() {
        [sec] => {
            if sec.is_empty() || !sec.bytes().all(|c| c.is_ascii_digit()) {
                return Err(ParseError::invalid("invalid timestamp"));
            }
            sec.parse()
                .map_err(|_| ParseError::invalid("timestamp out of range"))
        }
        [mm, ss] => {
            let mins = parse_sexagesimal_pair(mm)?;
            let secs = parse_sexagesimal_pair(ss)?;
            Ok(mins * 60 + secs)
        }
        [hh, mm, ss] => {
            if hh.is_empty() || !hh.bytes().all(|c| c.is_ascii_digit()) {
                return Err(ParseError::invalid("invalid timestamp"));
            }
            let hours: u64 = hh
                .parse()
                .map_err(|_| ParseError::invalid("timestamp out of range"))?;
            let mins = parse_sexagesimal_pair(mm)?;
            let secs = parse_sexagesimal_pair(ss)?;
            hours
                .checked_mul(3600)
                .and_then(|h| h.checked_add(mins * 60 + secs))
                .ok_or(ParseError::invalid("timestamp out of range"))
        }
        _ => Err(ParseError::invalid("invalid timestamp")),
    }
}

fn parse_sexagesimal_pair(raw: &str) -> Result<u64, ParseError> {
    if raw.len() != 2 || !raw.bytes().all(|c| c.is_ascii_digit()) {
        return Err(ParseError::invalid("invalid timestamp"));
    }
    let value: u64 = raw
        .parse()
        .map_err(|_| ParseError::invalid("invalid timestamp"))?;
    if value >= 60 {
        return Err(ParseError::invalid(
            "minutes and seconds in NPT timestamp must be < 60",
        ));
    }
    Ok(value)
}

fn milliseconds(raw: &str) -> Result<u64, ParseError> {
    let (whole, fraction) = raw
        .split_once('.')
        .map_or((raw, None), |(a, b)| (a, Some(b)));
    let seconds = parse_npt_seconds(whole)?;
    let base = seconds
        .checked_mul(1000)
        .ok_or(ParseError::invalid("timestamp out of range"))?;
    let millis = match fraction {
        None => 0,
        Some(value)
            if (1..=3).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_digit()) =>
        {
            let parsed: u64 = value
                .parse()
                .map_err(|_| ParseError::invalid("invalid timestamp"))?;
            let scale = match value.len() {
                1 => 100,
                2 => 10,
                _ => 1,
            };
            parsed * scale
        }
        Some(_) => {
            return Err(ParseError::invalid(
                "timestamp supports at most three decimal places",
            ));
        }
    };
    base.checked_add(millis)
        .ok_or(ParseError::invalid("timestamp out of range"))
}

fn parse_fragment(raw: &str) -> Result<Fragment, ParseError> {
    if let Some(label) = raw.strip_prefix("page=") {
        if label.starts_with("label:") {
            return Err(ParseError::unsupported());
        }
        return Ok(Fragment::PdfPage {
            page: positive(label)?,
        });
    }
    if let Some(annot) = raw.strip_prefix("annot=") {
        if annot.is_empty()
            || annot.len() > 128
            || !annot
                .bytes()
                .all(|c| matches!(c, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
        {
            return Err(ParseError::invalid("invalid PDF annotation identifier"));
        }
        if let Some(locator) = annot.strip_prefix("v1.") {
            let (page, digest) = locator
                .split_once('.')
                .ok_or_else(|| ParseError::invalid("expected annotation page and fingerprint"))?;
            if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ParseError::invalid("invalid annotation fingerprint"));
            }
            return Ok(Fragment::PdfAnnotation {
                page: positive(page)?,
                fingerprint: digest.to_ascii_lowercase(),
            });
        }
        return Err(ParseError::unsupported());
    }
    if let Some(lines) = raw.strip_prefix('L') {
        let (start, end) = lines.split_once('-').map_or((lines, lines), |(a, b)| {
            (a, b.strip_prefix('L').unwrap_or(""))
        });
        let start = positive(start)?;
        let end = positive(end)?;
        if end < start {
            return Err(ParseError::invalid("line range end precedes start"));
        }
        return Ok(Fragment::Lines { start, end });
    }
    if let Some(time) = raw.strip_prefix("t=") {
        if time.starts_with("smpte") || time.starts_with("clock:") {
            return Err(ParseError::unsupported());
        }
        let time = time.strip_prefix("npt:").unwrap_or(time);
        let (start, end) = time
            .split_once(',')
            .map_or((time, None), |(a, b)| (a, Some(b)));
        let start_ms = milliseconds(start)?;
        let end_ms = end.map(milliseconds).transpose()?;
        if end_ms.is_some_and(|end| end <= start_ms) {
            return Err(ParseError::invalid("time range end must be after start"));
        }
        return Ok(Fragment::Time { start_ms, end_ms });
    }
    if let Some(region) = raw.strip_prefix("xywh=") {
        if region.starts_with("percent:") || region.starts_with("pct:") {
            return Err(ParseError::unsupported());
        }
        let region = region.strip_prefix("pixel:").unwrap_or(region);
        let values = region.split(',').collect::<Vec<_>>();
        if values.len() != 4 {
            return Err(ParseError::invalid(
                "image region requires four coordinates",
            ));
        }
        return Ok(Fragment::ImageRegion {
            x: digits(values[0])?,
            y: digits(values[1])?,
            width: positive(values[2])?,
            height: positive(values[3])?,
        });
    }
    Err(ParseError::unsupported())
}

pub(crate) fn encode_uri_component(name: &str) -> String {
    let mut output = String::new();
    for byte in name.bytes() {
        if is_raw_member_byte(byte) {
            output.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            write!(&mut output, "%{byte:02X}").expect("writing to String cannot fail");
        }
    }
    output
}

/// Format a timestamp in milliseconds as canonical W3C Normal Play Time seconds.
#[must_use]
pub fn time_text(ms: u64) -> String {
    let (seconds, fraction) = (ms / 1000, ms % 1000);
    if fraction == 0 {
        return seconds.to_string();
    }
    format!("{seconds}.{fraction:03}")
        .trim_end_matches('0')
        .to_owned()
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rpin:{}", self.asset)?;
        if let Some(revision) = &self.revision {
            write!(f, "@{revision}")?;
        }
        for member in &self.members {
            write!(f, "/{}", encode_uri_component(member))?;
        }
        match &self.fragment {
            Some(Fragment::PdfPage { page }) => write!(f, "#page={page}")?,
            Some(Fragment::PdfAnnotation { page, fingerprint }) => {
                write!(f, "#annot=v1.{page}.{fingerprint}")?;
            }
            Some(Fragment::Lines { start, end }) if start == end => write!(f, "#L{start}")?,
            Some(Fragment::Lines { start, end }) => write!(f, "#L{start}-L{end}")?,
            Some(Fragment::Time { start_ms, end_ms }) => {
                write!(f, "#t={}", time_text(*start_ms))?;
                if let Some(end) = end_ms {
                    write!(f, ",{}", time_text(*end))?;
                }
            }
            Some(Fragment::ImageRegion {
                x,
                y,
                width,
                height,
            }) => {
                write!(f, "#xywh={x},{y},{width},{height}")?;
            }
            None => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{ErrorKind, Fragment, encode_asset_id, generate_asset_id, parse};

    #[test]
    fn valid_and_canonical_examples() {
        for (input, expected) in [
            ("rpin:okuma-svc#page=142", "rpin:okuma-svc#page=142"),
            ("rpin://okuma-svc#page=142", "rpin:okuma-svc#page=142"),
            ("rpin://okuma-svc/#page=142", "rpin:okuma-svc#page=142"),
            ("rpin://okuma-svc", "rpin:okuma-svc"),
            ("rpin://okuma-svc/", "rpin:okuma-svc"),
            (
                "rpin:machine-17-ladder@3F2A1C7#L220-L246",
                "rpin:machine-17-ladder@3f2a1c7#L220-L246",
            ),
            (
                "rpin://machine-17-ladder@3F2A1C7/#L220-L246",
                "rpin:machine-17-ladder@3f2a1c7#L220-L246",
            ),
            (
                "rpin:repair-2026-10-photos/038.jpg",
                "rpin:repair-2026-10-photos/038.jpg",
            ),
            (
                "rpin://repair-2026-10-photos/038.jpg",
                "rpin:repair-2026-10-photos/038.jpg",
            ),
            (
                "rpin:training-video#t=125,175",
                "rpin:training-video#t=125,175",
            ),
            ("rpin:x#L8", "rpin:x#L8"),
            ("rpin:x#L8-L8", "rpin:x#L8"),
            ("rpin:x#t=001.230,2.3", "rpin:x#t=1.23,2.3"),
            ("rpin:x#t=npt:125,175", "rpin:x#t=125,175"),
            ("rpin:x#t=02:14,02:28", "rpin:x#t=134,148"),
            ("rpin:x#t=npt:01:02:03.5,01:05:00", "rpin:x#t=3723.5,3900"),
            ("rpin:x#xywh=10,20,300,200", "rpin:x#xywh=10,20,300,200"),
            (
                "rpin:x#xywh=pixel:10,20,300,200",
                "rpin:x#xywh=10,20,300,200",
            ),
            ("rpin:x/a%20b/%C5%BE.jpg", "rpin:x/a%20b/%C5%BE.jpg"),
            (
                "rpin:repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200",
                "rpin:repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200",
            ),
            (
                "rpin://repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200",
                "rpin:repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200",
            ),
            ("rpin:x/%7e%2b%252e%252e", "rpin:x/~%2B%252e%252e"),
            (
                "rpin:0123456789ABCDEFGHJKMNPQRS",
                "rpin:0123456789ABCDEFGHJKMNPQRS",
            ),
            (
                "rpin://0123456789ABCDEFGHJKMNPQRS/#page=1",
                "rpin:0123456789ABCDEFGHJKMNPQRS#page=1",
            ),
        ] {
            let result = parse(input).unwrap_or_else(|e| panic!("{input}: {e}"));
            assert_eq!(result.to_string(), expected, "{input}");
            assert_eq!(parse(&result.to_string()).unwrap(), result);
        }
    }

    #[test]
    fn fragment_shapes_are_typed() {
        let reference = parse("rpin:x#t=1.5,2.75").unwrap();
        assert_eq!(
            reference.fragment,
            Some(Fragment::Time {
                start_ms: 1500,
                end_ms: Some(2750)
            })
        );
    }

    #[test]
    fn asset_ids_cover_the_full_128_bit_range() {
        assert_eq!(encode_asset_id([0u8; 16]), "00000000000000000000000000");
        assert_eq!(encode_asset_id([0xFFu8; 16]), "7ZZZZZZZZZZZZZZZZZZZZZZZZZ");
        let generated = generate_asset_id().unwrap();
        assert_eq!(
            parse(&format!("rpin:{generated}")).unwrap().asset,
            generated
        );

        for asset in [
            "00000000000000000000000000",
            "40000000000000000000000000",
            "7zzzzzzzzzzzzzzzzzzzzzzzzz",
        ] {
            let input = format!("rpin:{asset}");
            assert_eq!(parse(&input).unwrap().asset, asset.to_ascii_uppercase());
        }
        for asset in ["80000000000000000000000000", "ZZZZZZZZZZZZZZZZZZZZZZZZZZ"] {
            assert_eq!(
                parse(&format!("rpin:{asset}")).unwrap_err().kind,
                ErrorKind::InvalidReference
            );
        }
    }

    #[test]
    fn windows_device_names_include_superscript_digits() {
        for prefix in ["COM", "com", "LPT", "lPt"] {
            for digit in ["%C2%B9", "%C2%B2", "%C2%B3"] {
                for suffix in ["", ".txt", "%20.txt"] {
                    let input = format!("rpin:x/{prefix}{digit}{suffix}");
                    assert_eq!(
                        parse(&input).expect_err(&input).kind,
                        ErrorKind::InvalidReference
                    );
                }
            }
        }
        for input in [
            "rpin:x/COM10.txt",
            "rpin:x/LPT10",
            "rpin:x/COM%C2%B9-extra.txt",
        ] {
            assert_eq!(parse(input).unwrap().to_string(), input);
        }
    }

    #[test]
    fn reference_length_includes_the_scheme() {
        let mut input = format!("rpin:x{}", "/a".repeat(2045));
        assert_eq!(input.len(), 4096);
        assert_eq!(parse(&input).unwrap().to_string(), input);
        input.push('b');
        assert_eq!(parse(&input).unwrap_err().kind, ErrorKind::InvalidReference);
    }

    #[test]
    fn member_length_counts_decoded_utf8_bytes() {
        let mut input = format!("rpin:x/{}a", "%C5%BE".repeat(127));
        let parsed = parse(&input).unwrap();
        assert_eq!(parsed.members[0].len(), 255);
        assert_eq!(parsed.to_string(), input);
        input.push('b');
        assert_eq!(parse(&input).unwrap_err().kind, ErrorKind::InvalidReference);
    }

    #[test]
    fn numeric_limits_reject_overflow() {
        for input in [
            "rpin:x#page=4294967295",
            "rpin:x#L4294967295",
            "rpin:x#t=18446744073709551.615",
        ] {
            assert_eq!(parse(input).unwrap().to_string(), input);
        }
        for input in [
            "rpin:x#page=4294967296",
            "rpin:x#L4294967296",
            "rpin:x#xywh=4294967296,0,1,1",
            "rpin:x#t=18446744073709551.616",
            "rpin:x#t=18446744073709552",
            "rpin:x#t=18446744073709551616",
        ] {
            assert_eq!(
                parse(input).expect_err(input).kind,
                ErrorKind::InvalidReference
            );
        }
    }

    #[test]
    fn invalid_references_are_rejected() {
        for input in [
            "",
            "file:x",
            "kref:x",
            "RPIN:x",
            "rpin:",
            "rpin://",
            "rpin:///",
            "rpin://#page=1",
            "rpin:x/",
            "rpin:x/#page=1",
            "rpin://x//a",
            "rpin://x/a/",
            "rpin:Upper",
            "rpin:x/../secret",
            "rpin:x#L220-L219",
            "rpin:1",
            "rpin:x@",
            "rpin:x@123456",
            "rpin:x@123456g",
            "rpin:x@0000000@1234567",
            "rpin:x//a",
            "rpin:x/.",
            "rpin:x/%2e%2e",
            "rpin:x/a%2Fb",
            "rpin:x/a%5Cb",
            "rpin:x/CON",
            "rpin:x/con.txt",
            "rpin:x/COM0.txt",
            "rpin:x/LPT9",
            "rpin:x/NUL.txt",
            "rpin:x/a.",
            "rpin:x/a%20",
            "rpin:x/a%00b",
            "rpin:x/a%3Ab",
            "rpin:x/%XX",
            "rpin:x/%C3%28",
            "rpin:x/a b",
            "rpin:x/a+b",
            "rpin:x#page=0",
            "rpin:x#page=-1",
            "rpin:x#L0",
            "rpin:x#L10-L9",
            "rpin:x#L5-6",
            "rpin:x#L5-6x",
            "rpin:x#t=-1",
            "rpin:x#t=1.1234",
            "rpin:x#t=2,2",
            "rpin:x#t=02:60",
            "rpin:x#t=2:14",
            "rpin:x#xywh=1,2,0,4",
            "rpin:x#xywh=1,2,3",
            "rpin:x#annot=",
            "rpin:x#annot=bad/id",
            "rpin:x#",
            "rpin:x#page=1#L2",
        ] {
            let error = parse(input).expect_err(input);
            assert_eq!(error.kind, ErrorKind::InvalidReference, "{input}");
        }
    }

    #[test]
    fn unsupported_selectors_have_a_distinct_error() {
        for input in [
            "rpin:x#unknown=1",
            "rpin:x#line=0,4",
            "rpin:x#page=label:5-12",
            "rpin:x#annot=abc123",
            "rpin:x#xywh=percent:10,20,30,40",
            "rpin:x#xywh=pct:10,20,30,40",
            "rpin:x#t=smpte:00:01:00:00",
            "rpin:x#t=clock:2026-11-16T00:00:00Z",
        ] {
            assert_eq!(
                parse(input).unwrap_err().kind,
                ErrorKind::UnsupportedFragment
            );
        }
    }
}
