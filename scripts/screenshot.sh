#!/usr/bin/env bash
# Render only on a private X display. Never send keys to the developer's desktop.
set -euo pipefail
cd "$(dirname "$0")/.."
if (( $# > 1 )) || [[ ${1:-} != "" && $1 != --update ]]; then
    echo "Usage: $0 [--update]" >&2
    exit 2
fi

cargo build --locked --profile fast -p kopipe-ui --example preview
target=$(cargo metadata --locked --no-deps --format-version 1 |
    python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
out="$target/screenshots"
refs=tests/screenshots
mkdir -p "$out"
tmp=$(mktemp -d /tmp/kopipe-ui.XXXXXXXX)
trap 'rm -rf -- "$tmp"' EXIT

env -i PATH="$PATH" HOME="$tmp" TMPDIR="$tmp" LC_ALL=C.UTF-8 LIBGL_ALWAYS_SOFTWARE=1 \
    xvfb-run -a -s "-screen 0 1280x800x24 -dpi 96" bash -s -- \
    "$target/fast/examples/preview" "$out" <<'CAPTURE'
set -euo pipefail
"$1" > "$2/preview.log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true; cat "$2/preview.log"' EXIT
window=$(timeout 15 xdotool search --sync --onlyvisible --name '^Kopipe$')
xdotool mousemove 0 0
timeout 5 xdotool windowfocus --sync "$window"
for view in simple details settings; do
    case "$view" in
        details) xdotool key Tab ;;
        settings) xdotool key ctrl+comma ;;
    esac
    sleep 0.4
    for _ in {1..40}; do
        kill -0 "$pid"
        import -window "$window" "$2/$view.png"
        colors=$(identify -format '%k' "$2/$view.png")
        if (( colors > 20 )); then break; fi
        sleep 0.15
    done
    if (( colors <= 20 )); then echo "Blank $view window" >&2; exit 1; fi
done
CAPTURE

# ImageMagick returns 1 for a mismatch and 2 for a comparison error.
pixels() {
    local metric
    metric=$(LC_ALL=C compare -metric AE -fuzz 4% "$@" 2>&1) || {
        if (( $? != 1 )); then echo "$metric" >&2; return 1; fi
    }
    LC_ALL=C printf '%.0f' "${metric%% *}"
}

simple_width=$(identify -format %w "$out/simple.png")
details_width=$(identify -format %w "$out/details.png")
transition=$(pixels "$out/details.png" "$out/settings.png" null:)
if (( details_width <= simple_width || transition < 1000 )); then
    echo "Preview did not switch between all three views" >&2
    exit 1
fi

status=0
for view in simple details settings; do
    current="$out/$view.png"
    reference="$refs/$view.png"
    diff="$out/$view.diff.png"
    if [[ ${1:-} == --update ]]; then
        mkdir -p "$refs"
        cp "$current" "$reference"
        echo "Updated $reference"
        continue
    fi
    expected=$(identify -format '%wx%h' "$reference")
    actual=$(identify -format '%wx%h' "$current")
    if [[ $expected != "$actual" ]]; then
        echo "$view resized from $expected to $actual. See $current" >&2
        status=1
        continue
    fi
    changed=$(pixels "$reference" "$current" "$diff")
    # The blinking text cursor can differ by a few pixels.
    if (( changed > 48 )); then
        echo "$view differs ($changed pixels). See $current and $diff" >&2
        status=1
    else
        echo "$view matches ($changed pixels differ)"
    fi
done
exit "$status"
