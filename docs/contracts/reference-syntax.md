# Reference syntax contract v1

- **Status:** Implemented for parsing and canonical formatting in `src/reference.rs`.
- **Scope:** `rpin parse` validates syntax only; it never accesses a registry, filesystem, or opening handler.
- **Compatibility:** Tests cover the rewritten URI forms produced by Logseq and Windows `ShellExecute`. Desktop click results are recorded in the [Windows app observations](../plan/product-roadmap.md#windows-application-compatibility).

## Grammar

Canonical output form:

```text
rpin:<asset>[@<revision>][/<member>...][#<fragment>]
```

Accepted input forms:

```text
rpin:<asset>[@<revision>][/<member>...][#<fragment>]
rpin://<asset>[@<revision>][/][#<fragment>]
rpin://<asset>[@<revision>]/<member>[/<member>...][#<fragment>]
```

- Scheme: canonical output is always the opaque URI `rpin:` (lowercase). Input also accepts `rpin://` because Logseq's `mldoc` parser (`string_of_url`) rewrites `[label](rpin:okuma-svc#page=142)` to `rpin://okuma-svc#page=142`, and Windows `ShellExecute` (`UrlCanonicalizeW`) canonicalizes an authority URI with an empty path to `rpin://okuma-svc/#page=142` (or `rpin://okuma-svc/`). When `rpin://` is present and no member segments follow, a single empty root slash before `#` or end-of-string is stripped during parsing. In opaque `rpin:` URIs, trailing or empty slashes (`rpin:x/`, `rpin:x/#page=1`) remain invalid.
- Asset alias: 1–64 ASCII characters, `[a-z][a-z0-9_-]{0,63}`. Once assigned in the registry, an alias is immutable and never reassigned to a different asset.
- Asset ID: 128 random bits encoded as 26 Crockford Base32 characters (`130` bits of capacity; two unused high bits constrain the first symbol to `0`–`7`, with remaining symbols from `0123456789ABCDEFGHJKMNPQRSTVWXYZ`). Input may be lowercase; output is uppercase. An asset ID carries no time ordering and is not a content hash.
- Revision: `@` followed by 7–64 ASCII hexadecimal characters, canonicalized to lowercase. Full immutable Git commit IDs should be emitted by capture/resolution; the parser cannot establish whether a short revision is unambiguous.
- Members: slash-separated, nonempty filename segments after the asset and optional revision. Do not use `.` or `..`. Member text is percent-encoded per UTF-8 byte when the byte is not in `[A-Za-z0-9._~-]`. Hex letters in output encoding are uppercase. Percent-decoding happens once; a raw `+` is rejected, and a percent-encoded `%2B` is a literal plus.
- Fragment: optional, exactly one of the selectors in the table below. Repeated `#`, combined selectors, and empty fragments are rejected.
- Total reference length, including the scheme prefix: at most 4096 UTF-8 bytes. Member segment length after decoding: at most 255 UTF-8 bytes.

## Fragment selectors

| Selector | Standard alignment | Interpretation | Conditions |
| --- | --- | --- | --- |
| `page=N` | RFC 8118 / PDF Open Parameters | Physical PDF page (1-based) | Positive `u32`. Capture and resolution count physical pages in the PDF page tree. A missing page or unreadable tree returns `missing_file` (22) before clipboard delivery or launch. |
| `Lx` | RFC 5147-aligned line selector | Single line | Positive `u32` |
| `Lx-Ly` | RFC 5147-aligned line range | Inclusive 1-based line range | Positive `u32`, `y >= x`; both numbers have an `L` prefix |
| `t=s` / `t=npt:s` | W3C Media Fragments URI 1.0 | Start timestamp in Normal Play Time | Non-negative seconds (`125.5`), `mm:ss[.mmm]`, or `hh:mm:ss[.mmm]` (`mm, ss < 60`), at most 3 fractional digits; canonicalized to seconds (`#t=134`) |
| `t=s,e` / `t=npt:s,e` | W3C Media Fragments URI 1.0 | Bounded time range | End greater than start; both `s` and `e` accept seconds, `mm:ss`, or `hh:mm:ss` |
| `xywh=x,y,w,h` / `xywh=pixel:x,y,w,h` | W3C Media Fragments URI 1.0 | Image region in oriented pixels | Non-negative `x` and `y`, positive `w` and `h`, all `u32`; canonicalized to `#xywh=x,y,w,h` |
| `annot=v1.<page>.<digest>` | Rootpin | Saved PDF markup annotation | Physical page and SHA-256 annotation fingerprint. Capture and resolution require one matching mark on that page. Missing or ambiguous matches return `missing_file` (22). Opening selects the mark in SumatraPDF for Rootpin and otherwise shows its page in the available PDF viewer. |

For a v1 annotation, the digest covers its PDF subtype and its nonempty embedded name (/NM). An unnamed mark uses the subtype, raw PDF rectangle and creation date when present. Page moves and changes to these identifying fields can invalidate a link. The whole-file fingerprint is verified separately.

For an unpinned standalone PDF, Rootpin checks the selected mark and computes the revision fingerprint from the same bytes. A unique match in a changed revision allows the Windows handler to offer **Accept and retry** and identify the matched page. A missing page, unreadable document, or missing or ambiguous mark ends the operation with a typed error and preserves the recorded fingerprint. Acceptance still checks the path and both fingerprints before retrying.

No whitespace, signs, exponent notation, `NaN`, or `Infinity` is allowed in numeric fragments. Timestamp canonicalization strips optional `npt:`, converts `mm:ss` / `hh:mm:ss` to seconds, and trims leading zeros and trailing fractional zeros. Spatial canonicalization strips optional `pixel:`. Overflow is rejected.

Other annotation ID formats and the reserved `page=label:...`, W3C `xywh=percent:...` / `xywh=pct:...`, and W3C `t=smpte:...` / `t=clock:...` selectors and other unknown selectors return `unsupported_fragment` (`11`) rather than silently falling back to page 1 or whole-file views. Selector syntax beginning with a known prefix (`page=`, `L`, `t=`, `xywh=`, `annot=`) but containing invalid values returns `invalid_reference` (`10`).

## Intra-repo vs. external linking policy

- **Intra-repository files:** Use standard relative Markdown paths (`./src/registry.rs`, `../contracts/resolve-json.md`) for code and documentation tracked inside the same Git repository. Relative paths preserve Git branch/worktree isolation, work directly with static link checkers and agent file tools, and carry immediate path semantics without an extra resolver call.
- **Repository boundary & external documented information (ISO 55001 Clause 7.5):** Use `rpin:` URIs at the repository boundary for external or binary engineering assets (service manuals, scanned schematics, truth-table matrices, equipment photos, troubleshooting videos, PLC backups, and cross-drive archives).
- **Descriptive link text + human aliases:** Always pair `rpin:` URIs with descriptive Markdown link text (`[4194-E P-209 — SFM276/SFM277 Logic Table Control](rpin:okuma-plc#page=18)`) rather than naked random IDs or mutable URI path slugs. Use `#page=N` strictly for the 1-based physical PDF page and place printed publication page numbers or section titles in the Markdown link label.

## Portable member filenames

Decoded member segments must be valid UTF-8 and must not:

- equal `.` or `..`, be empty, or end with a dot or space;
- contain control characters or any of `/ \ : * ? " < > |`;
- use a Windows device basename (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, `COM¹`–`COM³`, `LPT¹`–`LPT³`), case-insensitively, with or without an extension. Spaces before the first extension separator do not make a device basename valid.

Windows reserves the superscript digits `¹`, `²`, and `³` in COM/LPT device names ([Windows filename rules](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file#naming-conventions)).

Names that cannot be represented this way should be registered as standalone assets instead of folder members. At resolution time, `src/registry.rs` checks symlink containment and compares Unicode NFC spellings. Windows also accepts a unique case-insensitive match.

## Canonicalization and error codes

`rpin parse <ref>` prints a single canonical opaque URI (`rpin:...`) to stdout and exits 0. It normalizes `rpin://` authority forms, ID/revision case, percent-hex case, numeric zeros, and timestamps.

On failure across `parse`, `resolve`, `of`, `audit`, `repair`, `revalidate`, `relink`, `open`, and protocol registration commands, `rpin` prints `<kind>: <detail>` to stderr and returns a stable exit code:

| Kind | Exit code | Stage | Meaning |
| --- | --- | --- | --- |
| `usage_error` | 2 | CLI option parsing | Unknown option or missing option argument. The diagnostic identifies the argument. A command with the wrong number of operands can also print usage and exit 2. |
| `invalid_reference` | 10 | parse / cli | Malformed scheme, identity, path, revision, selector, or command constraint |
| `unsupported_fragment` | 11 | parse / open | Unknown, reserved (`page=label:...`), or media-mismatched fragment selector |
| `unknown_asset` | 20 | resolve | Asset alias, ID, or reverse-lookup path does not exist in the registry |
| `unmapped_root` | 21 | resolve | Storage root is unmapped or its mapped directory is missing |
| `missing_file` | 22 | resolve / capture | Registered file/member is missing, escapes root, or fails SHA-256 verification. An unpinned standalone fingerprint mismatch names the file and gives the asset-specific `rpin revalidate` command. |
| `ambiguous_relocation` | 23 | relink / repair | Several available paths match one asset, several assets propose the same destination in a batch, or another asset claims the destination before the update |
| `ambiguous_asset` | 24 | of / add / capture | Multiple IDs claim the target path across storage roots, or several equally close registered directories qualify for a folder-member lookup |
| `handler_unavailable` | 30 | open | Required viewer or protocol handler binary is unavailable |
| `policy_denied` | 31 | open / protocol | Operation denied by asset policy or foreign protocol handler ownership guard |
| `storage_error` | 40 | registry / manifest | SQLite operation failed, a stored record could not be decoded, or a registry or manifest file could not be accessed for the requested operation. The detail identifies the failure. |

`rpin-open` returns the same codes and writes the same line to stderr when it has one. It also appends the error to `rpin-open.log` beside the registry and shows a Windows warning dialog or a Linux desktop notification (`notify-send`).

An invalid settings file returns one of these kinds before any registry is opened. The kinds and messages are listed in [`settings.md`](settings.md).

A command-line argument that is not valid Unicode, such as a file name with invalid UTF-8 bytes, returns `invalid_reference` (10) from both programs before any registry access.

An unpinned standalone fingerprint mismatch in `rpin-open` or `rpin capture --confirm-changes` offers **Accept and retry** or **Cancel** on Windows and in a Linux graphical session with KDialog. Approval applies to the displayed path and observed version of that asset. The handler retries the original capture or open through its usual verification and policy checks. Dismissing the dialog ends the action before launch or clipboard delivery. Ordinary CLI captures report the error for explicit revalidation.

## Examples

Canonical references:

```text
rpin:okuma-svc#page=142
rpin:machine-17-ladder@3f2a1c7#L220-L246
rpin:repair-2026-10-photos/038.jpg
rpin:training-video#t=125,175
rpin:repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200
```

Accepted non-canonical inputs that normalize to the examples above:

```text
rpin://okuma-svc#page=142
rpin://okuma-svc/#page=142
rpin://repair-2026-10-photos/%C5%BEica%20A.jpg#xywh=10,20,300,200
```

Invalid examples include `rpin://`, `rpin:x/`, `rpin:x/#page=1`, `rpin:x/../secret`, `rpin:x/a%2Fb`, `rpin:x/CON.txt`, `rpin:x#page=0`, and `rpin:x#L220-L219`.
