# Settings file

- **Status:** Implemented in `src/settings.rs`.
- **Scope:** The path settings read by `rpin` and `rpin-open`, and the order in which the command line, the environment and the settings file apply. The decision and its rejected alternatives are in [ADR 0002](../adr/0002-user-settings-file.md).

## Location

The first of these that applies:

1. The file named by `RPIN_CONFIG`. It must exist; otherwise the command returns `missing_file` (22).
2. Windows: `%LOCALAPPDATA%\rpin\config.toml`.
3. Unix: `$XDG_CONFIG_HOME/rpin/config.toml` when `XDG_CONFIG_HOME` is an absolute path, otherwise `~/.config/rpin/config.toml`.

A file that is absent from the default location means no settings. `rpin` never creates or writes the file.

## Format

The file is [TOML](https://toml.io) with one key per setting. Each value is a string holding an absolute path. A single-quoted string holds a Windows path as written.

```toml
db = '/home/user/notes/registry.sqlite3'
okular = '/usr/bin/okular'
```

```toml
sumatrapdf = 'C:\Tools\SumatraPDF\SumatraPDF.exe'
```

| Key | Environment variable | Meaning |
| --- | --- | --- |
| `db` | `RPIN_DB` | Registry database |
| `sumatrapdf` | `RPIN_SUMATRAPDF` | SumatraPDF |
| `sumatrapdf_annotations` | `RPIN_SUMATRAPDF_ANNOTATIONS` | SumatraPDF for Rootpin, which selects saved marks |
| `zathura` | `RPIN_ZATHURA` | zathura |
| `okular` | `RPIN_OKULAR` | Okular |
| `evince` | `RPIN_EVINCE` | Evince |
| `vscode` | `RPIN_VSCODE` | VS Code |
| `mpv` | `RPIN_MPV` | mpv |
| `image_viewer` | `RPIN_IMAGE_VIEWER` | Viewer for `#xywh=` image regions |
| `file_manager` | `RPIN_FILE_MANAGER` | File manager used for reveal |

Other `RPIN_*` variables have no key.

## Precedence

1. `--db`, for the registry.
2. The environment variable, when it is set and not empty.
3. The key in the settings file.
4. The built-in location or program discovery.

A setting from the file behaves exactly as the variable does. A configured program is used ahead of any found automatically, and a configured program that does not exist returns `handler_unavailable` (30) naming the key and the file. Quarantine applies before any viewer setting, so a quarantined asset is only revealed.

## Errors

The file is read only for a setting the environment does not supply. When it is read, the whole file must be valid, and any problem stops the command before a registry is opened or a program is started.

| Problem | Kind | Exit code |
| --- | --- | --- |
| `RPIN_CONFIG` names a file that does not exist | `missing_file` | 22 |
| The file cannot be read | `storage_error` | 40 |
| The file is not valid TOML or not UTF-8 | `invalid_reference` | 10 |
| A key is not in the table above | `invalid_reference` | 10 |
| A value is not a string or not an absolute path | `invalid_reference` | 10 |
| A configured program does not exist | `handler_unavailable` | 30 |

Each message names the file, and the key where one is at fault. `rpin-open` reports the error on stderr and in its dialog or notification. It also appends it to `rpin-open.log` beside the built-in registry location, because the configured registry is unknown while the file is invalid.

## Tests

`tests/settings_cli.rs` covers every row above, the precedence order, both default locations, and capture through `rpin-open` with a registry named only in the file. `.cargo/config.toml` sets `RPIN_CONFIG` to the empty `tests/support/no-settings.toml`, so `cargo test` and `cargo run` do not read a developer's own settings.
