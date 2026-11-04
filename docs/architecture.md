# Architecture Reference

This document describes implemented behavior only. Proposals and unbuilt scope belong in [`docs/plan/`](plan/README.md).

## Current state

`src/main.rs` implements `--version` and `parse <reference>`. `src/reference.rs` parses an opaque `kref:` URI without any filesystem access, canonicalizes its components, and reports typed syntax errors. No registry, resolver, or handler exists yet.

| Module / path | Responsibility | State authority |
| :--- | :--- | :--- |
| `src/main.rs` | CLI entry point and parse command | None |
| `src/reference.rs` | URI parsing, canonicalization and unit tests | None |
| `tests/parse_cli.rs` | CLI output and parse error exit code verification | None |

## Verification

```powershell
rtk cargo fmt --check
rtk cargo clippy --all-targets -- -D warnings
rtk cargo test
```
