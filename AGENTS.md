# kopipe Project Agent Guidelines

## Documentation & Landing Page Sync Rule
- **Whenever a user-facing feature, shortcut, or major capability is added or changed**, always update the landing page and docs in the same task (or immediately after):
  - `site/index.html` (overview, feature highlights, hero/capability cards)
  - `site/functions.html` (workflow walkthroughs & demos if applicable)
  - `site/manual.html` (keyboard shortcuts, CLI reference, settings)
  - `README.md` (feature list, shortcuts, testing status)

## Testing & Verification
- Always run `cargo test --workspace` (or at minimum `cargo test -p kopipe-core -p kopipe-app -p kopipe-ui`) after code changes and keep headless GPUI UI tests in `crates/kopipe-ui/src/ui_tests.rs` passing with zero warnings.
- Remember that `.github/workflows/ci.yml` runs on **Linux, macOS, and Windows** — keep changes cross-platform safe.
