//! Help text and command-level usage rendering for the `rpin` CLI.

pub const SHORT_USAGE: &str = "Usage: rpin [--db <path>] <command> [options]\n\nRun 'rpin --help' for all commands, or 'rpin <command> --help' for command details.";

pub const MAIN_HELP: &str = "\
Rootpin (rpin) — durable, verifiable references to files and fragments of files.

Usage:
  rpin [--db <path>] <command> [options]

Global Options:
  --db <path>     Use a specific SQLite registry database (overrides RPIN_DB)
  -h, --help      Show help information
  -V, --version   Show version information

Roots, Assets & Metadata:
  root add        Register a logical storage root or add default tags
  root list       List configured storage roots as JSON
  add             Register a file or folder asset under a storage root
  alias           Assign or retire an immutable human-readable alias
  meta            Set, clear, or tag descriptive metadata on an asset
  list            List registered assets with optional root/tag/text filters
  parse           Validate and canonicalize an rpin: reference
  resolve         Resolve one or more references to verified local targets (JSON)

Capture, History & Opening:
  capture         Idempotently register/reuse an asset and emit a reference
  history         Inspect durable capture history or recopy a past capture
  open            Verify and open a reference in its approved viewer (or reveal)
  install-protocol / uninstall-protocol
                  Register or remove the per-user rpin: link handler
                  (Windows registry or Linux desktop entry)
  install-context-menu / uninstall-context-menu
                  Register or remove per-user Explorer or Dolphin actions

Inspection, Audit & Recovery:
  of              Reverse-lookup an on-disk file or folder in the registry
  audit           Read-only integrity check across all roots and assets
  repair          Locate moved files by size and SHA-256 and update paths
  relink          Relink a moved/renamed file explicitly or by unique scan
  revalidate      Preview or accept an authorized in-place file modification
  policy          Tighten or administratively update asset policy attributes

Cross-Machine Portability:
  export          Export a metadata-only PortableManifest JSON file
  import          Preview or transactionally import a PortableManifest

Environment Variables:
  RPIN_DB             Override default registry path
  RPIN_SUMATRAPDF     Override SumatraPDF executable path
  RPIN_ZATHURA, RPIN_OKULAR, RPIN_EVINCE
                      Use that PDF viewer at the given path
  RPIN_SUMATRAPDF_ANNOTATIONS  Override annotation-capable SumatraPDF executable
  RPIN_VSCODE         Override VS Code executable path
  RPIN_MPV            Override mpv executable path (for #t= media fragments)
  RPIN_IMAGE_VIEWER   Configure image viewer for #xywh= region fragments
  RPIN_FILE_MANAGER   Override file manager executable path
  RPIN_OPEN_EXE       Override rpin-open executable path for installers
  RPIN_CONFIG         Use this settings file

Settings File:
  The registry and program paths above, except RPIN_OPEN_EXE, can be set in
  %LOCALAPPDATA%\\rpin\\config.toml on Windows, or in
  $XDG_CONFIG_HOME/rpin/config.toml (~/.config/rpin/config.toml) elsewhere.
  A key is the variable name without RPIN_, in lower case, and its value is
  an absolute path, for example: okular = '/usr/bin/okular'
  An environment variable wins over the file.

Exit Codes:
  0   Success
  2   CLI usage error
  10  invalid_reference     11  unsupported_fragment
  20  unknown_asset         21  unmapped_root
  22  missing_file          23  ambiguous_relocation
  24  ambiguous_asset
  30  handler_unavailable   31  policy_denied
  40  storage_error

Run 'rpin <command> --help' or 'rpin help <command>' for detailed command options.";

pub fn command_help(command: &str, subcommand: Option<&str>) -> Option<&'static str> {
    match (command, subcommand) {
        ("parse", None) => Some(HELP_PARSE),
        ("root", None | Some("add" | "list")) => Some(HELP_ROOT),
        ("add", None) => Some(HELP_ADD),
        ("capture", None) => Some(HELP_CAPTURE),
        ("alias", None | Some("retire")) => Some(HELP_ALIAS),
        ("meta", None) => Some(HELP_META),
        ("list", None) => Some(HELP_LIST),
        ("resolve", None) => Some(HELP_RESOLVE),
        ("open", None) => Some(HELP_OPEN),
        ("history", None | Some("copy")) => Some(HELP_HISTORY),
        ("of", None) => Some(HELP_OF),
        ("audit", None) => Some(HELP_AUDIT),
        ("repair", None) => Some(HELP_REPAIR),
        ("relink", None) => Some(HELP_RELINK),
        ("revalidate", None) => Some(HELP_REVALIDATE),
        ("policy", None) => Some(HELP_POLICY),
        ("export", None) => Some(HELP_EXPORT),
        ("import", None) => Some(HELP_IMPORT),
        ("install-protocol" | "uninstall-protocol", None) => Some(HELP_PROTOCOL),
        ("install-context-menu" | "uninstall-context-menu", None | Some("dolphin")) => {
            Some(HELP_CONTEXT_MENU)
        }
        _ => None,
    }
}

