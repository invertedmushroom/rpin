# Design Note — PDF Annotations, Source-Asset Protection, and Document Revision Policy

> **Status:** Saved PDF markup links are implemented for the Rootpin-enabled SumatraPDF viewer. See the [reference syntax](../contracts/reference-syntax.md) and [viewer instructions](../../editors/sumatrapdf/README.md).
> **Updated:** 2026-11-30

Rootpin links to saved PDF annotations so a reader can reopen a specific mark in its original document.

The PDF viewer creates and saves the mark. Rootpin reads the saved PDF when capturing or reopening the reference.

## 1. Referencing PDF annotations

PDFs can contain highlights, comments, sticky notes, drawings, stamps, and other annotation types. Many embedded PDF annotations include a `/NM` identifier, which libraries such as MuPDF expose for identifying an annotation.

This supports references such as:

```text
rpin:machine-manual#page=142
rpin:machine-manual#annot=v1.2.9fc186e0d448fce25180390eda53823ab65009f512fecbfb421a1a8b3cd39343
```

Copy a saved markup from the [SumatraPDF Annotations window](../../editors/sumatrapdf/README.md). Rootpin records the reference and verifies the saved PDF on reopen.

The second link opens the document and selects the annotation in the viewer's Annotations window. For example, a technician can highlight a tolerance in a machine manual, save the comment, and copy a link to that mark.

### SumatraPDF save experiment

On a copy of a 41-page PDF, SumatraPDF 3.6.1 added a square and saved it. All eight original markup annotations retained their page, subtype, rectangle, and indirect object number. The eight markups and the new square all lacked a `/NM` name. The comparison excludes PDF links and popup objects.

A separate full rewrite of the saved copy with PyMuPDF renumbered all nine annotation objects. Each annotation could still be matched uniquely in this sample by page, subtype, and rectangle. Overlapping annotations or moved marks could defeat that match. The v1 selector also includes the creation date when available. A second match blocks capture and opening. Replacing a mark with one that has identical identifying fields is indistinguishable across accepted revisions.

### Important technical considerations

- **Named marks** use their PDF subtype and saved `/NM` on the linked page. A named mark can move within that page and still match.
- **Unnamed marks** use the subtype, saved rectangle, and creation date if present. Moving an unnamed mark can invalidate its link.
- **Viewer support varies.** SumatraPDF for Rootpin selects the matching mark. When that build is absent, another supported PDF viewer can show the page where Rootpin found exactly one match. Missing or ambiguous marks fail resolution before a viewer opens. [Opening contract](../contracts/resolve-json.md)
- **External annotation stores:** Annotations aren't always stored inside PDFs (for example, Zotero stores annotations in a separate database), demonstrating the value of separating annotation storage from document storage.

## 2. Three-layer source-asset protection boundary

As the product grows, the distinction between the reference core, metadata, and optional editing adapters becomes critical:

| Functionality | Modifies source asset? | Should we allow it? |
| --- | --- | --- |
| Reference PDF page or annotation | No | Yes |
| Capture highlighted text | No | Yes |
| Store notes or tags on a registered asset | No | Implemented |
| Store a separate comment on a specific mark, or group links into an evidence set | No | Possible future metadata |
| Add an annotation inside a PDF | Yes | Possibly, later (separate adapter) |
| Edit or delete an existing PDF annotation | Yes | Possibly, later (separate adapter) |
| Move or reorganize original files | Yes | Outside core scope |
| Apply PDF redactions | Yes, potentially destructive | Separate, explicitly authorized functionality |

We distinguish three layers:

1. **Reference core — never modifies source files:** Identity, locations, verification, selectors, resolution, and opening.
2. **Metadata layer — writable:** The registry stores entries, aliases, asset notes and tags. A future evidence set or per-mark comment could also live here.
3. **Optional editing adapters — explicitly authorized:** Could eventually write annotations through a PDF application, subject to permissions, backups, and clear user intent. Not part of the reference core.

## 3. Interaction with `VERIFY_BEFORE_OPEN` and evolving documents

Suppose a user registers a PDF and records its SHA-256 hash. Later, someone adds a highlight in an external PDF editor and saves the PDF. The PDF's whole-file hash changes, even though its pages and original text are unchanged.

Under strict whole-file verification, previously captured references are rejected until revalidated. That supports two distinct workflows:

- **Git-pinned PDF:** A reference with `@<revision>` requires the working PDF to match the pinned blob. Accepting a new standalone fingerprint cannot change the commit named by that link.
- **Tracked PDF:** An unpinned standalone link follows the asset's explicitly accepted SHA-256 baseline. On an annotation link, Rootpin verifies the selected mark before offering **Accept and retry** for changed bytes. The CLI also supports reviewing and accepting the asset's fingerprint with `rpin revalidate`. An asset-wide preview of other captured links is an open question. [Roadmap decisions](product-roadmap.md#7-open-decisions)

A tracked document must never silently accept changed content as equivalent.

## 4. Adopted roadmap, vision, and invariant wording

- **Invariant (`SOURCE_ASSET_PROTECTION`):**
  > The reference core never modifies, moves, or deletes source assets. Registry-owned metadata may be modified through explicit operations. Future source-editing capabilities, if introduced, must be separate, explicitly authorized adapters and must not be invoked implicitly by capture, resolution, opening, or MCP read operations.
- **Vision (`PDF annotation references`):**
  > Discover and resolve annotations embedded in PDFs or exposed by supported external annotation systems. Prefer stable annotation identifiers and validate them against document revisions. Navigate to the precise annotation where supported; never silently substitute another annotation or merely open the page while reporting exact success. Annotation authoring and modification are separate optional capabilities.
- **Vision & Roadmap (`Document revision policy`):**
  > Distinguish exact-revision references from references to evolving documents, with explicit revalidation requirements.
