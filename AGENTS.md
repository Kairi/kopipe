# kopipe Project Agent Guidelines

## Documentation & Landing Page Sync Rule
- **Whenever a user-facing feature, shortcut, or major capability is added or changed**, always update the landing page and docs in the same task (or immediately after):
  - `site/index.html` (overview, feature highlights, hero/capability cards)
  - `site/functions.html` (workflow walkthroughs & demos if applicable)
  - `site/manual.html` (keyboard shortcuts, CLI reference, settings)
  - `README.md` (feature list, shortcuts, testing status)

## Testing & Verification
- Always run `cargo test --workspace` (or at minimum `cargo test -p kopipe-core -p kopipe-app -p kopipe-ui`) after code changes and keep headless GPUI UI tests in `crates/kopipe-ui/src/ui_tests.rs` passing with zero warnings.
- During edits, use `just check` or `just watch`. Use `just settings` for settings, `just test-ui` for headless GPUI, and `just test` for the fast workspace suite. Keep separate target directories across worktrees. `just` automatically uses `sccache` when available.
- Preview sample data with `just ui`. On Linux, inspect `target/screenshots/` after `just screenshot`. Run `just update-screenshots` only for deliberate, reviewed changes.
- After changing bindings or tab order, run `just sync`, review descriptions and examples, then run `just docs`. Only marked keys and tab tables are generated. See [Development and testing](README.md#development-and-testing).
- `just verify` runs the standard workspace tests, `just lint` (ShellCheck and Clippy), docs and tool checks, plus installer and screenshot tests on Linux. CI skips native builds for docs-only changes.
- Remember that `.github/workflows/ci.yml` runs on **Linux, macOS, and Windows** — keep changes cross-platform safe.
