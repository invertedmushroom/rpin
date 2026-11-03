# Architecture Reference

This document describes implemented behavior only. Proposals and unbuilt scope belong in [`docs/plan/`](plan/README.md).

## Current state

`src/main.rs` is a CLI stub that prints the version. No registry, resolver, or handler exists yet.

| Module / path | Responsibility | State authority |
| :--- | :--- | :--- |
| `src/main.rs` | CLI entry point | None |

## Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
