# Repository Agent Instructions

## 1. Canonical Sources of Truth (Tier 3 Cold Memory)

Read the smallest authoritative source that resolves the uncertainty: code for implementation questions, contracts and invariants for behavior, the architecture map for structure, ADRs for past decisions.

- [`docs/architecture.md`](docs/architecture.md) — Current implemented architecture: module & seam map, state authority boundaries, and verification commands. Kept technical, dense, and current. Start structural work here.
- [`docs/invariants.md`](docs/invariants.md) — System invariants (`@MODULE -> !INVARIANT`), load-bearing rationale (rejected simplifications), and operational symptom-cause-fix matrices.
- [`docs/contracts/`](docs/contracts/README.md) — Stability and behavioral contracts across subsystem seams.
- [`docs/adr/`](docs/adr/README.md) — Architectural Decision Records for hard-to-reverse choices.

Do not rely on chat history alone when a contract, invariant, or test can establish the fact. Update the corresponding contract or invariant entry in the same change that alters behavior.

---

## 2. Domain Boundaries

- `rpin` owns asset identity and reference resolution. Note applications are views. When a feature needs per-application code, keep that code a thin adapter over `rpin resolve`.
- Asset files are read-only to `rpin`. Registry commands record observations about files and never move, rename, or rewrite the files themselves.
- For SQLite schema changes, follow the [pre-release registry decision](docs/architecture.md#local-registry-schema).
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

## 4. Skill routing

Use the installed skill that matches the task. Check project-specific claims against the owning source.

| Task | Skill | Project evidence |
| --- | --- | --- |
| Multi-step reasoning or planning | [sot-paradigm-router](.agents/skills/sot-paradigm-router/SKILL.md) | Owning contract or implementation |
| Explain existing behavior, trace a feature, or assess change impact | [codebase-map](.agents/skills/codebase-map/SKILL.md) | [Architecture](docs/architecture.md) |
| Design a module or seam, clarify ownership, or evaluate a hard-to-reverse decision | [system-architect-atam](.agents/skills/system-architect-atam/SKILL.md) | [Architecture](docs/architecture.md), [invariants](docs/invariants.md), [ADRs](docs/adr/README.md) |
| Inspect Rust crate behavior, feature flags, or callback bounds | [rust-source-inspection](.agents/skills/rust-source-inspection/SKILL.md) | Resolved crate source from `cargo metadata` |
| Design tests around public behavior | [tdd](.agents/skills/tdd/SKILL.md) | [Contracts](docs/contracts/README.md) and the focused tests below |
| Implement a complex algorithm or refactor across modules | [cmcts-solver](.agents/skills/cmcts-solver/SKILL.md) | [Contracts](docs/contracts/README.md), [invariants](docs/invariants.md) |
| Diagnose a bug, failed test, or performance regression | [grounded-prm-debugger](.agents/skills/grounded-prm-debugger/SKILL.md) | Reproduction and [invariants](docs/invariants.md) |
| Search by syntax or apply a repeated transformation | [ast-grep](.agents/skills/ast-grep/SKILL.md) | Matched source and its tests |
| Resolve Windows shell, quoting, encoding, or path issues | [windows-shell](.agents/skills/windows-shell/SKILL.md) | Failing command and receiving program |
| Review a PR or branch diff | [review-tribunal-orchestrator](.agents/skills/review-tribunal-orchestrator/SKILL.md) | [Invariants](docs/invariants.md), [recorded decisions](docs/adr/README.md) |
| Diagram a software flow or system structure | [diagram-design](.agents/skills/diagram-design/SKILL.md) | [Architecture](docs/architecture.md) and the source behind each connection |
| Write or revise reader-facing documentation | [verified-docs](.agents/skills/verified-docs/SKILL.md) | [Documentation index](README.md#documentation) |

## 5. Execution guardrails

- Keep interfaces small at real seams. Inline a layer when deleting it removes complexity without pushing its responsibilities into callers.
- Preserve observable behavior when simplifying code. Check the [load-bearing rationale](docs/invariants.md#load-bearing-rationale-rejected-simplifications) before removing a guard.
- Reproduce a reported defect with a focused executable check. Use the same check to verify the fix.
- Keep transient prototype state in memory.
- Start each delegated agent with a fresh context containing only the brief, artifact, and owning contract.

---

## 6. Verification

| Change | Owning contract | Focused regression coverage |
| --- | --- | --- |
| [Capture](src/capture.rs) or [clipboard delivery](src/application.rs) | [Capture and history JSON](docs/contracts/resolve-json.md) | [History failure rolls back registration, clipboard failure preserves history](tests/audit_and_repair_cli.rs), [Git pins and the unpinned fingerprint](tests/capture_and_git_cli.rs) |
| [File resolution](src/registry/resolve.rs) or [launch planning](src/opener.rs) | [Quarantine and file policy](docs/invariants.md) | [Folder-member policy across roots and reveal-only opening](tests/registry_and_open_cli.rs) |
| [Windows registration](src/protocol/registration.rs) | [Protocol and Explorer ownership](docs/invariants.md) | [Protocol reinstall](tests/registry_and_open_cli.rs), [foreign handlers and Explorer rollback](tests/audit_and_repair_cli.rs) |
| [Settings lookup](src/settings.rs) | [Settings file](docs/contracts/settings.md) | [Precedence, validation and the windowless handler](tests/settings_cli.rs) |

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
