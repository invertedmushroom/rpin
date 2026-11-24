**Next, I’d open one existing Rootpin link from a second Windows PC.** I tested the registry side on HELIOS with two temporary registries. I captured the PDF through `D:\test_share_two`, exported it, and imported it through `\\HELIOS\TestShareTwo`. The original link resolved, and capturing the PDF again returned the same ID.

For the real two-PC test:

1. On HELIOS, use **Copy Rootpin Reference** on the PDF inside `\\HELIOS\TestShareTwo`. Then run `rpin export --root storage-root-two --out share-test.json`.
2. On the second PC, confirm Explorer can open the PDF through `\\HELIOS\TestShareTwo`. Copy `share-test.json` there and run:
   ```powershell
   rpin root add storage-root-two '\\HELIOS\TestShareTwo'
   rpin import share-test.json
   ```
3. Click the **original link from HELIOS** in a note. It should open the PDF. **Copy Rootpin Reference** on the second PC should then return that same link.

After that, I’d test **disconnect and reconnect**. An existing link should explain when the share is unreachable, then work again after reconnection without asking you to track or repair anything. That’s the next behavior I’d prioritize for everyday network use.