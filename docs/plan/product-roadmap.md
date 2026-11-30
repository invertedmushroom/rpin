# Product Roadmap — Durable Asset References

Updated 2026-11-30. See the [product vision](product-vision.md) for longer-term opportunities.

## 1. Goal and release boundary

Build a local-first utility that gives existing files durable identities and opens precise locations inside them. A file remains where its owner keeps it; the utility owns only the identity, reference, location mapping, verification, and opening policy.

Optimize for **capture -> paste -> reopen -> diagnose**, not for completing every planned integration at once. Windows is the primary OS workflow; the Rust core remains portable across Windows and Linux.

---

## 2. Implemented workflows

| Workflow | Where to check the behavior |
| --- | --- |
| Capture, paste and reopen a file, PDF page, saved PDF annotation, code range, media timestamp or image region. | [Reference syntax](../contracts/reference-syntax.md) and [viewer selection](../contracts/resolve-json.md) |
| Reopen Git-pinned code after editing the working file. VS Code shows the selected lines from the commit in a read-only tab. | [VS Code adapter](../../editors/vscode-rpin/README.md) |
| Copy a saved mark from SumatraPDF for Rootpin and reopen the matching row. Other supported PDF viewers open its verified page. A missing or ambiguous mark fails resolution. | [SumatraPDF guide and test fixture](../../editors/sumatrapdf/README.md) |
| Inspect capture history, recopy a link, search metadata and tags, diagnose changed files, repair moved files, and transfer identities with a metadata-only manifest. | [CLI contracts](../contracts/resolve-json.md) |
| Install and open links on Windows or Linux. Windows has a per-user MSI, a portable ZIP and Explorer actions. Arch/CachyOS has a core package and an optional Dolphin menu with a Qt folder-tracking form. | [Windows packaging](../../packaging/windows/README.md) and [Arch packaging](../../packaging/arch/README.md) |

## 3. Remaining work

### Windows application compatibility

These are observations from manual tests on Windows. The app versions and Obsidian editing mode were not recorded. For a retest, record the version, view, exact link and whether the target opened.

| Surface | Observed result | Remaining check |
| --- | --- | --- |
| Windows shell and Explorer | Run opens registered links. Explorer copies file and folder references and can select the target file. | Use these as controls when diagnosing a note-app click. |
| Obsidian and Anytype | Both opened the link after an external-link prompt and offered to remember the choice. | Check Obsidian Reading View, Live Preview and Source Mode individually. |
| Zotero | An attachment added as a web link opened after a prompt on each click. | Retest if the repeated prompt becomes a workflow issue. |
| Zettlr and LibreOffice | Zettlr opened the link without a warning. An inserted LibreOffice hyperlink also worked on retest. | |
| Logseq | Recognized the link, but the reported click did not open it. Rootpin accepts the rewritten `rpin://…/#…` form. | Compare the same link via the shell and Logseq before deciding whether it needs an adapter. [Syntax contract](../contracts/reference-syntax.md) |
| AppFlowy | Reported that the link could not be opened for security reasons. | |
| VS Code | The stock Markdown preview did nothing in the reported test. The Rootpin extension provides clickable links in the Markdown source editor. | Check preview support separately if needed. [Extension guide](../../editors/vscode-rpin/README.md) |
| Joplin, OneNote, Chrome and Edge | No manual result recorded here. | Open a link to a known page and check the actual target. |

### Two-PC network share check

Both Linux and a second Windows PC verified the shared PDF and reproduced the host's page link. The Linux desktop handler opened the linked page. On Windows, the registered Explorer copy action produced the exact plain link, and opening it selected the shared PDF in Explorer. Recovery after a live SMB connection drop remains untested. [Two-PC results and procedure](network-share-test.md)

### Scoped MCP adapter (planned)

Start with a read-only, root-scoped stdio interface for listing, resolving, formatting links and inspecting metadata or audit summaries. Redact absolute paths and asset content by default. Any later opening or mutation operation needs separate authorization. The acceptance check is that CLI and MCP agree about an allowed reference and an agent cannot read or launch an asset outside its scope.

---

## 4. Standards profile & external domain boundary

`rpin` follows a **"standards-aligned baseline, not a monolithic repository"** model:

