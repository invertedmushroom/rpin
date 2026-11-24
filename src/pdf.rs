use std::path::Path;

use crate::registry::RpinError;
use lopdf::{Dictionary, Document, Object, ObjectId};
use sha2::{Digest, Sha256};

fn find_annotation_kind(
    doc: &Document,
    id: ObjectId,
    page: u32,
    fingerprint: &str,
) -> Result<&'static str, RpinError> {
    let inspect = |error: lopdf::Error| {
        RpinError::missing_file(format!(
            "cannot inspect annotations on page {page}: {error}"
        ))
    };
    let dict = doc.get_dictionary(id).map_err(inspect)?;
    let mut found = None;
    if dict.has(b"Annots") {
        let entries = dict
            .get_deref(b"Annots", doc)
            .and_then(Object::as_array)
            .map_err(inspect)?;
        for entry in entries {
            let (_, entry) = doc.dereference(entry).map_err(inspect)?;
            let annot = entry.as_dict().map_err(inspect)?;
            if let Some((digest, kind)) = annotation_fingerprint(doc, annot)
                && digest == fingerprint
            {
                if found.is_some() {
                    return Err(RpinError::missing_file(format!(
                        "multiple annotations match on page {page}"
                    )));
                }
                found = Some(kind);
            }
        }
    }
    found.ok_or_else(|| {
        RpinError::missing_file(format!(
            "the saved annotation could not be found on page {page}"
        ))
    })
}

// The Sumatra adapter computes the same v1 fingerprint from the selected PDF dictionary.
fn annotation_fingerprint(doc: &Document, annot: &Dictionary) -> Option<(String, &'static str)> {
    let kind = annot.get_deref(b"Subtype", doc).ok()?.as_name().ok()?;
    let display_kind = match kind {
        b"Square" => "Square",
        b"Circle" => "Circle",
        b"Text" => "Text",
        b"FreeText" => "Free Text",
        b"Line" => "Line",
        b"Stamp" => "Stamp",
        b"Highlight" => "Highlight",
        b"Underline" => "Underline",
        b"StrikeOut" => "StrikeOut",
        b"Squiggly" => "Squiggly",
        b"Caret" => "Caret",
        b"Ink" => "Ink",
        b"Polygon" => "Polygon",
        b"PolyLine" => "Poly Line",
        b"Redact" => "Redact",
        _ => return None,
    };
    let mut hash = Sha256::new();
    hash.update(kind);
    hash.update([0]);
    if let Some(name) = annot
        .get_deref(b"NM", doc)
        .ok()
        .and_then(|v| v.as_str().ok())
        .filter(|s| !s.is_empty())
    {
        hash.update(b"N");
        hash.update(name);
    } else {
        hash.update(b"R");
        let rect = annot.get_deref(b"Rect", doc).ok()?.as_array().ok()?;
        let rect: &[_; 4] = rect.as_slice().try_into().ok()?;
        for component in rect {
            let value = doc.dereference(component).ok()?.1.as_float().ok()?;
            if !value.is_finite() {
                return None;
            }
            hash.update(if value == 0.0 { 0u32 } else { value.to_bits() }.to_be_bytes());
        }
        if let Ok(date) = annot
            .get_deref(b"CreationDate", doc)
            .and_then(Object::as_str)
        {
            hash.update(date);
        }
    }
    Some((format!("{:x}", hash.finalize()), display_kind))
}

pub(crate) struct MatchedAnnotation {
    pub page: u32,
    pub kind: &'static str,
    pub sha256: String,
    pub size_bytes: u64,
}

pub(crate) fn inspect_annotation(
    path: &Path,
    page: u32,
    fingerprint: &str,
) -> Result<MatchedAnnotation, RpinError> {
    check_pdf_target(path, page)?;
    let bytes = std::fs::read(path).map_err(|e| {
        RpinError::missing_file(format!("cannot read PDF '{}': {e}", path.display()))
    })?;
    let (doc, id) = checked_page(path, page, Document::load_mem(&bytes))?;
    let kind = find_annotation_kind(&doc, id, page, fingerprint)?;
    // Approval must refer to the exact revision in which the mark matched.
    Ok(MatchedAnnotation {
        page,
        kind,
        sha256: crate::registry::compute_bytes_sha256(&bytes),
        size_bytes: bytes.len() as u64,
    })
}

pub(crate) fn validate_page(path: &Path, page: u32) -> Result<(), RpinError> {
    check_pdf_target(path, page)?;
    checked_page(path, page, Document::load(path)).map(|_| ())
}

fn check_pdf_target(path: &Path, page: u32) -> Result<(), RpinError> {
    if page == 0 {
        return Err(RpinError::invalid("PDF pages start at 1"));
    }
    if !crate::opener::is_pdf_path(&path.to_string_lossy()) {
        return Err(RpinError::unsupported("PDF selectors require a PDF file"));
    }
    Ok(())
}

fn checked_page(
    path: &Path,
    page: u32,
    document: Result<Document, lopdf::Error>,
) -> Result<(Document, ObjectId), RpinError> {
    let (doc, pages) = document.and_then(read_pages).map_err(|error| {
        RpinError::missing_file(format!(
            "cannot verify PDF page {page} in '{}': {error}",
            path.display()
        ))
    })?;
    let count = pages.len();
    let Some(&id) = pages.get((page - 1) as usize) else {
        let unit = if count == 1 { "page" } else { "pages" };
        return Err(RpinError::missing_file(format!(
            "requested page {page}, but '{}' has {count} {unit}",
            path.display()
        )));
    };
    Ok((doc, id))
}

fn read_pages(doc: Document) -> Result<(Document, Vec<ObjectId>), lopdf::Error> {
    // /Count can be stale, and lopdf's page_iter() yields placeholders for missing children.
    let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
    let mut pending = vec![root];
    let mut seen = std::collections::HashSet::new();
    let mut pages = Vec::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            return Err(lopdf::Error::ReferenceCycle(id));
        }
        let node = doc.get_dictionary(id)?;
        match node.get_type()? {
            b"Page" if id != root => pages.push(id),
            b"Pages" => {
                for child in node.get_deref(b"Kids", &doc)?.as_array()?.iter().rev() {
                    pending.push(child.as_reference()?);
                }
            }
            _ => return Err(lopdf::Error::Syntax("invalid PDF page tree".into())),
        }
    }
    Ok((doc, pages))
}
