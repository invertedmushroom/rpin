# Open a shared file from a second PC

On 2026-11-30, a Windows host and a CachyOS KDE client used separate test registries and the same PDF over SMB. The host's local path, its UNC path and the client's mounted file had the same SHA-256. After importing the host's manifest, the Linux client reproduced both the plain URI and the page-2 URI exactly. A separate Windows registry mapped to the UNC share also reproduced the page-2 URI.

## Repeat on a Windows client

Use a test PDF in a shared folder. In the examples, replace `D:\SharedManuals`, `\\server\share`, and `manual.pdf` with your paths. Both PCs need Rootpin. For the click check, use the registry configured for the client's protocol handler.

Map the same directory level on both PCs. If the host registered `D:\SharedManuals`, the client share must expose that directory so `manual.pdf` has the same root-relative path on both machines. A share that exposes only a subfolder gives the file a different relative path.

1. On the host PC, register the shared folder, capture the PDF, and export the records. If the folder is already tracked, use its existing root name on both PCs. Choose a fresh output filename for the manifest.

   ```powershell
   rpin root add shared-manuals 'D:\SharedManuals'
   rpin capture 'D:\SharedManuals\manual.pdf'
   rpin export --root shared-manuals --out share-test.json
   ```

2. Save the printed `rpin:` link in a note and copy that note and the manifest to the second PC. Check that Explorer on the second PC can open the PDF through the share. Map the root and import the manifest before capturing the PDF there.

   ```powershell
   rpin root add shared-manuals '\\server\share'
   rpin import share-test.json
   ```

3. Click the original plain link on the second PC. With a supported PDF viewer it opens the PDF. Without one, Explorer should select `manual.pdf` on the share. Use **Copy Rootpin Reference** on that same file in Explorer and compare the URI with the original plain link. They should match exactly.

4. Close the viewer or Explorer window, disconnect the second PC from the share, and run `rpin resolve '<original-link>'` there. With the root unreachable, expect `unmapped_root` (21). Reconnect and click the same link again. It should reach the same file as in step 3 using the existing mapping.

## Repeat on a KDE Linux client

On the Windows host, add `--page 2` to the capture in step 1 to check the viewer's destination. Transfer the manifest and the printed link to Linux. On KDE with KIO-FUSE, the following command returns the local path of the share.

```sh
gdbus call --session --dest org.kde.KIOFuse --object-path /org/kde/KIOFuse \
  --method org.kde.KIOFuse.VFS.mountUrl 'smb://user@server/share'
```

Use the path returned inside the parentheses as `mount_path`. Run these commands in the same desktop session. If using a test registry, export `RPIN_DB` in that shell so both the CLI and the handler launched by `gio` use it.

```sh
mount_path='/path/returned/by/kio-fuse'
link='<original-page-link>'
rpin root add shared-manuals "$mount_path"
rpin import share-test.json
rpin resolve "$link"
rpin capture "$mount_path/manual.pdf" --page 2
gio open "$link"
```

Compare the recaptured URI with `$link` and check the page in the viewer. The KIO-FUSE path is session-specific. Use a stable mount point for a persistent root. Dolphin's [Rootpin service menu](../../packaging/linux/rootpin.desktop.in) targets local file paths, so use the mounted path for capture when browsing an SMB share.
