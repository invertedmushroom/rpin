# Windows x64 portable ZIP

Extract both executables to the same directory. From that directory, run `.\rpin.exe install-protocol` to enable link clicks and `.\rpin.exe install-context-menu` to enable Explorer actions. Each command registers the absolute path to the adjacent `rpin-open.exe` for the current user.

To upgrade the ZIP in place, close any running Rootpin commands and replace both executables in the same directory. To move it or switch from Cargo, first run `uninstall-context-menu` and `uninstall-protocol` with the old installation's full path to `rpin.exe` for the integrations you enabled. Then run the install commands from the new directory. To remove the portable installation, unregister it before deleting the extracted files. The SQLite registry and settings are stored separately. [User data locations](../../README.md#configuration)

## Build and test locally

From the checkout, use PowerShell 7 and the Rust x64 MSVC toolchain. Run the test from a non-elevated session.

```powershell
pwsh -File packaging/windows/build-portable.ps1
pwsh -File packaging/windows/test-portable.ps1 target/rpin-windows-x64.zip
```

The portable build links the C runtime statically and prints the archive's SHA-256. The test extracts into a path with spaces, verifies the registered commands point to the extracted helper, captures a file, removes the registrations, and resolves the saved reference. It uses isolated keys under `HKCU` and temporary settings, clipboard, and database files.

## Ownership requirements for a future per-user MSI

The MSI should own its installed binaries. Offer the protocol and Explorer actions as separate options and use the existing path-based checks when installing, upgrading, or removing them. Preserve the user's SQLite registry, configuration, and tracked files across all three operations. [Windows registration invariants](../../docs/invariants.md) · [Windows Installer per-user context](https://learn.microsoft.com/en-us/windows/win32/msi/installation-context)

| Case to test with the MSI | Expected result |
| --- | --- |
| Cargo or a portable copy already owns the handler | A new install path reports the conflict. After explicit removal by the old copy, the MSI can register its path and the original reference still resolves. |
| Upgrade at the same install path | Both binaries update together. Previously enabled integrations still invoke the installed helper. Disabled options stay disabled. |
| A foreign Explorer verb blocks installation after protocol registration succeeds | MSI rollback restores the pre-install state. The CLI gives the protocol and the Explorer menu separate transactions. |
| The user changes a handler or customizes an Explorer verb before uninstall | Preserve the foreign command or customized verb and report the conflict. Ordinary uninstall removes owned registrations before removing the helper. Unrelated registry values, settings, and the asset database survive. |

An unrelated value can keep the protocol's `shell\open` or `shell\open\command` key alive after unregistering. Rootpin records the old handler path on that retained key. A move to another directory can still be refused in this case. Preserve the key and surface the conflict. [Registration implementation](../../src/protocol/registration.rs)
