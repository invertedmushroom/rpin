# Repository Agent Instructions

## 1. Canonical Sources of Truth

Read the smallest authoritative source that resolves the uncertainty: code for implementation questions, contracts and invariants for behavior, the architecture map for structure, ADRs for past decisions.

- [`docs/architecture.md`](docs/architecture.md) — Current implemented architecture: module & seam map, state authority boundaries, and verification commands. Kept technical, dense, and current. Start structural work here.
- [`docs/invariants.md`](docs/invariants.md) — System invariants (`@MODULE -> !INVARIANT`) and load-bearing rationale (rejected simplifications).
- [`docs/contracts/`](docs/contracts/README.md) — Stability and behavioral contracts across subsystem seams.
- [`docs/adr/`](docs/adr/README.md) — Architectural Decision Records for hard-to-reverse choices.
- [`docs/plan/`](docs/plan/README.md) — Proposals and unbuilt scope. When work implements a plan item, move the implemented behavior into `docs/architecture.md` and the relevant contract.

Do not rely on chat history alone when a contract, invariant, or test can establish the fact. Update the corresponding contract or invariant entry in the same change that alters behavior.

---

## 2. Domain Boundaries

- `rpin` owns asset identity and reference resolution. Note applications are views. When a feature needs per-application code, keep that code a thin adapter over `rpin resolve`.
- Asset files are read-only to `rpin`. Registry commands record observations about files and never move, rename, or rewrite the files themselves.
- When an asset has the `quarantine` attribute set, `rpin` reveals the asset's location only. `rpin` never launches, executes, or hands a quarantined asset to an opening handler.
- References arrive from untrusted sources (the OS protocol handler, pasted notes). When a reference fails to parse or resolve, `rpin` reports a typed error and launches nothing.

---

## 3. Structural Tool Routing & Context Retrieval

Select retrieval tools by the question being answered, and retrieve the smallest evidence set capable of resolving consequential uncertainty:

- **Code relationships, impact radius, or affected tests → `code-review-graph`:**
  - On Windows, always pass the absolute `repo_root` parameter to MCP tool calls.
  - **Fast structural refresh (routine edits):** `rtk proxy uvx code-review-graph update --repo "<ABSOLUTE_REPO_ROOT>" --skip-flows`
  - **Full flow & community refresh:** When a consequential decision depends on multi-hop execution flows or community boundaries and the derived data is stale, omit `--skip-flows` (`rtk proxy uvx code-review-graph update --repo "<ABSOLUTE_REPO_ROOT>"`) to recompute that data.
  - Check both symbol freshness and flow freshness before trusting flow queries; an unindexed symbol or skipped flow pass is not proof that no caller or execution path exists.
- **Structure of large or unfamiliar files → `ast-grep outline` (`sg outline`):**
  - Before first use, check `ast-grep outline --help`. If `outline` is unavailable, use `rg`, LSP document symbols, or focused file reads.
  - For small files, read the source directly when cheaper than outlining.
  - Use `ast-grep outline <file>` (defaults to `--items structure --view digest`) to inspect a candidate file's items, members, and line numbers before reading it in full.
  - Use `ast-grep outline <dir> --items exports` to scan a subtree's public surface, or `--match <Symbol> --view expanded` to zoom into a specific type/class.
- **Syntax shapes, boundary checks, or codemods across files → `ast-grep run` / `scan` (`sg`):**
  - Match AST patterns across implementations where text search (`rg`) is too noisy.
- **Ambiguous symbol/trait resolution → Compiler / LSP (`rtk cargo check`, `tsc`, etc.):**
  - Neither `code-review-graph` nor `ast-grep outline` resolves types or trait dispatch; use compiler diagnostics or LSP when static structure is ambiguous.
- **Noisy CLI output → `rtk` (Rust Token Killer):**
  - Prefix CLI commands with `rtk` (`rtk git status`, `rtk cargo test`). Use `rtk proxy <cmd>` when raw machine-readable output is required.

Treat extracted structure as navigation evidence, not proof of runtime behavior.

---

## 4. Design, Review & Anti-Smell Discipline

- **Deep Modules (`codebase-design`):** Design deep modules (significant domain behavior behind a small, simple interface at a real seam). Apply the **Deletion Test** to new wrappers/helpers: if deleting a layer removes complexity rather than duplicating it across callers, inline it.
- **No Relocated Complexity (`code-simplification`):** Refactors must reduce the number of concepts a reader holds in mind, not merely move branches across more files.
- **Decision & Invariant Review (`decision-pr-review`):** Audit diffs across three independent dimensions—_Decision Gaps_, _Implementation Defects_, and _Verification Gaps_—while checking [`docs/invariants.md`](docs/invariants.md) and the Fowler/Ousterhout code-smell baseline.
- **Prototype scope** During prototyping, keep transient status in memory. For disposable local development data, prefer one current schema and a development reset over supporting intermediate schemas. Add migrations when existing data must survive schema changes. Require explicit approval before resetting existing data.


---

## 5. Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