| Concern | Standard / Pattern | How `rpin` applies it |
| :--- | :--- | :--- |
| **Documented information integrity** | **ISO 55001:2024 Clause 7.5** (*Documented Information*) | Physical equipment (`Asset` in ISO 55001 / ForgeOps CMMS) is owned by the operational domain model; `rpin` governs the immutable identity, SHA-256/Git verification, and fragment resolution of the associated *documented information* (manuals, schematics, PLC backups, truth-table matrices, troubleshooting media) |
| **Engineering traceability & configuration applicability** | **ECSS-E-TM-10-25A (ESA COMET)** `ElementDefinition` / `ElementUsage` & `EvidenceLink` | An external engineering or CMMS model (such as ForgeOps CMMS or an Okuma state-table diagnostic model) stores `EvidenceLink` / `Checkpoint Reference` records pointing to canonical `rpin:` URIs conditioned on machine/ROM configuration (`MX-45VA` vs. `MB-46VA`, `MVAC105D` vs. `MVAC102`) |
| **URI & fragment addressing** | RFC 3986, PDF Open Parameters and W3C Media Fragments inform the syntax. | Rootpin uses random 128-bit IDs encoded in Crockford Base32. The syntax contract defines each selector, including Rootpin's saved-annotation fingerprint. [Reference syntax](../contracts/reference-syntax.md) |
| **Intra-repo vs. external linking** | **CommonMark / GitHub relative link conventions** | Use relative Markdown paths (`./src/registry.rs`) inside the same Git repository; reserve `rpin:` URIs for the repository boundary (external/binary manuals and media fragments) paired with descriptive link text |

---

## 5. Non-negotiable engineering rules

1. **`SOURCE_ASSET_PROTECTION` (Assets are read-only to the reference core).** The reference core never modifies, moves, or deletes source assets. Registry-owned metadata may be modified through explicit operations. Future source-editing capabilities, if introduced, must be separate, explicitly authorized adapters and must not be invoked implicitly by capture, resolution, opening, or MCP read operations.
2. **Identity is not location or hash.** Moving a file changes its known location, not its identity. Retired aliases never bind to a different asset.
3. **Verify before opening.** Parse -> resolve -> verify -> policy -> launch plan -> spawn. No unsafe fallback to arbitrary OS handlers or unverified targets.
4. **Quarantine is enforced everywhere.** Never route a quarantined asset into a viewer, previewer, script, or agent content extractor.
5. **Containment is enforced.** No root escape via traversal, encoding, symlinks, normalization, or imported manifest data.
6. **Ambiguity fails closed.** Candidate search may suggest relinks but must not silently choose among multiple full matches. Offline root != deleted file.
7. **One domain core.** The CLI, OS and editor integrations, and any future preview or MCP adapter use Rootpin's identity, verification and policy decisions.
8. **Observable outcomes and scoped disclosure.** Explicit success, no-op, refusal, failure; do not leak private paths/content or automatically replay uncertain mutations.

---

## 6. Definition of done for each roadmap stage

- The primary user flow works end to end on the target platform, including realistic failure cases.
- Negative tests prove no source-file writes, wrong-file launches, identity reassignment, root escape, or quarantine/privacy bypass.
- User-facing commands, emitted URIs, JSON shapes, and error cases are reflected in [`docs/contracts/`](../contracts/README.md) in the same change.
- [`docs/architecture.md`](../architecture.md) describes implemented behavior only; [`docs/invariants.md`](../invariants.md) stays current; [`docs/adr/`](../adr/README.md) captures accepted hard-to-reverse choices.
- Formatting, lints, and tests pass cleanly (`rtk cargo fmt --check`, `rtk cargo clippy --all-targets -- -D warnings`, `rtk cargo test`).

---

## 7. Open decisions

- **Fragment previews.** Should Rootpin render a verified fragment or should the host plugin render it? A PNG snapshot beside the link and a live preview in the note are candidate experiences. Choose a concrete workflow before selecting an owner or a rendering library. Either approach must preserve read-only sources, block previews of quarantined assets, and obtain authorization before exporting confidential or restricted content.
- **Revision review.** When a changed PDF is reopened through an annotation link, Rootpin already checks that mark before offering to accept the revision. Should a user also be able to preview the effect on other captured links to the same asset? [Annotation design note](annot.md)

---

## 8. Documentation ownership

- This roadmap tracks outstanding checks, planned capabilities and open decisions.
- [`docs/plan/product-vision.md`](product-vision.md) — audiences, principles, differentiation, optional future capabilities.
- [`docs/plan/annot.md`](annot.md) — PDF annotation reference design note and three-layer `SOURCE_ASSET_PROTECTION` boundary.
- [`docs/architecture.md`](../architecture.md) — what current code does, not what it may do.
- [`docs/invariants.md`](../invariants.md), [`docs/contracts/`](../contracts/README.md), [`docs/adr/`](../adr/README.md) — enforced rules, shipped interfaces, accepted decisions.
