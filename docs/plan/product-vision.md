# Product Vision — Durable Asset References

> **Status:** Direction and design exploration, **not** a feature commitment or description of shipped behavior  
> **Updated:** 2026-11-04  
> **Suggested repository path:** `docs/plan/product-vision.md`  
> **Working name:** Undecided (`Rootpin` is a candidate only)  
> **Execution plan:** [`product-roadmap.md`](product-roadmap.md)

## 1. The problem

Engineering information lives in many existing places: manuals on shared drives, PLC/source projects in Git, photos in machine folders, videos from troubleshooting, and notes in Markdown, Logseq, or ticketing systems.

Traditional paths are fragile references. Files are moved, drives are remapped, and revisions change. Copying a source file into every report avoids some path breakage but creates duplicates and confusion about which copy is authoritative. Application-specific links can be useful, but frequently require the linked asset to live inside that application's library or database.

The problem we want to solve is **durable, precise linking to existing assets without taking ownership of those assets**.

## 2. Product promise

> A file has one authoritative location. Other tools can hold durable references to that file—and to exact fragments inside it—without moving, duplicating, or taking ownership of the source.

The application supplies stable identity, logical location mapping, reference syntax, integrity checks, and safe opening policy. Editors, notes, reports, scripts, and eventually AI agents *consume* those services.

A useful mental model is a **local reference layer**, not another file manager or note database.

### Illustrative references (syntax and name not yet final)

```text
<app>:okuma-svc#page=142
<app>:machine-17-ladder@<git-revision>#L220-L246
<app>:training-video#t=125,175
<app>:motor-photo#xywh=100,50,640,480
```

A reference identifies an asset, and optionally a specific location within it. A resolver checks that the target is still the intended asset before opening. The examples illustrate the product concept; not every fragment type has an implemented opener today.

## 3. Who it serves

| User | Job to be done | Example outcome |
|---|---|---|
| Maintenance engineer / report author | Cite an exact page of a service manual | A report opens page 142 after the manuals directory moves |
| PLC / software engineer | Point to a precise, versioned source range | A ticket opens lines 220–246 from the intended revision, or explicitly refuses an incorrect working tree |
| Technician / investigator | Refer to a photo crop or video interval | Evidence is addressable without copying the full media file |
| Multi-machine individual or team | Preserve IDs despite different mount points | Logical roots remap cleanly and unavailable assets remain distinguishable |
| AI assistant (future) | Resolve or cite permitted evidence reliably | Structured, authorized references rather than guessed paths or invented locations |

The first and second workflows are the initial product test. The others guide later prioritization.

## 4. Product principles

1. **References, not replicas.** The utility stores identities and mappings, not duplicate source content.
2. **One source of authority.** Original assets remain where their owners keep them; the local registry identifies them without changing them.
3. **Identity survives relocation.** A path and a content hash are observations, not the permanent ID.
4. **Precise or explicit failure.** Opening the wrong document, wrong revision, or wrong fragment is worse than a clear error.
5. **Capture must be effortless.** A link is useful only if it is easier to produce than copying a fragile path.
6. **Use any surrounding app.** Notes, Markdown files, tickets, editors, and agents should not need to adopt one proprietary document store.
7. **Local-first and inspectable.** The CLI and OS protocol handler should be useful without cloud accounts, MCP, HTTP services, or a graphical application.
8. **Privacy follows the asset.** Sensitivity, licensing restrictions, and quarantine remain meaningful across exports, viewers, and agent integrations.
9. **Small, shared core.** Integrations are adapters to authoritative Rust logic, not competing implementations.

## 5. What makes it different

- **Versus plain file paths:** stable asset IDs and root mapping avoid binding the reference to one absolute location.
- **Versus application-specific libraries:** files stay in their existing directories and work with multiple independent consumer apps.
- **Versus a knowledge base or DMS:** the application doesn't author notes, organize documents into a new repository, or manage content revisions by default.
- **Versus a general search tool:** a reference is explicit, verifiable, and fragment-aware; search is only a possible way to discover an asset.
- **Versus Git object IDs alone:** references must work for PDFs, photos, videos, and other non-Git assets while retaining an optional exact Git revision when necessary.

Our advantage must be **trusted and convenient deep links**, not merely a novel URI syntax.

## 6. Intended experience

**Capture:** From Explorer, VS Code, a PDF workflow, or eventually a viewer, select the file and exact fragment; copy an appropriate URI/Markdown link. Stable IDs should be created or reused automatically under clear rules.

**Consume:** Paste into Logseq, Markdown, reports, or tickets. A click invokes one local resolver; it verifies the target and uses an approved viewer to open the requested fragment.

**Recover:** If storage moves or goes offline, the tool distinguishes relocation, absence, changed content, and authorization failures. It proposes safe remapping or relink options; it never silently binds an ID to the wrong content.

**Extend:** Scripts and agents can ask the same core for authorized, machine-readable results without inheriting unrestricted filesystem access.

## 7. Future opportunities — not commitments

These ideas remain intentionally outside the immediate release. Promote one to the roadmap only with a concrete user workflow and a testable exit condition.

### Engineering media

- Video time points and intervals opened with a predictable, approved player.
- Image crops with explicit coordinate conventions and orientation handling.
- Better PDF capture from the page or text selected in a supported viewer.
- **PDF annotation references:** Discover and resolve annotations embedded in PDFs or exposed by supported external annotation systems. Prefer stable annotation identifiers and validate them against document revisions. Navigate to the precise annotation where supported; never silently substitute another annotation or merely open the page while reporting exact success. Annotation authoring and modification are separate optional capabilities.

### Evidence sets and relationships

