#!/usr/bin/env bash
set -euo pipefail

# Run the public installation command against a local release in a fresh home.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export HOME="$work/home" KOPIPE_BIN_DIR="$work/home/Local Tools"
export ARCHIVE="$work/kopipe.tar.gz" PATH="$work/stub:$PATH"
mkdir -p "$KOPIPE_BIN_DIR" "$work/stub"
cat > "$work/stub/curl" <<'SH'
#!/usr/bin/env bash
set -eu
case "$2" in
  *.sha256) [ -z "${NO_CHECKSUM:-}" ] || exit 22; sha256sum "$ARCHIVE" > "$4" ;;
  *.tar.gz) cp "$ARCHIVE" "$4" ;;
  *) exit 22 ;;
esac
SH
chmod +x "$work/stub/curl"

cat > "$work/kopipe" <<'SH'
#!/usr/bin/env bash
echo 'libm.so.6: version GLIBC_2.43 not found' >&2
exit 1
SH
chmod +x "$work/kopipe"
tar -czf "$ARCHIVE" -C "$work" kopipe
echo 'previous installation' > "$KOPIPE_BIN_DIR/kopipe"
if bash install.sh 2> "$work/error"; then
  echo 'An incompatible binary should fail before setup' >&2
  exit 1
fi
grep -q GLIBC_2.43 "$work/error"
grep -qx 'previous installation' "$KOPIPE_BIN_DIR/kopipe"

cat > "$work/kopipe" <<'SH'
#!/usr/bin/env bash
set -eu
case "$1" in
  --help) exit 0 ;;
  setup) printf '%s\n' "$0" "$*" >> "$HOME/setup" ;;
  *) exit 1 ;;
esac
SH
chmod +x "$work/kopipe"
tar -czf "$ARCHIVE" -C "$work" kopipe
bash install.sh --no-bindings --no-service
printf '%s\n' "$KOPIPE_BIN_DIR/kopipe" 'setup --no-bindings --no-service' | diff -u - "$HOME/setup"
installed=$(ls -A "$KOPIPE_BIN_DIR")
test "$installed" = kopipe

# A download that cannot be checked is not installed.
rm "$HOME/setup"
if NO_CHECKSUM=1 bash install.sh 2> "$work/error"; then exit 1; fi
grep -q 'Could not download the checksum' "$work/error"
test ! -e "$HOME/setup"

# Missing archives can only fall back to a source tree beside the installer.
export SOURCE_DIR="$work/source tree"
mkdir -p "$SOURCE_DIR/target/release"
cp install.sh "$SOURCE_DIR/"
export ARCHIVE="$work/missing.tar.gz"
if bash "$SOURCE_DIR/install.sh" 2> "$work/error"; then exit 1; fi
grep -q 'no local Cargo.toml' "$work/error"
touch "$SOURCE_DIR/Cargo.toml"
cat > "$work/stub/cargo" <<'SH'
#!/usr/bin/env bash
set -eu
test "${!#}" = "$SOURCE_DIR/Cargo.toml"
cp "$KOPIPE_BIN_DIR/kopipe" "$SOURCE_DIR/target/release/kopipe"
SH
chmod +x "$work/stub/cargo"
bash "$SOURCE_DIR/install.sh" --no-service
tail -n 1 "$HOME/setup" | grep -qx 'setup --no-service'
