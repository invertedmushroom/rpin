# ADR 0002 — Asset identity survives content and location changes

- **Status** Accepted
- **Date** 2026-11-26

## Context

A note can refer to a PDF for years. During that time its owner may annotate it, move its storage folder, or open it through a network share on another machine. Two separately tracked manuals can also contain identical bytes and later receive different edits.

## Decision

Rootpin assigns each asset a random 128-bit ID. The registry records the asset's logical root and relative path. Each machine maps that root to a directory. For standalone files, SHA-256 records the verified contents. Accepting a changed file updates that observation under the same ID. [Reference syntax](../contracts/reference-syntax.md) and [resolution and verification](../contracts/resolve-json.md)

## Alternatives considered

- A path makes a link easy to construct, but moving a folder or switching from a drive path to a share would break links already pasted into notes.
- A content digest identifies an exact version. Using it as the asset ID would give an annotated PDF a new identity on every save and collapse separately tracked byte-identical copies into one asset.

## Consequences

Reconnecting a moved root can restore every link under it with one explicit remap. A second machine needs the registry records and its own root mapping, which the manifest workflow supports. For a changed standalone file, the user decides whether to accept its new contents. A fingerprint alone cannot choose between identical relocation candidates, so repair requires a unique verified match. [Registry invariants](../invariants.md)
