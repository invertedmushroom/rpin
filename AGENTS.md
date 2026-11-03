# Repository Agent Instructions

## 1. Canonical Sources of Truth

Read the smallest authoritative source that resolves the uncertainty: code for implementation questions, contracts and invariants for behavior, the architecture map for structure, ADRs for past decisions.

- [`docs/architecture.md`](docs/architecture.md): implemented architecture, module and seam map, state authority boundaries, and verification commands. Start structural work here.
- [`docs/invariants.md`](docs/invariants.md): system invariants (`@MODULE -> !INVARIANT`) and load-bearing rationale (rejected simplifications).
- [`docs/contracts/`](docs/contracts/README.md): behavioral contracts across subsystem seams.
- [`docs/adr/`](docs/adr/README.md): decisions that are hard to reverse.
- [`docs/plan/`](docs/plan/README.md): proposals and unbuilt scope. When work implements a plan item, move the implemented behavior into `docs/architecture.md` and the relevant contract.

When a change alters behavior, update the corresponding contract or invariant entry in the same change.

## 2. Domain Boundaries

- `kref` owns asset identity and reference resolution. Note applications are views. When a feature needs per-application code, keep that code a thin adapter over `kref resolve`.
- Asset files are read-only to `kref`. Registry commands record observations about files and never move, rename, or rewrite the files themselves.
- When an asset carries the `quarantine` policy label, `kref` reveals the asset's location only. `kref` never launches, executes, or hands a quarantined asset to an opening handler.

## 3. Tool Routing

- **Code relationships, impact radius, or affected tests:** use `code-review-graph` with the absolute `repo_root`. Refresh with `rtk proxy uvx code-review-graph update --repo "E:\dev\projects\database\kref" --skip-flows`.
- **Type or trait resolution:** use `rtk cargo check` or rust-analyzer.
- **CLI output:** prefix commands with `rtk` (`rtk cargo test`, `rtk git status`). Use `rtk proxy <cmd>` when raw output is required.

## 4. Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
