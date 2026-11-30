# ADR 0001: An application-independent reference service

- **Status:** Accepted
- **Date:** 2026-11-04

## Context

Technical material is spread across manuals, source code, PLC programs, photographs, videos, map data, and machine backups. The same manual page or photo is needed from troubleshooting notes, customer reports, training documents, and AI agents. Copying material into each consumer creates drift and duplicates storage. Note applications such as Logseq and Obsidian can reference external files through plugins, but each application then becomes the authority over references, and changing applications strands those references.

## Decision

1. `rpin` (Rootpin) is a standalone registry and resolver. `rpin` is the authority over asset identity, current location, metadata, and policy attributes. Note applications, editors, and agents are consumers.
2. References are plain-text `rpin:` URIs. A consumer integrates through the OS protocol handler (a clickable link), the `rpin` CLI, or later a local HTTP or MCP interface. Any per-application plugin stays a thin adapter over these interfaces.
3. Rootpin ships native Rust executables. The console CLI and the windowless desktop launcher share the resolver.
4. The name `rpin` (originally prototyped as `kref`) is both the URI scheme and the CLI command.

## Rejected Alternatives

1. **Extend Logseq or Obsidian through plugins:** Existing plugins (Import Code, External File Embed and Link) already show external references work. Plugin-owned references depend on the host application's plugin API and data format, so the next note application would become another silo.
2. **Python, reusing the `yandex` maintenance catalogue code:** Faster to iterate and the catalogue already uses SQLite FTS5. Every link click would pay interpreter startup, and Windows protocol handlers would need a Python environment. The catalogue remains a data source for `rpin`, not its implementation.
3. **Nextcloud or another platform as the authority:** Nextcloud provides sharing and collaborative editing, not fragment-level references. Nextcloud also states that its Context Chat AI integration is not constrained by all File Access Control rules. Collaboration remains a separate layer that `rpin` can reference.

## Consequences

- **Positive:** References survive changes of note application and file moves. One resolver serves notes, READMEs, issues, reports, and agents.
- **Negative / Trade-offs:** `rpin` must build its own capture integrations (Explorer, VS Code, PDF viewers) instead of inheriting them from a note application. Inline previews need a local HTTP endpoint or per-application adapters. Rust iteration is slower than Python for early experiments.
- **Invariants Established:** Enforced invariants are tracked in [`docs/invariants.md`](../invariants.md).

## File-manager integration

Dolphin registers its service menu through an explicit `dolphin` target. The desktop session can host several file managers, so the target is the file manager the user selected. The native menu invokes `rpin-open capture` and shares the registry and clipboard workflow with other capture entry points.

KIO applies MIME filtering to the whole service-menu file. Track Folder uses a directory-only file that joins the same Rootpin submenu. Reinstall can reuse the copy menu from an earlier release. Linux uses KDialog for desktop prompts and delegates registration and fingerprint acceptance to the shared workflows.

The Linux Track Folder fields can use an optional Qt Widgets helper installed beside `rpin-open`. The helper collects the name and tags in one tab-navigable form. A separate CMake build keeps Qt optional for Cargo installs. An absent helper selects the KDialog field prompts, and KDialog also supplies the folder picker and changed-file confirmation.

## Windows per-user installation

The MSI owns both executables under the same user-local Programs directory. Give the protocol and Explorer actions separate feature selections. Preserve those selections on upgrade and keep asset data outside the install directory. Apply the selections with the Rust registration rules in one HKCU transaction. Windows Installer can roll back a later file or feature failure using the registration changes recorded for that installation.

## Arch Linux packages

One PKGBUILD produces `rpin` for the Rust binaries and URI handler, and `rpin-dolphin` for the KIO menus and Qt Track Folder form. The Dolphin package depends on the matching core version. The split keeps Qt, Dolphin, and KDialog optional for users who only need the core. The split build needs Qt even when only the core package will be installed.

Pacman owns the system files. The system desktop entry advertises the handler, and the desktop session controls the default through its usual MIME association. Users switching from Cargo unregister any entries they wish to replace while the original executable is still installed. This preserves hand-edited service menus and keeps default-handler preferences under user control. Both install methods share the same desktop entry and service menu templates so the actions stay consistent.
