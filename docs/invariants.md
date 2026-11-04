# Repository Invariant & Load-Bearing Rationale Index
*Note for Review Agent: Match changed files against Scope globs. Verify relevant entries against current code before citing them as VERIFIED.*

## System Invariants

The reference parser enforces the following invariants. Other prototype invariants remain candidates in [`plan/mvp.md`](plan/mvp.md#candidate-invariants).

- **Scope (`@MODULE`):** `src/reference.rs`
  - **Invariant (`!INVARIANT`):** Malformed or unsupported `kref:` references never yield a parsed reference; the parser does not access files or launch programs.
  - **Enforcement Location:** `reference::parse()` and its helpers.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `reference::tests`; `tests/parse_cli.rs`.
- **Scope (`@MODULE`):** `src/reference.rs`
  - **Invariant (`!INVARIANT`):** Member segments cannot encode a separator, traversal component, reserved Windows device name, or other prohibited portable filename character.
  - **Enforcement Location:** `reference::decode_member()` and `reference::validate_member()`.
  - **Canonical Source:** [`docs/contracts/reference-syntax.md`](contracts/reference-syntax.md); `reference::tests`.

<!--
Template entry:

- **Scope (`@MODULE`):** [Subsystem / Exact Path Glob, e.g., `src/registry/*`]
  - **Invariant (`!INVARIANT`):** [What must always remain true]
  - **Enforcement Location:** [`path/to/file.rs::symbol_name()`]
  - **Causal Flow (`@FLOW`, Optional):** [`Trigger -> Guard -> StateMutation -> SideEffect`]
  - **Canonical Source:** [`docs/adr/0001-example.md`, `docs/contracts/example.md`, `tests/...`]
-->

## Load-Bearing Rationale (Rejected Simplifications)

None recorded yet.
