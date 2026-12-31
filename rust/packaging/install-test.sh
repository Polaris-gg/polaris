#!/bin/sh
# Tries install.sh with a made-up release, on Linux and macOS:
#   sh rust/packaging/install-test.sh          (SH=bash tries it with another shell)
# Everything lies in a temporary folder, also the home folder: nothing is loaded from the
# net, and nothing of yours is touched.
# shellcheck disable=SC2086 # $SH may be a command with an option
set -eu

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/polaris-install-test.XXXXXX")
trap 'rm -rf "$work"' 0
mkdir "$work/home" "$work/release" "$work/made"
export HOME="$work/home" POLARIS_DOWNLOAD_BASE="file://$work/release"
unset XDG_DATA_HOME POLARIS_BIN_DIR POLARIS_TAG POLARIS_REPO POLARIS_HOME SUDO_USER NO_COLOR || true
os=$(uname -s)
SH=${SH:-sh}

fail() {
  echo "FAILED: $1" >&2
  echo "--- what install.sh said" >&2
  cat "$work/said" >&2
  exit 1
}
run() { $SH "$here/install.sh" "$@" >"$work/said" 2>&1; }
says() { grep -qF -- "$1" "$work/said" || fail "it does not say: $1"; }

# On a terminal of 100 columns, as a person sees it.
seen() {
  export TERM=xterm-256color LC_ALL="$utf8"
  case $os in
    Darwin) script -q "$work/said" $SH "$here/install.sh" "$@" </dev/null >/dev/null ;;
    *) script -qec "stty cols 100; $SH '$here/install.sh' $*" "$work/said" </dev/null >/dev/null ;;
  esac
}
case $os in Darwin) utf8=en_US.UTF-8 ;; *) utf8=C.UTF-8 ;; esac

checksum() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | awk '{ print $1 "  file" }' >"$1.sha256"
}

pack() { # version
  if [ "$os" = Darwin ]; then
    package=$work/release/Polaris-macos-universal.zip
    made="$work/made/Polaris Rust.app"
    mkdir -p "$made/Contents/MacOS"
    printf '#!/bin/sh\necho "Polaris %s"\n' "$1" >"$made/Contents/MacOS/polaris"
    chmod 755 "$made/Contents/MacOS/polaris"
    cat >"$made/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.polaris.rust</string>
<key>CFBundleShortVersionString</key><string>$1</string>
</dict></plist>
PLIST
    rm -f "$package"
    ditto -c -k --keepParent "$made" "$package"
  else
    case $(uname -m) in aarch64 | arm64) arch=aarch64 ;; *) arch=x86_64 ;; esac
    package=$work/release/Polaris-linux-$arch.tar.gz
    printf '#!/bin/sh\n# polaris-rust\necho "Polaris %s"\n' "$1" >"$work/made/polaris-rust"
    chmod 755 "$work/made/polaris-rust"
    tar -czf "$package" -C "$work/made" polaris-rust
  fi
  checksum "$package"
}

if [ "$os" = Darwin ]; then
  folder="$HOME/Applications"
  installed="$folder/Polaris Rust.app"
  version() { sh "$installed/Contents/MacOS/polaris" --version; }
else
  folder="$HOME/.local/bin"
  installed="$folder/polaris"
  version() { "$installed" --version; }
fi
is() { [ "$(version)" = "Polaris $1" ] || fail "$1 is not there"; }

pack 9.9.1
run --dir "$folder" || fail "installing"
is 9.9.1
says "The checksum is right"
says "Installed: $installed"
says "Polaris is ready."
if grep -q "$(printf '\033')" "$work/said"; then fail "there are colors in a pipe"; fi

pack 9.9.2
run --dir="$folder" || fail "updating"
is 9.9.2
says Updated
says "Polaris is up to date."
# Nothing is left lying beside it.
[ "$(find "$folder" -mindepth 1 -maxdepth 1 | wc -l | tr -d ' ')" = 1 ] || fail "there is something beside $installed"

run --dir "$folder" --version rust-latest || fail "installing one by its name"
says "Replaced: $installed"

# A damaged download changes nothing.
pack 9.9.3
echo "0000 file" >"$package.sha256"
if run --dir "$folder"; then fail "a wrong checksum was taken"; fi
says "the checksum of"
is 9.9.2

# Nor does one that is not there.
rm "$package"
if run --dir "$folder"; then fail "installed without a package"; fi
says "could not download"
is 9.9.2

# A script that is cut off on its way does nothing.
pack 9.9.4
bytes=$(wc -c <"$here/install.sh")
for part in 30 60 90 99; do
  head -c $((bytes * part / 100)) "$here/install.sh" | $SH -s -- --dir "$folder" >"$work/said" 2>&1 || true
  is 9.9.2
done

if run --nonsense; then fail "an unknown option was taken"; fi
says "unknown option: --nonsense"

# What a person sees: the star, a bar, signs, and the cursor again at the end.
if command -v script >/dev/null 2>&1; then
  seen --dir "$folder" || fail "installing on a terminal"
  is 9.9.4
  says "✓"
  says "$(printf '\033')[?25h"
  [ "$os" = Darwin ] || says "▀"
fi

if [ "$os" != Darwin ]; then
  # Other programs are called polaris, too.
  mkdir "$work/other"
  echo "something else" >"$work/other/polaris"
  if run --dir "$work/other"; then fail "another program was written over"; fi
  says "there is another program at"
  run --dir "$work/other" --uninstall || fail "uninstalling where another program is"
  says "it stays"
  [ "$(cat "$work/other/polaris")" = "something else" ] || fail "another program was changed"
fi

run --dir "$folder" --uninstall || fail "uninstalling"
says "Removed $installed"
[ ! -e "$installed" ] || fail "it is still there"
run --dir "$folder" --uninstall || fail "uninstalling twice"
says "nothing to remove"

echo "install.sh: all right on $os"
