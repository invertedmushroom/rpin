# Contracts

This directory contains stability and behavioral contracts for subsystem seams.

## Current Contracts

- [`reference-syntax.md`](reference-syntax.md): implemented URI parsing, formatting and parse error exit codes.

A separate `kref resolve` JSON contract remains planned, because external adapters depend on it.

## How To Use

- Treat contracts as behavior across module seams, not line-by-line implementation notes.
- When semantics change, update the contract first or in the same change.
- Link [`docs/invariants.md`](../invariants.md) entries and tests back to the relevant contract section.
- Keep implemented behavior, required invariants, and future proposals distinct.
