set windows-shell := ["powershell.exe", "-NoProfile", "-Command"]

python := if os() == "windows" { "python" } else { "python3" }
export RUSTC_WRAPPER := env("RUSTC_WRAPPER", shell(python + " -c \"import shutil; print(shutil.which('sccache') or '')\""))

[private]
default:
    @just --list

# Type-check all workspace crates, tests and examples without linking.
check:
    cargo check --workspace --all-targets --locked --profile fast

# Check once and again after each batch of edits. Stop with Ctrl+C.
watch:
    {{ python }} scripts/watch.py

# Open the sample popup with a disposable history and a stub clipboard.
ui:
    cargo run --locked --profile fast -p kopipe-ui --example preview

# Run all tests and doctests, including the parallel UI groups.
test:
    {{ python }} scripts/test-fast.py

# Run just the headless UI tests.
test-ui:
    {{ python }} scripts/test-fast.py -p kopipe-ui --lib

# Run the UI tests whose names contain settings.
settings:
    {{ python }} scripts/test-fast.py -p kopipe-ui --lib settings

# Regenerate the shortcut references from the bindings.
sync:
    {{ python }} scripts/docs.py --write

# Check the shortcut references and internal site links.
docs:
    {{ python }} scripts/docs.py

# Check the shell scripts and require clean Clippy diagnostics.
lint:
    bash .github/scripts/lint-shell.sh cargo run --quiet --locked --profile fast --bin kopipe --
    cargo clippy --workspace --all-targets --locked --profile fast -- -D warnings

# Capture and compare the popup, details and settings on a virtual display.
[linux]
screenshot:
    bash scripts/screenshot.sh

# Review and update Linux screenshot references after an intentional UI change.
[linux]
update-screenshots:
    bash scripts/screenshot.sh --update

# Run the pre-commit checks and the full workspace suite using the shared fast profile.
verify: docs lint
    {{ python }} .github/scripts/test-fast-runner.py
    {{ python }} .github/scripts/test-dev.py
    {{ python }} scripts/test-fast.py
    {{ if os() == "linux" { "bash .github/scripts/test-install.sh && just screenshot" } else { "" } }}
