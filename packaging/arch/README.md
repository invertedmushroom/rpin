# Install Rootpin on Arch Linux or CachyOS

Build both packages from the Rootpin checkout. This recipe targets x86-64 and uses the source in your working tree. Install the build tools with pacman first if you need them. An existing Rustup installation also works if it has a default toolchain at Rust 1.88 or newer.

```sh
sudo pacman -S --needed base-devel cmake git qt6-base rust
bash packaging/arch/build-local.sh
```

`target/arch/` contains two `.pkg.tar.zst` archives. Install `rpin` for the CLI and the `rpin:` handler, or install both packages for the Dolphin menu and Qt Track Folder form. For version `0.1.0-1` the command for both is:

```sh
sudo pacman -U target/arch/rpin-0.1.0-1-x86_64.pkg.tar.zst \
    target/arch/rpin-dolphin-0.1.0-1-x86_64.pkg.tar.zst
```

Pacman resolves the Dolphin dependencies, including KDialog for the folder picker and changed-file confirmation. Install `wl-clipboard` on Wayland or `xclip` on X11 to use `rpin capture --copy` with just the core package. [Pacman manual](https://man.archlinux.org/man/pacman.8#OPERATIONS)

## Switch from Cargo

Record the current link handler and use the Cargo-installed executable to remove any Rootpin registrations you want pacman to replace. These examples use the `~/.local` prefix from the [Linux Quick Start](../../README.md#linux).

```sh
xdg-mime query default x-scheme-handler/rpin
"$HOME/.local/bin/rpin" uninstall-protocol
"$HOME/.local/bin/rpin" uninstall-context-menu dolphin
```

The menu command reports an error if either service menu is customized. Keep those files if you want the customizations. Before removing the Cargo binaries, edit any `Exec=` lines in the user menus that still point to the old launcher to use `/usr/bin/rpin-open`.

Install the pacman package or packages, then use `cargo uninstall --root "$HOME/.local" rpin` to remove the Cargo binaries and let your shell find `/usr/bin/rpin`. Check the path with `command -v rpin`.

If Rootpin was your default, restore that preference with `xdg-mime default rpin-open.desktop x-scheme-handler/rpin`. The package installs the handler entry and leaves your desktop session in charge of the default, including any other application you selected. The registry and settings use their existing paths. [Default application specification](https://specifications.freedesktop.org/mime-apps/latest/default.html)

## Verify or remove the packages

Run `/usr/bin/rpin --version`. If you installed `rpin-dolphin`, right-click one file in a registered folder and choose **Rootpin → Copy Markdown Link**. Paste the link somewhere to check it. Right-click a folder and choose **Rootpin → Track Folder** to check that the name and tags appear in one form.

To remove just the Dolphin integration, run `sudo pacman -R rpin-dolphin`. To remove both packages, run `sudo pacman -R rpin-dolphin rpin`. Your registry, settings, and any per-user menu customizations stay in your home directory.
