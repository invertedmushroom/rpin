# Reference syntax contract v1

- **Status:** Implemented for parsing and canonical formatting in `src/reference.rs`.
- **Scope:** `kref parse` validates syntax only; it never accesses a registry, filesystem, or opening handler.
- **Compatibility:** This contract governs the references emitted by the CLI and later adapters. The behavior of real note applications and Windows protocol invocation is **not** verified yet.

## Grammar

```text
kref:<asset>[@<revision>][/<member>...][#<fragment>]
```

- Scheme: exactly `kref:` (lowercase), an **opaque** URI. `kref://` is rejected pending the protocol spike.
- Asset alias: 1–64 ASCII characters, `[a-z][a-z0-9_-]{0,63}`. Alias comparison/collision policy belongs to the future registry.
- Asset ID: exactly 26 Crockford Base32 characters encoding 128 bits. First symbol is `0`–`7`; remaining symbols are from `0123456789ABCDEFGHJKMNPQRSTVWXYZ`. Input may be lowercase; output is uppercase. An asset ID is not a content hash.
- Revision: `@` followed by 7–64 ASCII hexadecimal characters, canonicalized to lowercase. Full immutable Git commit IDs should be emitted by capture/resolution; the parser cannot establish whether a short revision is unambiguous.
- Members: slash-separated, nonempty filename segments after the asset and optional revision. Do not use `.` or `..`. Member text is percent-encoded per UTF-8 byte when the byte is not in `[A-Za-z0-9._~-]`. Hex letters in output encoding are uppercase. Percent-decoding happens once; a raw `+` is rejected, and a percent-encoded `%2B` is a literal plus.
- Fragment: optional, exactly one of the selectors in the table below. Repeated `#`, combined selectors, and empty fragments are rejected.
- Total reference length, including `kref:`: at most 4096 UTF-8 bytes. Member segment length after decoding: at most 255 UTF-8 bytes.

## Fragment selectors

| Selector | Interpretation | Conditions |
| --- | --- | --- |
| `page=N` | Physical PDF page (1-based) | Positive `u32` |
| `Lx` | Single line | Positive `u32` |
| `Lx-Ly` | Inclusive 1-based line range | Positive `u32`, `y >= x`; both numbers have an `L` prefix |
| `t=s` | Start timestamp in seconds | Non-negative decimal, at most 3 fractional digits |
| `t=s,e` | Bounded time range | End greater than start |
| `xywh=x,y,w,h` | Image region in pixels | Non-negative `x` and `y`, positive `w` and `h`, all `u32` |

No whitespace, signs, exponent notation, `NaN`, or `Infinity` is allowed in numeric fragments. Timestamp canonicalization trims leading zeros and trailing fractional zeros. Overflow is rejected.

The reserved `page=label:...` selector and other unknown selectors return `unsupported_fragment` rather than silently falling back to page 1. Selector syntax beginning with a known prefix but containing invalid values returns `invalid_reference`.

## Portable member filenames

Decoded member segments must be valid UTF-8 and must not:

- equal `.` or `..`, be empty, or end with a dot or space;
- contain control characters or any of `/ \\ : * ? " < > |`;
- use a Windows device basename (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, `COM¹`–`COM³`, `LPT¹`–`LPT³`), case-insensitively, with or without an extension. Spaces before the first extension separator do not make a device basename valid.

Windows reserves the superscript digits `¹`, `²`, and `³` in COM/LPT device names ([Windows filename rules](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file#naming-conventions)).

Names that cannot be represented this way should be registered as standalone assets instead of folder members. Unicode NFC/case-insensitive matching and symlink containment must be enforced at **resolution time**; the parser does not inspect the filesystem.

## Canonicalization

`kref parse <ref>` prints a single canonical URI to stdout and exits 0. It may normalize ID/revision case, percent-hex case, numeric zeros, and timestamps. It does not expand abbreviated Git commit revisions; that belongs to a future resolver.

On failure it prints `<kind>: <detail>` to stderr and returns a stable exit code:

| Kind | Exit code | Meaning |
| --- | --- | --- |
| `invalid_reference` | 10 | Malformed scheme, identity, path, revision or known selector |
| `unsupported_fragment` | 11 | Unknown or reserved fragment selector |

No viewer or other program is launched by the parser. The full resolver error model is specified in `docs/plan/mvp.md` and is not yet implemented.

## Examples

```text
kref:okuma-svc#page=142
kref:machine-17-ladder@3f2a1c7#L220-L246
kref:repair-2026-10-photos/038.jpg
kref:training-video#t=125,175
kref:repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200
```

Invalid examples include `kref://manual`, `kref:x/../secret`, `kref:x/a%2Fb`, `kref:x/CON.txt`, `kref:x#page=0`, and `kref:x#L220-L219`.

## Unresolved integration questions

Actual Logseq/Obsidian + Windows clicks may pass an authority-style URI (`kref://`) or may rewrite/encode Unicode and fragment markers. Do not relax parsing based on assumptions: capture the exact raw arguments in a disposable protocol-handler spike, document the observed behavior, and revise this contract with tests if necessary.

A future `kref resolve` JSON schema is a **separate** contract. File paths and local root mappings must not leak to AI or remote consumers merely because the local CLI can print them.
