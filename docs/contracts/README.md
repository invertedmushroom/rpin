# Contracts

This directory contains stability and behavioral contracts for subsystem seams.

## Current Contracts

- [`reference-syntax.md`](reference-syntax.md): implemented URI parsing, `kref://` protocol compatibility, canonical formatting, and error exit codes.
- [`resolve-json.md`](resolve-json.md): versioned JSON schema (`schema_version: 1`) for `kref resolve` and `kref open --dry-run`.

## How To Use

- Treat contracts as behavior across module seams, not line-by-line implementation notes.
- When semantics change, update the contract first or in the same change.
- Link [`docs/invariants.md`](../invariants.md) entries and tests back to the relevant contract section.
- Keep implemented behavior, required invariants, and future proposals distinct.
