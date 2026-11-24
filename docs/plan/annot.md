# Design Note — PDF Annotations, Source-Asset Protection, and Document Revision Policy

> **Status:** Design note integrated into [`product-roadmap.md`](product-roadmap.md) and [`product-vision.md`](product-vision.md); `#annot=<id>` selector syntax reserved in [`../contracts/reference-syntax.md`](../contracts/reference-syntax.md) and explicit hash revalidation implemented via `rpin revalidate`.  
> **Updated:** 2026-11-24

PDF annotations can be referenced, and we should support them. They are a natural extension of the project's purpose: linking to precise locations and information inside existing files.

On the read-only invariant, source files remain read-only by default in the reference core, without making immutability an architectural restriction on the entire product ecosystem. There is a clear boundary between **referencing** an annotation and **creating or modifying** one.

## 1. Referencing PDF annotations

PDFs can contain highlights, comments, sticky notes, drawings, stamps, and other annotation types. Many embedded PDF annotations include a `/NM` identifier, which libraries such as MuPDF expose for identifying an annotation.

This supports references such as:

```text
rpin:machine-manual#page=142
rpin:machine-manual#annot=abc123
```

*(Note: `#annot=<id>` is reserved in `src/reference.rs` so malformed annotation IDs return `invalid_reference` (10) and valid annotation selectors return `unsupported_fragment` (11) until an annotation-capable viewer or picker is wired up.)*

The second link opens the document and navigates to the particular annotation, ideally selecting or highlighting it. For example, a technician can highlight a tolerance in a machine manual, add a comment, and copy a durable link directly to that annotation.

### SumatraPDF save experiment

On a copy of a 41-page PDF, SumatraPDF 3.6.1 added a square and saved it. All eight original markup annotations retained their page, subtype, rectangle, and indirect object number. The eight markups and the new square all lacked a `/NM` name. The comparison excludes PDF links and popup objects.

A separate full rewrite of the saved copy with PyMuPDF renumbered all nine annotation objects. Each annotation could still be matched uniquely in this sample by page, subtype, and rectangle. Overlapping annotations or moved marks could defeat that match. Keep `#annot=<id>` reserved until a resolver can recognize the intended annotation after edits and report an ambiguous match.

### Important technical considerations

- **Annotation identifiers aren't always dependable:** Some annotations lack `/NM`, and an editor may replace identifiers when rewriting a PDF. We should support a registry-owned annotation ID mapped to the underlying annotation, with page, type, geometry, and content fingerprints for validation.
- **Annotations can change:** Deletion, movement, or modification must be detected rather than silently pointing to something else.
- **Viewer support varies:** SumatraPDF page navigation is not equivalent to annotation selection. We need to test suitable viewers or provide a small dedicated annotation picker/viewer.
- **External annotation stores:** Annotations aren't always stored inside PDFs (for example, Zotero stores annotations in a separate database), demonstrating the value of separating annotation storage from document storage.

## 2. Three-layer source-asset protection boundary

As the product grows, the distinction between the reference core, metadata, and optional editing adapters becomes critical:

| Functionality | Modifies source asset? | Should we allow it? |
| --- | --- | --- |
| Reference PDF page or annotation | No | Yes |
| Capture highlighted text | No | Yes |
| Store a personal comment in our registry | No | Yes, later |
| Create evidence sets and tags | No | Yes |
| Add an annotation inside a PDF | Yes | Possibly, later (separate adapter) |
| Edit or delete an existing PDF annotation | Yes | Possibly, later (separate adapter) |
| Move or reorganize original files | Yes | Outside core scope |
| Apply PDF redactions | Yes, potentially destructive | Separate, explicitly authorized functionality |

We distinguish three layers:

1. **Reference core — never modifies source files:** Identity, locations, verification, selectors, resolution, and opening.
2. **Metadata layer — writable:** Registry entries, aliases, annotations stored separately, tags, evidence sets, and provenance.
3. **Optional editing adapters — explicitly authorized:** Could eventually write annotations through a PDF application, subject to permissions, backups, and clear user intent. Not part of the reference core.

## 3. Interaction with `VERIFY_BEFORE_OPEN` and evolving documents

Suppose a user registers a PDF and records its SHA-256 hash. Later, someone adds a highlight in an external PDF editor and saves the PDF. The PDF's whole-file hash changes, even though its pages and original text are unchanged.

Under strict whole-file verification, previously captured references are rejected until revalidated. That supports two distinct workflows:

- **Exact revision:** Only resolve when the file matches the pinned content (enforced by default SHA-256 verification and Git `@<revision>` pinning).
- **Tracked document:** Keep the stable identity, detect content changes (`hash_mismatch` in `rpin audit` and `rpin of`), and require explicit revalidation (`rpin revalidate <asset>`) before accepting an updated revision.

A tracked document must never silently accept changed content as equivalent.

## 4. Adopted roadmap, vision, and invariant wording

- **Invariant (`SOURCE_ASSET_PROTECTION`):**
  > The reference core never modifies, moves, or deletes source assets. Registry-owned metadata may be modified through explicit operations. Future source-editing capabilities, if introduced, must be separate, explicitly authorized adapters and must not be invoked implicitly by capture, resolution, opening, or MCP read operations.
- **Vision (`PDF annotation references`):**
  > Discover and resolve annotations embedded in PDFs or exposed by supported external annotation systems. Prefer stable annotation identifiers and validate them against document revisions. Navigate to the precise annotation where supported; never silently substitute another annotation or merely open the page while reporting exact success. Annotation authoring and modification are separate optional capabilities.
- **Vision & Roadmap (`Document revision policy`):**
  > Distinguish exact-revision references from references to evolving documents, with explicit revalidation requirements.
