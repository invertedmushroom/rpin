# Open a shared file from a second Windows PC

**Status.** Local checks with two registries have resolved a link captured through a local path after importing it through a UNC path. Opening the link from a second PC and recovering after a network disconnect are pending.

Use a test PDF in a shared folder. In the examples, replace `D:\SharedManuals`, `\\server\share`, and `manual.pdf` with your paths. Both PCs need Rootpin and a PDF viewer. For the click check, use the registry configured for each PC's protocol handler.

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

3. Click the original link on the second PC. Check that the PDF opens. Use **Copy Rootpin Reference** on that same file in Explorer and compare the URI with the original. They should match exactly.

4. Close the PDF, disconnect the second PC from the share, and run `rpin resolve '<original-link>'` there. With the root unreachable, expect `unmapped_root` (21). Reconnect and click the same link again. It should reopen the PDF using the existing mapping.
