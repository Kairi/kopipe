#!/usr/bin/env bash
set -euo pipefail

# A manual dispatch, an unknown base or a diff error must keep the build matrix.
base=${1:-}
if [[ -n $base ]] && git diff --quiet --no-renames "$base" HEAD -- . \
    ':(exclude)site/' ':(exclude)docs/' ':(exclude)README.md' ':(exclude)CHANGELOG.md' ':(exclude)AGENTS.md'
then
    echo build=false
else
    echo build=true
fi
