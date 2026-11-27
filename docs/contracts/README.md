# Contracts

This directory contains stability and behavioral contracts for subsystem seams.

## Current Contracts

- [`reference-syntax.md`](reference-syntax.md): implemented URI parsing, legacy `kref:` scheme rejection, canonical formatting, and error exit codes.
- [`resolve-json.md`](resolve-json.md): versioned JSON schema (`schema_version: 1`) for `rpin resolve` and `rpin open --dry-run`.
- [`settings.md`](settings.md): the settings file's location, keys, precedence against the environment, and errors.

## How To Use

- Treat contracts as behavior across module seams, not line-by-line implementation notes.
- When semantics change, update the contract first or in the same change.
- Link [`docs/invariants.md`](../invariants.md) entries and tests back to the relevant contract section.
- Keep implemented behavior, required invariants, and future proposals distinct.
