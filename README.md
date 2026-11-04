# kref

A file exists in one authoritative location. Its contents, metadata, and relationships are reusable from anywhere.

`kref` is a small OS-level registry and resolver for references to files and fragments of files. It is not tied to any note application:

```text
kref:okuma-svc#page=142                 a page of a PDF manual
kref:machine-17-ladder@3f2a1c#L220-L246  lines of a program at a Git revision
kref:repair-2026-10-photos/038.jpg       one photo in a job folder
kref:training-video#t=125,175            a time range in a video
```

A reference can be pasted into Logseq, Obsidian, a README, an issue, or a report. When a user clicks the reference, `kref` resolves the reference to the file's current location and opens the appropriate program (VS Code, a PDF viewer, a media player) at the referenced fragment.

## Status

Prototype. `kref parse <reference>` validates and canonicalizes a reference, but no registry, resolver, or opening handler exists yet. The planned scope is in [`docs/plan/mvp.md`](docs/plan/mvp.md).

## Documentation

- [`docs/architecture.md`](docs/architecture.md): implemented architecture.
- [`docs/invariants.md`](docs/invariants.md): system invariants and load-bearing rationale.
- [`docs/contracts/`](docs/contracts/README.md): behavioral contracts across seams.
- [`docs/adr/`](docs/adr/README.md): architectural decision records.
- [`docs/plan/`](docs/plan/README.md): proposals and unbuilt scope.
