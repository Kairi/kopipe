#!/usr/bin/env bash
set -euo pipefail

shellcheck install.sh omarchy/*.sh omarchy/PKGBUILD .github/scripts/*.sh scripts/*.sh
# The quoted heredoc runs as a separate Bash program inside Xvfb.
sed -n "/<<'CAPTURE'/,/^CAPTURE$/p" scripts/screenshot.sh | sed '1d;$d' | shellcheck -s bash -

if (( $# )); then
    "$@" shell-init bash | shellcheck -s bash -
    "$@" completion bash | shellcheck -s bash -
fi
