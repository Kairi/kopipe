use crate::{bundle, mcp};
use clap::{Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use kopipe_core::ColorFormat;

#[derive(Debug, Parser)]
#[command(
    name = "kopipe",
    about = "kopipe — The Knowledge & Output Pipe (Human-first, Agentic Rust + GPUI clipboard manager)"
)]
pub(crate) struct Cli {
    /// Output structured JSON to stdout (for scripts and AI coding agents)
    #[arg(long, global = true)]
    pub(crate) json: bool,
    #[command(subcommand)]
    pub(crate) command: CommandArg,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum CliColorFormat {
    Hex,
    Rgb,
    Hsl,
    Oklch,
}

impl From<CliColorFormat> for ColorFormat {
    fn from(v: CliColorFormat) -> Self {
        match v {
            CliColorFormat::Hex => ColorFormat::Hex,
            CliColorFormat::Rgb => ColorFormat::Rgb,
            CliColorFormat::Hsl => ColorFormat::Hsl,
            CliColorFormat::Oklch => ColorFormat::Oklch,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum CliVaultKeyStorage {
    Auto,
    Keyring,
    File,
}

impl From<CliVaultKeyStorage> for kopipe_core::VaultKeyStorage {
    fn from(v: CliVaultKeyStorage) -> Self {
        match v {
            CliVaultKeyStorage::Auto => Self::Auto,
            CliVaultKeyStorage::Keyring => Self::Keyring,
            CliVaultKeyStorage::File => Self::File,
        }
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum CommandArg {
    /// Launch the GPUI overlay popup (stays resident by default for instant toggle)
    Ui {
        /// Initial tab ID (e.g. pinned for Favorites, timeline for Events, secrets for Keyring)
        #[arg(long, value_parser = kopipe_core::ALL_TAB_IDS, default_value = "all")]
        tab: String,
        /// Start the resident UI server in the background without opening a window yet
        #[arg(long)]
        background: bool,
        /// Exit the process when the popup closes instead of staying resident
        #[arg(long)]
        one_shot: bool,
        /// Open the welcome walkthrough
        #[arg(long)]
        welcome: bool,
        /// `toggle --details` starts the UI with this
        #[arg(long, hide = true)]
        details: bool,
    },
    /// Toggle the GPUI overlay popup (close if open, otherwise open)
    Toggle {
        /// Open the detailed window with tabs and a preview instead of the simple window
        #[arg(long)]
        details: bool,
    },
    /// Run the background Wayland clipboard watcher daemon
    Daemon,
    /// Pause clipboard recording (incognito mode)
    Pause,
    /// Resume clipboard recording
    Resume,
    /// Print daemon and history status
    Status,
    /// Pick a color from the screen via hyprpicker, convert format, and save to history
    PickColor {
        /// Output & clipboard format
        #[arg(long, value_enum, default_value_t = CliColorFormat::Hex)]
        format: CliColorFormat,
        /// Reopen the kopipe UI on the Palette tab after picking
        #[arg(long)]
        reopen_ui: bool,
    },
    /// Capture a screen region, extract text via OCR (tesseract), and copy to clipboard
    Ocr {
        /// Optional existing image path to OCR instead of capturing screen
        #[arg(long)]
        file: Option<std::path::PathBuf>,
    },
    /// Search clipboard history from the terminal (supports CJK Romaji / Pinyin / Romaja)
    Search {
        /// Search query (supports English, Japanese Romaji, Chinese Pinyin, Korean Romaja)
        #[arg(default_value = "")]
        query: String,
        /// Show only pinned items
        #[arg(long)]
        pinned: bool,
        /// Maximum items to display
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
    /// Get full content of a clipboard history item by ULID (or the latest item if omitted)
    Get {
        /// Optional ULID of the clipboard item (defaults to latest)
        id: Option<String>,
    },
    /// Export a clipboard item (text or image) directly to a file
    Export {
        /// Optional ULID or 1-based history index (defaults to latest item)
        id: Option<String>,
        /// Output file path (defaults to ui.export_dir/kopipe-<timestamp>.<ext>)
        #[arg(short = 'o', long)]
        output: Option<std::path::PathBuf>,
    },
    /// Write text to the live system clipboard and optionally record it in history
    Write {
        /// Text to copy to clipboard
        text: String,
        /// Do not record this copy in kopipe history
        #[arg(long)]
        no_record: bool,
        /// Source app label recorded in history
        #[arg(long, default_value = "kopipe-cli")]
        source_app: String,
    },
    /// Toggle pinned state of a clipboard history item by ULID
    Pin {
        /// ULID of the clipboard item
        id: String,
    },
    /// Search recent shell command history (bash, zsh, fish, powershell, atuin)
    ShellHistory {
        /// Optional search query (supports `dir:<path>`, `after:24h`, `before:1d`)
        #[arg(default_value = "")]
        query: String,
        /// Filter by working directory substring
        #[arg(short = 'd', long)]
        dir: Option<String>,
        /// Maximum commands to return
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
    },
    /// Print a lightweight shell hook script that records commands with their working directory (`$PWD`)
    ShellInit {
        /// Target shell (zsh, bash, fish, powershell)
        shell: String,
    },
    /// Record a shell command and working directory into kopipe's local shell history log
    ShellRecord {
        /// Shell name (zsh, bash, fish, powershell)
        #[arg(long, default_value = "shell")]
        shell: String,
        /// Working directory where the command ran
        #[arg(long)]
        cwd: Option<String>,
        /// Command line text
        #[arg(long)]
        cmd: String,
    },
    /// Show Atuin-style clipboard statistics
    Stats,
    /// Move unpinned clips to the Bin, keeping notes in Later
    Clear,
    /// Manage reusable snippets (supports JSON and Clipy XML import)
    Snippet {
        #[command(subcommand)]
        action: SnippetAction,
    },
    /// List context bundles, read or export a shared one, or stop sharing it
    Bundle {
        #[command(subcommand)]
        action: BundleAction,
    },
    /// Run or configure a stdio or Tailscale HTTP MCP server for AI agents
    Mcp {
        #[command(flatten)]
        options: mcp::McpOptions,
        #[command(subcommand)]
        action: Option<McpAction>,
    },
    /// Atuin-inspired offline-first Tailscale sync (Secrets are never synced)
    Sync {
        #[command(subcommand)]
        action: SyncAction,
    },
    /// Manage quarantined secrets (API keys, tokens) and view MCP access audit logs
    Secret {
        #[command(subcommand)]
        action: SecretAction,
    },
    /// Capture AI agent prompts & responses via lifecycle hooks (Claude Code, Antigravity, Codex, Cursor, generic)
    Hook {
        #[command(subcommand)]
        action: HookAction,
    },
    /// View or edit kopipe configuration (~/.config/kopipe/config.toml)
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Initialize config, background service, shell completions, and keybindings
    Setup {
        /// Register MCP for all clients. For shares only, use `kopipe mcp --bundle-only install`.
        #[arg(long)]
        mcp: bool,
        /// Skip installing systemd / LaunchAgent background service
        #[arg(long)]
        no_service: bool,
        /// Skip updating Hyprland or Sway keybindings
        #[arg(long)]
        no_bindings: bool,
        /// Keep the first-run walkthrough for later without opening a window
        #[arg(long)]
        no_ui: bool,
    },
    /// Diagnose kopipe installation, dependencies, daemon, and MCP registrations
    Doctor,
    /// Generate shell completion scripts (bash, zsh, fish, elvish, powershell)
    #[command(visible_alias = "completions")]
    Completion {
        /// Target shell
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum HookAction {
    /// Capture a user prompt submitted to an agent (reads JSON/text from stdin or --text)
    Prompt {
        /// Agent identifier label (e.g. claude, agy, codex, cursor, agent)
        #[arg(long, default_value = "agent")]
        agent: String,
        /// Explicit prompt text (if omitted, reads stdin)
        #[arg(long)]
        text: Option<String>,
        /// Also copy prompt to the live OS clipboard (overrides config)
        #[arg(long)]
        copy: bool,
    },
    /// Capture an AI agent's response (records in history and auto-copies to clipboard by default)
    Response {
        /// Agent identifier label (e.g. claude, agy, codex, cursor, agent)
        #[arg(long, default_value = "agent")]
        agent: String,
        /// Explicit response text (if omitted, reads stdin)
        #[arg(long)]
        text: Option<String>,
        /// Record in kopipe history only without copying to the live OS clipboard
        #[arg(long)]
        no_copy: bool,
    },
    /// Install kopipe lifecycle hooks into Claude Code, Antigravity, Codex and Cursor
    Install {
        /// Target agent (claude, antigravity, codex, cursor, all)
        #[arg(long, default_value = "all")]
        target: String,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum ConfigAction {
    /// Print the effective configuration as TOML
    Show,
    /// Print the path to config.toml
    Path,
    /// Read a configuration value by dotted key (e.g. ui.tabs, features.auto_paste)
    Get { key: String },
    /// Update a configuration value by dotted key and notify daemon/UI
    Set { key: String, value: String },
    /// Open config.toml in $VISUAL / $EDITOR and reload on exit
    Edit,
    /// Reset config.toml back to default values
    Reset,
    /// Ask running daemon and UI to reload config.toml
    Reload,
}

#[derive(Debug, Subcommand)]
pub(crate) enum BundleAction {
    /// Read a reviewed snapshot by share ID, including its notes and images
    Get {
        /// Share ID displayed after you confirm sharing in Kopipe
        #[arg(value_parser = bundle::parse_share_id)]
        share_id: ulid::Ulid,
        /// Save PNGs in a new directory and return paths instead of base64. Requires --json.
        /// Revoking the share does not delete these copies.
        #[arg(long, value_name = "NEW_DIR")]
        out: Option<std::path::PathBuf>,
    },
    /// Export a reviewed snapshot as Markdown to stdout or a new file
    Export {
        /// Share ID displayed after you confirm sharing in Kopipe
        #[arg(value_parser = bundle::parse_share_id)]
        share_id: ulid::Ulid,
        /// Write to a new file, or into an existing directory. Images go in a new `images` directory beside it.
        /// Revoking the share does not delete these copies.
        #[arg(long, value_name = "PATH")]
        out: Option<std::path::PathBuf>,
    },
    /// List private bundles with their item count, update time and active share ID
    List,
    /// Stop sharing a bundle. It stays saved privately
    Revoke {
        /// Bundle ID or active share ID from `kopipe bundle list`
        #[arg(value_parser = bundle::parse_share_id)]
        id: ulid::Ulid,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum McpAction {
    /// Print ready-to-paste MCP client configuration JSON
    PrintConfig {
        /// Print Streamable HTTP configuration for remote Tailscale clients
        #[arg(long)]
        tailscale: bool,
    },
    /// Register MCP for clients. Retains existing --bundle-only and --read-only restrictions.
    Install {
        /// Target agent (claude, antigravity, cursor, codex, all)
        #[arg(long, default_value = "all")]
        target: String,
    },
    /// Serve kopipe MCP over Streamable HTTP on Tailscale (Secret Vault tools are always disabled)
    Serve {
        /// Bind target: "tailscale" (auto-detected Tailscale IP), "127.0.0.1", or explicit IP
        #[arg(long)]
        bind: Option<String>,
        /// HTTP listen port (default from config: 7385)
        #[arg(long)]
        port: Option<u16>,
        /// Optional Bearer token required for remote requests
        #[arg(long)]
        token: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum SyncAction {
    /// Configure this machine as a Tailscale sync hub (e.g. Omarchy) or client (e.g. omatop)
    #[command(group(clap::ArgGroup::new("mode").required(true).args(["hub", "client"])))]
    Init {
        /// Configure this machine as the central Tailscale sync hub
        #[arg(long)]
        hub: bool,
        /// Relay-only Hub: stores and relays encrypted envelopes and images without the Sync Key, so it cannot read them
        #[arg(long, requires = "hub")]
        relay_only: bool,
        /// Configure this machine as a sync client pointing to a Tailscale hub hostname or IP (e.g. omarchy)
        #[arg(long, value_name = "HUB_HOST")]
        client: Option<String>,
        /// Override sync hub port (default 7384)
        #[arg(long)]
        port: Option<u16>,
        /// Optional shared Bearer token between hub and clients
        #[arg(long)]
        token: Option<String>,
        /// Import an existing E2EE Sync Key (`kopipe-sk1:...`) during init. Prefer --key-stdin
        #[arg(long, conflicts_with_all = ["key_stdin", "relay_only"])]
        key: Option<String>,
        /// Read an existing E2EE Sync Key (`kopipe-sk1:...`) from stdin during init
        #[arg(long, conflicts_with_all = ["key", "relay_only"])]
        key_stdin: bool,
        /// Automatically reflect newest remote clipboard copies into the local OS clipboard
        #[arg(long)]
        auto_copy: bool,
    },
    /// Manage the shared E2EE Sync Key (stored in OS Keyring or 0600 key file, never in config.toml)
    Key {
        #[command(subcommand)]
        action: SyncKeyAction,
    },
    /// Show Tailscale status, sync role, E2EE key status, pending local events, and hub connectivity
    Status,
    /// List machines in your Tailscale tailnet and probe kopipe sync hubs
    Peers,
    /// Run one push/pull sync cycle with the configured Tailscale hub immediately
    Now {
        /// Backfill existing non-secret local history, snippets, and bundles before syncing
        #[arg(long)]
        backfill: bool,
    },
    /// On a relay-only Hub, drop every relayed event and image after a Sync Key change. Local history stays
    ResetRelay,
    /// Run the Tailscale sync hub HTTP server in the foreground
    Serve {
        /// Bind target: "tailscale" (auto-detected Tailscale IP), "127.0.0.1", or explicit IP
        #[arg(long)]
        bind: Option<String>,
        /// HTTP listen port (default from config: 7384)
        #[arg(long)]
        port: Option<u16>,
        /// Optional shared Bearer token required from clients
        #[arg(long)]
        token: Option<String>,
        /// Serve as a relay-only Hub that cannot decrypt contents or images
        #[arg(long)]
        relay_only: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum SyncKeyAction {
    /// Show E2EE Sync Key storage location, OS keyring availability, and key_id fingerprint
    Status,
    /// Print the shared E2EE Sync Key (`kopipe-sk1:...`) to copy to another machine
    Export,
    /// Import a shared E2EE Sync Key (`kopipe-sk1:...`) from stdin or argument
    #[command(group(clap::ArgGroup::new("input").required(true).args(["stdin", "value"])))]
    Import {
        /// Read the `kopipe-sk1:...` key from stdin
        #[arg(long)]
        stdin: bool,
        /// Literal `kopipe-sk1:...` key value (visible in process args; prefer --stdin)
        #[arg(long)]
        value: Option<String>,
    },
    /// Generate a new E2EE Sync Key (stored in OS Keyring or 0600 file)
    Generate {
        /// Replace an existing Sync Key (warning: all peers must import the new key)
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum SecretAction {
    /// List quarantined secrets (masked previews only)
    List {
        #[arg(default_value = "")]
        query: String,
    },
    /// Manually store a secret in the isolated vault
    #[command(group(clap::ArgGroup::new("input").required(true).args(["stdin", "value"])))]
    Add {
        #[arg(long)]
        label: String,
        /// Read UTF-8 from a file or pipe, removing one final LF or CRLF
        #[arg(long)]
        stdin: bool,
        /// Literal value visible in process arguments and shell history. Prefer --stdin
        #[arg(long)]
        value: Option<String>,
    },
    /// Delete a secret by ULID
    Delete { id: String },
    /// Request permissioned access to a quarantined secret (triggers approval & audit log)
    Get {
        /// ULID of the secret from `kopipe secret list`
        id: String,
        /// Requester name shown in the approval prompt and audit log
        #[arg(long, default_value = "kopipe-cli")]
        requester: String,
        /// Optional reason shown to the user in the approval prompt
        #[arg(long)]
        reason: Option<String>,
    },
    /// Zero-knowledge execution: inject approved secret(s) as env vars into a command without printing them
    Exec {
        /// Environment mapping(s) in KEY=<secret_ulid> format (repeatable)
        #[arg(long = "env", required = true)]
        envs: Vec<String>,
        /// Requester name shown in the approval prompt and audit log
        #[arg(long, default_value = "kopipe-cli")]
        requester: String,
        /// Optional reason shown to the user in the approval prompt
        #[arg(long)]
        reason: Option<String>,
        /// Command and arguments to execute (after `--`)
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Show recent MCP/CLI secret access audit logs
    Audit {
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: usize,
    },
    /// Show Vault encryption key storage location (OS Keyring vs 0600 file) and fingerprint
    KeyStatus,
    /// Export the Vault encryption key (`kopipe-vk1:...`) for offline backup
    ExportKey,
    /// Restore or import a Vault encryption key (`kopipe-vk1:...`)
    #[command(group(clap::ArgGroup::new("input").required(true).args(["stdin", "value"])))]
    ImportKey {
        /// Read the `kopipe-vk1:...` key from stdin
        #[arg(long)]
        stdin: bool,
        /// Literal `kopipe-vk1:...` key value (visible in process args; prefer --stdin)
        #[arg(long)]
        value: Option<String>,
    },
    /// Migrate the Vault encryption key between OS Keyring and 0600 file and update privacy.vault_key_storage
    MigrateKey {
        /// Target storage policy (`auto`, `keyring`, or `file`)
        #[arg(long = "to", value_enum)]
        target: CliVaultKeyStorage,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum SnippetAction {
    /// List snippets (optionally filtered by query, supports CJK Romaji / Pinyin / Romaja)
    List {
        #[arg(default_value = "")]
        query: String,
    },
    /// Add a new snippet
    Add {
        #[arg(long)]
        title: String,
        #[arg(long)]
        body: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        keyword: Option<String>,
    },
    /// Delete a snippet by ULID
    Delete { id: String },
    /// Import snippets from a JSON or Clipy XML file
    Import { path: std::path::PathBuf },
}