pub fn is_help_flag(arg: &str) -> bool {
    arg == "--help" || arg == "-h"
}

const HELP_PARSE: &str = "\
Validate and canonicalize an rpin: (or rpin://) reference without touching disk.

Usage:
  rpin parse <ref>

Examples:
  rpin parse rpin:okuma-svc#page=0142
  rpin parse rpin:machine-17@3f2a1c7#L220-L246
  rpin parse rpin:training-video#t=02:05,02:55";

const HELP_ROOT: &str = "\
Manage machine-local logical storage roots.

Usage:
  rpin root add <name> <path> [--tag <tag>]... [--allow-remap]
  rpin root list

Options:
  --tag, --tags <tag>  Default tags inherited by newly registered assets under
                       this root (repeatable or comma-separated)
  --allow-remap        Allow an existing root name to point to a different
                       folder. Existing references follow the new mapping.

Examples:
  rpin root add manuals D:\\manuals --tag reference,cnc
  rpin root list";

const HELP_ADD: &str = "\
Register a file or folder asset under a configured storage root.

Usage:
  rpin add <path> [options]

Options:
  --alias <alias>        Assign a human-readable alias
  --title <text>         Set descriptive title
  --notes <text>         Set descriptive notes
  --tag, --tags <tag>    Add tags (repeatable or comma-separated)
  --sensitivity <level>  public | internal | confidential
  --license <kind>       unrestricted | restricted
  --quarantine           Mark the asset as quarantined (never opened in viewers)";

const HELP_CAPTURE: &str = "\
Idempotently register or reuse a standalone file asset (or enclosing folder
asset with --folder-member), emit a canonical reference, and optionally copy it.

Usage:
  rpin capture <path> [options]

