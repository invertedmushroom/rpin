# Architectural Decision Records

Consequential architectural decisions are recorded here so their context and rejected alternatives are preserved.

Create an ADR only when all three conditions hold:
1. **Hard to reverse**
2. **Surprising without context**
3. **The result of a genuine trade-off**

## Index

- [`0000-adr-template.md`](0000-adr-template.md): template for new ADRs.
- [`0001-os-level-reference-service.md`](0001-os-level-reference-service.md): `rpin` is an application-independent registry and resolver, written in Rust.
- [`0002-user-settings-file.md`](0002-user-settings-file.md): path settings can live in a TOML settings file that both programs read, with the environment taking precedence.
- [Asset identity survives content and location changes](0002-asset-identity.md) records why IDs, locations, and content fingerprints have separate roles.
