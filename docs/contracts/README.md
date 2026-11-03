# Contracts

This directory contains stability and behavioral contracts for subsystem seams.

## Current Contracts

None yet. The first contracts are expected to cover reference syntax and the `kref resolve` output format, because external adapters depend on both.

## How To Use

- Treat contracts as behavior across module seams, not line-by-line implementation notes.
- When semantics change, update the contract first or in the same change.
- Link [`docs/invariants.md`](../invariants.md) entries and tests back to the relevant contract section.
- Keep implemented behavior, required invariants, and future proposals distinct.