Options:
  --alias <alias>        Assign an alias when registering a new asset
  --title <text>         Set descriptive title on new asset
  --notes <text>         Set descriptive notes on new asset
  --tag, --tags <tag>    Add tags on new asset (repeatable or comma-separated)
  --sensitivity <level>  public | internal | confidential
  --license <kind>       unrestricted | restricted
  --quarantine           Mark a newly registered asset as quarantined
  --folder-member        Address via an enclosing folder asset instead of standalone
  --confirm-changes      Prompt for changed files on Windows or Linux with KDialog
                         (JSON null on cancel)
  --page <N>             PDF 1-based page fragment (#page=N)
  --annotation <id>      Saved PDF mark selected in the Sumatra Annotations window
  --lines <L>            Line or range fragment (e.g. 42 or 220-246 -> #L220-L246)
  --time <T>             W3C media time fragment (e.g. 125,175 or 02:05,02:55)
  --xywh <R>             Image pixel region fragment (x,y,w,h)
  --pin-git              Pin to the enclosing Git repo's HEAD (requires clean match)
  --rev <sha>            Pin to an explicit Git commit revision
  --markdown             Print a Markdown link instead of a bare URI
  --json                 Print full structured capture outcome as JSON
  --copy                 Copy the formatted reference or Markdown link to clipboard
  --copied-form <form>   Record external-adapter clipboard intent (uri | markdown)
                         in capture history without writing the clipboard from rpin

Examples:
  rpin capture D:\\manuals\\okuma.pdf --alias okuma-svc --page 142 --markdown --copy
  rpin capture src\\ladder.st --lines 220-246 --pin-git --copy";

const HELP_ALIAS: &str = "\
Assign or permanently retire a human-readable alias.

Usage:
  rpin alias <asset> <alias>
  rpin alias retire <alias>

Notes:
  Aliases are immutable once assigned. A retired alias still resolves to its
  original asset and can never be reassigned to a different asset.";

const HELP_META: &str = "\
Update descriptive metadata (title, notes, tags) on an existing asset.

Usage:
  rpin meta <asset> [options]

Options:
  --title <text>        Set title
  --clear-title         Clear title
  --notes <text>        Set notes
  --clear-notes         Clear notes
  --tag, --tags <tag>   Add tags (repeatable or comma-separated)
  --untag <tag>         Remove tags (repeatable or comma-separated)
  --json                Print updated metadata as JSON";

const HELP_LIST: &str = "\
List registered assets, aliases, verification hashes, policies, and metadata as JSON.

Usage:
  rpin list [options]

Options:
  --root <name>         Filter by logical storage root name
  --tag, --tags <tag>   Require all specified tags (repeatable or comma-separated)
  -q, --query <text>    Case-insensitive search across IDs, aliases, paths,
                        titles, notes, and tags";

const HELP_RESOLVE: &str = "\
Resolve one or more rpin: references to verified local paths and metadata (JSON).

Usage:
  rpin resolve [--json] [--batch] <ref>...

Options:
  --json    Emit JSON output (default)
  --batch   Emit a batch resolution report even for a single reference";

const HELP_OPEN: &str = "\
Resolve, verify, enforce policy, and open a reference in its approved viewer.

Usage:
  rpin open [--dry-run] <ref>

Options:
  --dry-run   Print the LaunchPlan JSON without spawning a viewer process

Notes:
  PDF pages open in SumatraPDF, or in zathura, okular or evince on Linux
  (#page=N). Saved marks open in the Annotations window of SumatraPDF for
  Rootpin (#annot=<id>), or at their page in another PDF viewer. Text/code
  opens in VS Code (#Lx-Ly), video/audio in mpv (#t=), and images with
  RPIN_IMAGE_VIEWER (#xywh=). Quarantined or unhandled targets, and PDFs
  without a viewer or fragment, are revealed in the file manager.";

const HELP_HISTORY: &str = "\
Inspect durable capture history or recopy a saved capture without clipboard polling.

Usage:
  rpin history [--limit <1..=500>] [--asset <asset>] [--json]
  rpin history copy <event-id>

Options:
  --limit <1..=500>   Maximum capture events to return (default: 50)
  --asset <asset>     Filter history by asset ID or alias
  --json              Emit JSON output (default)";

const HELP_OF: &str = "\
Reverse-lookup an on-disk file or folder to inspect its asset identity and live state.
Searches every containing storage root for an exact registration, then for the
closest registered folder. Conflicting asset IDs are reported together.

Usage:
  rpin of <path>";

const HELP_AUDIT: &str = "\
Run a read-only integrity check across all configured roots and assets.

Usage:
  rpin audit [--json]

Options:
  --json   Emit structured JSON report instead of human-readable text

Notes:
  Distinguishes offline storage roots from missing files and in-place hash mismatches.";

const HELP_REPAIR: &str = "\
Scan storage roots for moved files matching recorded size and SHA-256.

Usage:
  rpin repair [--dry-run] [--text] [<asset>]

Options:
  --dry-run   Report matched candidates without mutating the registry
  --text      Print human-readable summary instead of JSON
  <asset>     Limit repair to a single asset ID or alias";

const HELP_RELINK: &str = "\
Relink a moved or renamed file within its storage root.

Usage:
  rpin relink <asset> <path>
  rpin relink <asset> --scan

Options:
  --scan   Scan the asset's storage root for a unique SHA-256 match";

const HELP_REVALIDATE: &str = "\
Preview or accept an authorized in-place content change (updates SHA-256, size,
and mtime while preserving asset ID and aliases).

Usage:
  rpin revalidate [--dry-run] [--json] <asset>

Options:
  --dry-run   Show old vs. new fingerprint without mutating the registry
  --json      Emit structured JSON outcome";

const HELP_POLICY: &str = "\
Tighten asset policy attributes or perform an audited administrative downgrade.

Usage:
  rpin policy <asset> [options]

Options:
  --sensitivity <level>  public | internal | confidential
  --license <kind>       unrestricted | restricted
  --quarantine           Quarantine the asset (propagates to contained files)
  --unquarantine         Remove quarantine (requires --admin --reason)
  --admin                Authorize a policy downgrade or unquarantine
  --reason <text>        Required audit reason for --admin changes
  --json                 Print policy update outcome as JSON";

const HELP_EXPORT: &str = "\
Export a metadata-only, versioned PortableManifest JSON file (never overwrites
existing files; hashes pending file assets before export).

Usage:
  rpin export [--root <name>] [--out <file>]

Options:
  --root <name>   Export only assets under a single logical root
  --out <file>    Write manifest JSON exclusively to a new file path";

const HELP_IMPORT: &str = "\
Preview or transactionally import a PortableManifest JSON file.

Usage:
  rpin import [--dry-run] [--map-root <from>=<to>]... <file>

Options:
  --dry-run                 Validate and report status without mutating the registry
  --map-root <from>=<to>    Remap a manifest root name to a local root name";

const HELP_PROTOCOL: &str = "\
Register or remove the per-user rpin: link handler, which runs rpin-open.
A handler that belongs to another program is never replaced or removed.

Usage:
  rpin install-protocol
  rpin uninstall-protocol

Platforms:
  Windows  HKCU\\Software\\Classes\\rpin
  Linux    rpin-open.desktop in $XDG_DATA_HOME/applications, made the default
           for x-scheme-handler/rpin in $XDG_CONFIG_HOME/mimeapps.list. The
           rpin-open path may contain only letters, digits, and / . _ - + @ ,";

const HELP_CONTEXT_MENU: &str = "\
Register or remove per-user context-menu actions. Existing modified menus
and menus that point to a different rpin-open are preserved.

Usage:
  rpin install-context-menu
  rpin uninstall-context-menu
      Windows Explorer actions for copying references and tracking folders
  rpin install-context-menu dolphin
  rpin uninstall-context-menu dolphin
      Linux Dolphin actions for copying references and tracking a local folder";