- Ordered, named sets of references plus optional captions: one troubleshooting report can cite a manual page, Git-pinned code block, photo region, and video interval without duplicating assets.
- Export of those sets to Markdown or other report-friendly formats, respecting sensitivity policies.
- Backlinks, where-used reports, and small relationship graphs **only for references actually known to the system**; no claim to search every note on disk.

### Semantic anchors and revision drift

- **Document revision policy:** Distinguish exact-revision references from references to evolving documents, with explicit revalidation requirements.
- Document section or text-quote anchors in addition to physical page numbers.
- Detect changed revisions or ambiguous text matches and request user review rather than silently choosing a replacement.
- Establish explicit behavior for citations whose content moved, was edited, or no longer exists.

### Portability and multi-machine use

- Metadata-only portable manifests; logical root names and machine-specific mappings.
- Deterministic import conflict reports; aliases and retired states preserved where supported.
- Later shared registries or collaboration **only** with a separate identity, security, provenance, and concurrent-update design.
- Portability is not file synchronization: referenced files still need to exist on each machine or accessible storage.

### Safe AI / MCP integration

- A small stdio MCP adapter exposing authorized identity, resolution, formatting, and audit queries through the same Rust core.
- Read-only, root-scoped access by default; sensitive paths/content and mutation capabilities require explicit permission.
- Inspect → resolve → act → verify, with distinct no-op/refusal/uncertain outcomes.
- No browser-owned WebSocket bridge unless the product later actually contains browser-owned live state.

### Discovery and ecosystem

- Metadata search, optional tags, and an improved reference picker if users find the registry hard to navigate.
- Additional viewer adapters, export formats, and later Linux protocol integration.
- Full-text search/OCR or cloud services only if they solve a validated problem and have a separate consent/resource/security design.

## 8. Explicit non-goals

The product is **not** intended to become:

- A file mover, folder organizer, duplicate asset store, or automatic file renamer.
- A note authoring application, document-management system, or general-purpose team wiki.
- A replacement for Git, a binary revision-control system, or a cloud synchronizer.
- An AI-only feature requiring an agent to use ordinary links.
- A system that guesses a plausible target after verification fails.
- A generic OS-default launcher for unsupported or quarantined files.

A desktop UI, HTTP server, sync engine, and rich indexing are options, not foundational requirements.

## 9. Design inspiration and what to take from it

These links are research pointers, not feature equivalence claims or inherited implementation contracts.

| Project | Useful idea | Boundary to preserve |
|---|---|---|
| [Hookmark](https://hookproductivity.com/) | One-action, cross-application capture of persistent links | Avoid making the product a macOS-only productivity workflow |
| [DEVONthink](https://www.devontechnologies.com/apps/devonthink) | Stable item URLs and fragment-specific navigation | Avoid ownership by an application library |
| [Obsidian Reference Linker](https://github.com/max-fluff/obsidian-reference-linker) | Link external documents and recognize target changes | Keep core independent of a specific notes app |
| [Zotero](https://www.zotero.org/) | PDF-page references and portable attachment path mapping | Do not become a citation library |
| [fileregister](https://github.com/rhsev/fileregister) / [fileanchor](https://github.com/rhsev/fileanchor) | Reverse lookup, portable identity, relocation diagnostics | Review licensing before reusing any code; don't assume code reuse is allowed |
| [trevor-vaughan/kref](https://github.com/trevor-vaughan/kref) | Scoped agent access, provenance, explicit sharing semantics | Its Git-resident knowledge store solves a different problem |
| [Stitch Slop MCP architecture](https://github.com/StitchSlop/claude-plugin) | A single domain authority, thin MCP adapters, clear failure semantics | Its browser bridge, pairing, and tab orchestration are not needed for a native CLI |

## 10. How we decide what to build

A feature should enter the active roadmap only when it passes most of these questions:

- Does it improve **capture**, **correct reopening**, **diagnosis/recovery**, or trustworthy use of references?
- Can we describe a repeatable engineering workflow that needs it?
- Can it use the existing Rust identity and resolver model rather than introducing another authority?
- Can it fail clearly and preserve source-file ownership, quarantine, and privacy?
- Is it substantially simpler than an equally effective existing integration?
- Can we test the complete outcome without promising a large platform or sync system?

The success signal is not number of integrations or stored records. It is whether someone can confidently reuse a precise reference months later without hunting for the file or opening the wrong thing.

## 11. Early product success criteria

- A PDF-page reference is quicker to capture than manually writing an absolute path and page number.
- A selected code range becomes a copyable, optionally Git-pinned reference with predictable behavior on revision mismatch.
- Moving a logical root does not require editing every pasted reference.
- A broken reference explains its failure and offers a safe, reviewable recovery path.
- Existing asset files are never silently copied, modified, or relocated by the system.

Measure usability and correctness with real manuals/projects first. More ambitious metrics and collaboration features can follow once the product is used outside development tests.

## 12. Decision notes

- **2026-11-04:** The project is early enough for a **clean breaking rename**: delete development-only registry/config data; **no legacy URI support or data migration** is required. This is a development policy, not a promise for future public releases.
- **2026-11-04:** Keep the final product name undecided. `Rootpin` is one candidate, not an approved or cleared name.
- **2026-11-04:** Prioritize small, complete Windows-first workflows before MCP, cloud, knowledge-base features, or a broad UI.
- **Future decision:** When genuine users begin storing long-lived references, explicitly define compatibility and migration guarantees before changing the public identity format.

For the sequencing and release gates, see [`product-roadmap.md`](product-roadmap.md). For implemented technical facts and current APIs, use the repository's `docs/architecture.md`, `docs/contracts/`, and source code rather than this vision document.
