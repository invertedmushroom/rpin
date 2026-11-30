# Windows x64 installation

Run `rpin-windows-x64.msi` to install Rootpin for your Windows account. Setup installs the CLI and its windowless launcher together under `%LOCALAPPDATA%\Programs\Rootpin`. Choose **Open rpin: links** to open links from notes, and **Explorer actions** to copy references and track folders from Explorer. Setup selects both by default. The CI build is unsigned.

Open a new PowerShell window and run `(Get-Command rpin.exe).Source` to see which copy PowerShell will launch, then run `rpin --version`. An earlier Cargo directory on your PATH can still take precedence. Link clicks use the registered absolute path to `rpin-open.exe`.

## Switching from Cargo or a ZIP

If that copy registered the desktop integrations, run the following from the old copy's directory for the integrations you enabled. Then run the MSI and select those features. To keep using the old copy for link clicks or Explorer, deselect the corresponding feature in setup.

```powershell
.\rpin.exe uninstall-context-menu
.\rpin.exe uninstall-protocol
```

A different owner or a hand-edited Explorer command can prevent setup from enabling a feature. Setup rolls back the attempted install. A retained protocol key with unrelated values can also belong to the old executable. [Registration ownership](../../docs/invariants.md)

## Upgrade, change features, or remove

Run the newer MSI to update both executables at the same path with the current feature selection. To change features, run the installed version's MSI and choose **Change**. To uninstall, remove **Rootpin** from Windows **Installed apps**. Existing references, settings, the SQLite registry and tracked files survive uninstall. A handler or menu command reassigned to another program stays with that program. [User data locations](../../README.md#configuration)

For a quiet CLI-only installation, run `msiexec /i rpin-windows-x64.msi ADDLOCAL=Core /qn`. To include link handling, use `ADDLOCAL=Core,Links`. Add `/L*v rootpin-install.log` to record a Windows Installer log.

## Portable ZIP

Extract `rpin-windows-x64.zip` to a folder you intend to keep. In that folder, run `.\rpin.exe install-protocol` or `.\rpin.exe install-context-menu` for the integrations you want. To update the portable copy, close running Rootpin commands and replace both executables in place. Before moving or deleting a registered copy, unregister it using the commands above.

## Build and test

Use PowerShell 7, the Rust x64 MSVC toolchain and a .NET SDK for the WiX build. Each command builds the Rust executables with the C runtime linked statically. The distributable files are written to `target/`.

```powershell
./packaging/windows/build-portable.ps1
./packaging/windows/build-msi.ps1
```

To test locally under a non-elevated Windows account, build the two isolated MSI test packages. They use their own product name, install directory, registry keys and path variable. The second package has a higher version and a switch the test uses to force an upgrade failure.

```powershell
./packaging/windows/test-portable.ps1 target/rpin-windows-x64.zip
./packaging/windows/build-msi.ps1 -Fixture -OutputDirectory target/msi-fixture/base
./packaging/windows/build-msi.ps1 -Fixture -TestUpgrade -OutputDirectory target/msi-fixture/upgrade
./packaging/windows/test-msi.ps1 -Baseline target/msi-fixture/base/rpin-windows-x64.msi -Upgrade target/msi-fixture/upgrade/rpin-windows-x64.msi -PortableZip target/rpin-windows-x64.zip
```

Windows CI uses a fresh standard account to exercise the release MSI against the actual user PATH and desktop registration locations. The lifecycle test also checks that an installed copy can resolve a reference captured by the ZIP before installation, and that the ZIP can still resolve it after uninstall. [CI workflow](../../.github/workflows/ci.yml) · [Lifecycle test](test-msi.ps1)
