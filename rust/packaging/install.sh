#!/bin/sh
# Installs Polaris (the native Rust app) on Linux and macOS from a GitHub release.
#   curl -fsSL https://raw.githubusercontent.com/polaris-gg/polaris/main/rust/packaging/install.sh | sh
# On Linux it puts the plain program into ~/.local/bin (--deb and --appimage take another
# package), on a Mac the app into Applications. --version TAG picks the release.
#
# Everything is in functions and the last line starts them, so a script that is cut off
# on its way here does nothing. install-test.sh tries it with a made-up release.
set -eu

repo=${POLARIS_REPO:-polaris-gg/polaris}
tag=${POLARIS_TAG:-latest}
mode=tar
dir=
uninstall=0
removed=0
placed=0
# What has to go, or to come back, when this ends early.
tmp='' new='' old='' dest='' job='' into=''

usage() {
  cat <<EOF
Install Polaris (the native Rust app) on Linux or macOS.

  curl -fsSL https://raw.githubusercontent.com/polaris-gg/polaris/main/rust/packaging/install.sh | sh

Downloads the latest release and checks it. On Linux the program goes into ~/.local/bin
as "polaris"; on a Mac the app goes into Applications. Run the same line again to update.

Options, after "sh -s --":
  --version TAG  install this release: a number such as 0.2.0, or rust-latest for the
                 newest build of main (default: the latest release)
  --dir DIR      install into DIR
  --deb          Linux: the .deb package instead (Debian, Ubuntu; uses sudo)
  --appimage     Linux: the AppImage instead
  --uninstall    remove Polaris again; your threads and settings stay
  --help         show this help

Environment:
  POLARIS_DOWNLOAD_BASE  download URL prefix to use instead of GitHub
                         (https://github.com/$repo/releases/download/\$tag)
  NO_COLOR               no colors
EOF
}

# --- How it looks ---------------------------------------------------------------------

# Colors, signs and the star are for people: a pipe, a log or a plain terminal gets the
# same words without them.
look() {
  esc=$(printf '\033')
  tty=0 fine=0 color=0 cols=80
  bold='' dim='' green='' yellow='' red='' plain=''
  yes='*' no='x' arrow='>' star='*'
  case ${LC_ALL:-${LC_CTYPE:-${LANG:-}}} in
    *[Uu][Tt][Ff]-8* | *[Uu][Tt][Ff]8*) fine=1 yes='✓' no='✗' arrow='→' star='✦' ;;
  esac
  if [ -t 1 ] && [ "${TERM:-dumb}" != dumb ]; then
    tty=1
    cols=$({ stty size </dev/tty; } 2>/dev/null | awk '{ print $2 + 0 }')
    [ "${cols:-0}" -gt 0 ] || cols=80
    if [ -z "${NO_COLOR:-}" ]; then
      color=16
      bold="${esc}[1m" dim="${esc}[2m" green="${esc}[32m" yellow="${esc}[33m" red="${esc}[31m" plain="${esc}[0m"
      case "$TERM ${COLORTERM:-}" in
        *256color* | *truecolor* | *24bit* | *kitty* | *ghostty*) color=256 green="${esc}[38;5;36m" ;;
      esac
    fi
  fi
}

# The star of Polaris's icon. A letter is a dot (g green, w white, k dark), and a line of
# the terminal shows two rows of them.
hello() {
  [ "$tty" = 1 ] || return 0
  if [ "$color$fine" != 2561 ] || [ "$cols" -lt 62 ]; then
    printf '\n  %sPolaris%s\n  One home for all your coding agents\n\n' "$bold" "$plain"
    return 0
  fi
  echo
  awk -v esc="$esc" -v words="    ·            ✦|                           ·|@Polaris|One home for all your coding agents||  ✦             ·|                               ✦|         ·" '
    function dot(c) { return c == "g" ? 29 : c == "w" ? 231 : 232 }
    BEGIN { split(words, beside, "|") }
    NR % 2 { up = $0; next }
    {
      line = "  "
      for (i = 1; i <= length($0); i++) {
        a = substr(up, i, 1); b = substr($0, i, 1)
        if (a == "." && b == ".") line = line " "
        else if (a == ".") line = line esc "[38;5;" dot(b) "m▄" esc "[0m"
        else if (b == ".") line = line esc "[38;5;" dot(a) "m▀" esc "[0m"
        else line = line esc "[38;5;" dot(a) ";48;5;" dot(b) "m▀" esc "[0m"
      }
      say = beside[NR / 2]
      if (sub(/^@/, "", say)) say = esc "[1m" say esc "[0m"
      else if (say !~ /[a-z]/) say = esc "[38;5;72m" say esc "[0m"
      print line "   " say
    }' <<'DOTS'
.gggggggggggggggg.
ggggggggwwgggggggg
gggggggwwwwggggggg
gggggggwwwwggggggg
ggggggwwwwwwgggggg
ggwwwwwwwwwwwwwwgg
ggwwwwwwwwwwwwwwgg
gggwwwwkwwkwwwwggg
ggggwwwkwwkwwwgggg
ggggwwwwkkwwwwgggg
gggggwwwwwwwwggggg
ggggwwwwwwwwwwgggg
ggggwwwwwwwwwwgggg
ggggwwwggggwwwgggg
gggggggggggggggggg
.gggggggggggggggg.
DOTS
  echo
}

step() { # something is done
  if [ "$tty" = 1 ]; then printf '  %s%s%s %s\n' "$green" "$yes" "$plain" "$1"; else printf '%s\n' "$1"; fi
}
note() { # something to know
  if [ "$tty" = 1 ]; then printf '  %s!%s %s\n' "$yellow" "$plain" "$1"; else printf 'Note: %s\n' "$1"; fi
}
more() { # and what belongs to it
  if [ "$tty" = 1 ]; then printf '    %s\n' "$1"; else printf '%s\n' "$1"; fi
}
row() { # name, words
  if [ "$tty" = 1 ]; then printf '  %s%-8s%s %s\n' "$green" "$1" "$plain" "$2"; else printf '%s: %s\n' "$1" "$2"; fi
}
headline() {
  if [ "$tty" = 1 ]; then printf '\n  %s%s%s %s%s%s\n\n' "$green" "$star" "$plain" "$bold" "$1" "$plain"; else printf '%s.\n' "$1"; fi
}
short() { # a path, with ~ for your home folder where a person reads it
  case $tty$1 in 1"$HOME"/*) printf '~%s' "${1#"$HOME"}" ;; *) printf '%s' "$1" ;; esac
}
# The last words: how to go on after the first time, or the little that an update needs.
finish() { # how to start it, to update it, to remove it
  if [ "$was" = Updated ]; then
    headline "Polaris is up to date"
    more "If it is open, quit it and open it again."
    return
  fi
  headline "Polaris is ready"
  row Start "$1"
  row Agents "Settings $arrow Providers finds the ones you have and signs you in"
  row Updates "$2"
  row Remove "$3"
}
die() { # what went wrong, what helps (any number of lines)
  what=$1
  shift
  if [ -t 2 ] && [ "$tty" = 1 ]; then
    printf '  %s%s%s %s\n' "$red" "$no" "$plain" "$what" >&2
    for line in "$@"; do printf '    %s\n' "$line" >&2; done
  else
    printf 'polaris-install: %s\n' "$what" >&2
    for line in "$@"; do printf '%s\n' "$line" >&2; done
  fi
  exit 1
}

# --- When it ends ---------------------------------------------------------------------

cleanup() {
  [ -z "$job" ] || kill "$job" 2>/dev/null || true
  if [ -n "$old" ] && [ ! -e "$dest" ]; then mv "$old" "$dest" || true; fi
  [ -z "$new" ] || rm -rf "$new"
  [ -z "$tmp" ] || rm -rf "$tmp"
  [ "$tty" = 0 ] || printf '%s' "${esc}[?25h"
}
stopped() {
  [ "$placed" = 1 ] || printf '\n  Stopped. Nothing was installed.\n' >&2
  exit 130
}
nap() { sleep 0.1 2>/dev/null || sleep 1; }

options() {
  while [ $# -gt 0 ]; do
    case $1 in
      --deb) mode=deb ;;
      --appimage) mode=appimage ;;
      --tar) mode=tar ;;
      --dir)
        [ $# -ge 2 ] || die "--dir needs a folder"
        dir=$2
        shift
        ;;
      --dir=*) dir=${1#*=} ;;
      --version)
        [ $# -ge 2 ] || die "--version needs a release, such as 0.2.0"
        tag=$2
        shift
        ;;
      --version=*) tag=${1#*=} ;;
      --uninstall) uninstall=1 ;;
      --help | -h)
        usage
        exit 0
        ;;
      *) die "unknown option: $1" "--help shows the ones there are." ;;
    esac
    shift
  done
  # shellcheck disable=SC2088 # a ~ that no shell has read yet, as in --dir=~/bin
  case $dir in
    "~") dir=$HOME ;;
    "~/"*) dir=$HOME/${dir#??} ;;
  esac
}

# --- This computer --------------------------------------------------------------------

computer() {
  os=$(uname -s 2>/dev/null || echo unknown)
  case $os in
    Linux) linux_fits ;;
    Darwin) mac_fits ;;
    MINGW* | MSYS* | CYGWIN*) die "this script is for Linux and macOS. On Windows, take the installer:" "https://github.com/$repo/releases/latest/download/Polaris-windows-x86_64-setup.exe" ;;
    *) die "there is no Polaris for $os. What there is:" "https://github.com/$repo/releases" ;;
  esac
}

linux_fits() {
  machine=$(uname -m)
  case $machine in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) die "there is no Linux build for $machine, only for x86_64 and aarch64" ;;
  esac
  if command -v ldd >/dev/null 2>&1 && ldd --version 2>&1 | head -n 1 | grep -qi musl; then
    die "the Linux builds need glibc 2.35 or newer and do not run on musl systems (such as Alpine)"
  fi
  glibc=
  if command -v getconf >/dev/null 2>&1; then
    [ "$(getconf LONG_BIT 2>/dev/null || echo 64)" != 32 ] || die "this Linux has 32 bits, and Polaris needs 64"
    glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{ print $2 }' || true)
  fi
  if [ -n "$glibc" ] && ! awk -v v="$glibc" 'BEGIN { split(v, a, "."); exit !((a[1] + 0 > 2) || (a[1] + 0 == 2 && a[2] + 0 >= 35)) }'; then
    die "the Linux builds need glibc 2.35 or newer (this system has $glibc)" "Ubuntu 22.04, Debian 12, Fedora 36 and everything after them have it."
  fi
  step "Linux on $arch${glibc:+, glibc $glibc}"
}

mac_fits() {
  [ "$mode" = tar ] || die "--$mode is for Linux" "On a Mac, leave it out: you get the app."
  macos=$(sw_vers -productVersion 2>/dev/null || echo 11)
  case $macos in
    10.16*) ;; # what macOS 11 and later call themselves to old programs
    10.*) die "Polaris needs macOS 11 or later (this Mac has $macos)" ;;
  esac
  step "macOS $macos"
}

# --- Downloading ----------------------------------------------------------------------

loaders() {
  loader=curl
  # A curl from snap may not write into /tmp.
  case $(command -v curl 2>/dev/null || true) in '' | /snap/*) loader=wget ;; esac
  command -v "$loader" >/dev/null 2>&1 || die "this needs curl or wget (a curl from snap does not work)"
}

# The release's own name instead of "latest", so that a package and its checksum come from
# the same one. A bare number is a numbered release.
release() {
  case $tag in
    latest)
      if [ -z "${POLARIS_DOWNLOAD_BASE:-}" ] && [ "$loader" = curl ]; then
        to=$(curl -fsSLI --connect-timeout 20 --max-time 40 -o /dev/null -w '%{url_effective}' "https://github.com/$repo/releases/latest" 2>/dev/null || true)
        case $to in */releases/tag/?*) tag=${to##*/} ;; esac
      fi
      ;;
    [0-9]*) tag=rust-v$tag ;;
    v[0-9]*) tag=rust-$tag ;;
  esac
  base=https://github.com/$repo/releases/download/$tag
  case $tag in
    rust-v*) name="Polaris ${tag#rust-v}" ;;
    rust-latest) name="Polaris, the newest build of main" ;;
    latest) name=Polaris base=https://github.com/$repo/releases/latest/download ;;
    *) name="Polaris $tag" ;;
  esac
  base=${POLARIS_DOWNLOAD_BASE:-$base}
}

get() { # address, file
  if [ "$loader" = curl ]; then
    $into curl -fsSL --retry 3 --connect-timeout 20 -o "$2" "$1" 2>"$tmp/why"
  else
    $into wget -q --tries=3 --timeout=20 -O "$2" "$1" 2>"$tmp/why"
  fi
}

size() { # address: its bytes, 0 when nobody says
  [ "$loader" = curl ] || {
    echo 0
    return 0
  }
  curl -fsSLI --connect-timeout 20 --max-time 40 "$1" 2>/dev/null | tr -d '\r' |
    awk 'tolower($1) == "content-length:" { n = $2 } END { print n + 0 }'
}

bar() { # bytes that are here, bytes in all
  awk -v got="$1" -v all="$2" -v on="$green" -v off="$dim" -v plain="$plain" -v fine="$fine" -v rest="${esc}[K" 'BEGIN {
    wide = 28; done = all > 0 ? int(wide * got / all) : 0
    if (done > wide) done = wide
    line = on
    for (i = 0; i < wide; i++) {
      if (i == done) line = line plain off
      line = line (i < done ? (fine ? "━" : "#") : (fine ? "─" : "-"))
    }
    if (all > 0) printf "\r  %s%s %3d %%  %.0f of %.0f MB%s", line, plain, 100 * got / all, got / 1000000, all / 1000000, rest
    else printf "\r  Downloading, %.1f MB so far%s", got / 1000000, rest
  }'
}

# The same as `get`, with a bar where a person looks on.
get_shown() {
  if [ "$tty" = 0 ]; then
    get "$1" "$2"
    return
  fi
  all=$(size "$1")
  # As `exec`, so that the number of the job is the loader's own.
  into=exec
  get "$1" "$2" &
  job=$!
  into=
  printf '%s' "${esc}[?25l"
  while kill -0 "$job" 2>/dev/null; do
    bar "$({ wc -c <"$2"; } 2>/dev/null || echo 0)" "$all"
    nap
  done
  code=0
  wait "$job" || code=$?
  job=
  printf '\r%s' "${esc}[K${esc}[?25h"
  return "$code"
}

not_got() { # exit code, file
  case $loader$1 in
    curl22 | wget8) die "GitHub has no $2 for $tag" "Which releases there are: https://github.com/$repo/releases" ;;
  esac
  why=$(tail -n 1 "$tmp/why")
  die "could not download $base/$2" ${why:+"$why"} "Is this computer online? Then try again in a minute."
}

sum() { # file: its SHA-256, or nothing without a program for it
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{ print $1 }'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{ print $1 }'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$1" | awk '{ print $NF }'
  fi
}

# Loads a package into $tmp and compares its checksum. The files of rust-latest are replaced
# with every change to main, maybe right between two downloads: hence the second try.
download() { # file
  for try in 1 2; do
    get "$base/$1.sha256" "$tmp/$1.sha256" || not_got $? "$1"
    get_shown "$base/$1" "$tmp/$1" || not_got $? "$1"
    expected=$(awk 'NR == 1 { print $1 }' "$tmp/$1.sha256")
    actual=$(sum "$tmp/$1")
    if [ -z "$actual" ] || [ "$expected" = "$actual" ]; then break; fi
    [ "$try" = 1 ] || die "the checksum of $1 is wrong, so the download is damaged" "Nothing was installed. Try again in a few minutes."
  done
  step "Downloaded $name ($(wc -c <"$tmp/$1" | awk '{ printf "%.0f MB", $1 / 1000000 }'))"
  if [ -n "$actual" ]; then step "The checksum is right"; else note "No program here can make SHA-256 checksums, so the download was not checked."; fi
}

# --- Linux ----------------------------------------------------------------------------

# There are other programs called polaris. Ours names its menu entry, an AppImage its AppRun.
ours() { LC_ALL=C grep -q -e polaris-rust -e AppRun "$1" 2>/dev/null; }

linux() {
  dir=${dir:-${POLARIS_BIN_DIR:-$HOME/.local/bin}}
  case $mode in
    appimage) asset=Polaris-linux-$arch.AppImage ;;
    deb)
      deb
      return
      ;;
    *) asset=Polaris-linux-$arch.tar.gz ;;
  esac
  dest=$dir/polaris
  [ ! -d "$dest" ] || die "$dest is a folder" "Choose another place with --dir."
  was=Installed
  if [ -e "$dest" ]; then
    was=Updated
    ours "$dest" || die "there is another program at $dest" "It stays as it is. Choose another folder with --dir."
  fi
  download "$asset"
  from=$tmp/$asset
  if [ "$mode" = tar ]; then
    mkdir "$tmp/unpack"
    tar -xzf "$tmp/$asset" -C "$tmp/unpack" || die "could not unpack $asset"
    from=$tmp/unpack/polaris-rust
  fi
  mkdir -p "$dir" || die "could not make the folder $dir"
  # In one move at the end: a full disk or a running Polaris never leaves half a program.
  new=$dir/.polaris-new.$$
  if ! cp "$from" "$new" || ! chmod 755 "$new" || ! mv -f "$new" "$dest"; then
    die "could not write $dest" "Choose a folder of your own with --dir."
  fi
  new='' placed=1
  step "$was: $(short "$dest")"
  libraries "$dest"
  starts "$dest"

  run=$dest other=
  case ":$PATH:" in
    *":$dir:"*)
      other=$(command -v polaris 2>/dev/null || true)
      [ "$other" != "$dest" ] || run=polaris
      ;;
  esac
  finish "$(short "$run")   (the first start adds it to your app menu)" \
    "Settings $arrow Updates, or this line again" "this line with  -s -- --uninstall  at its end"
  if [ "$run" != polaris ]; then
    [ "$tty" = 0 ] || echo
    if [ -n "$other" ]; then
      note "Typing polaris starts $other, which comes first in your PATH."
    else
      in_path
    fi
  fi
}

in_path() {
  note "To start it by typing polaris, add its folder to your PATH:"
  case ${SHELL:-} in
    */fish) more "fish_add_path \"$dir\"" ;;
    */zsh) more "echo 'export PATH=\"$dir:\$PATH\"' >> ~/.zshrc" ;;
    */bash) more "echo 'export PATH=\"$dir:\$PATH\"' >> ~/.bashrc" ;;
    *) more "export PATH=\"$dir:\$PATH\"" ;;
  esac
}

# What a build needs from the system, by the names this system has for it.
libraries() { # program
  command -v ldd >/dev/null 2>&1 || return 0
  gone=$(ldd "$1" 2>/dev/null | awk '/not found/ { print $1 }' | sort -u | tr '\n' ' ' || true)
  [ -n "$gone" ] || return 0
  note "Polaris cannot start yet: this system lacks ${gone% }. Install it with"
  if command -v apt-get >/dev/null 2>&1; then
    more "sudo apt install libfontconfig1 libxkbcommon0 libwayland-client0 libvulkan1"
  elif command -v dnf >/dev/null 2>&1; then
    more "sudo dnf install fontconfig libxkbcommon libwayland-client vulkan-loader"
  elif command -v pacman >/dev/null 2>&1; then
    more "sudo pacman -S fontconfig libxkbcommon wayland vulkan-icd-loader"
  elif command -v zypper >/dev/null 2>&1; then
    more "sudo zypper install libfontconfig1 libxkbcommon0 libwayland-client0 libvulkan1"
  else
    more "your package manager: fontconfig, libxkbcommon, libwayland-client, vulkan-loader"
  fi
}

# Asks the program for its version: without a screen, with a data folder of its own and for
# ten seconds at most, as builds before 0.2.0 do not know the question and would start.
starts() { # program
  DISPLAY='' WAYLAND_DISPLAY='' POLARIS_HOME="$tmp/home" POLARIS_NO_DESKTOP_ENTRY=1 "$1" --version >"$tmp/said" 2>"$tmp/why" </dev/null &
  job=$!
  left=100
  while kill -0 "$job" 2>/dev/null && [ "$left" -gt 0 ]; do
    nap
    left=$((left - 1))
  done
  kill "$job" 2>/dev/null || true
  wait "$job" 2>/dev/null || true
  job=
  said=$(head -n 1 "$tmp/said")
  case $said in
    "Polaris "*) step "It runs here: $said" ;;
    *)
      if [ "$mode" = appimage ] && grep -qi fuse "$tmp/why"; then
        note "AppImages need FUSE, which this system lacks. Without it, start Polaris with"
        more "$1 --appimage-extract-and-run"
      fi
      ;;
  esac
}

run_root() {
  if [ "$(id -u)" = 0 ]; then
    "$@"
  elif command -v sudo >/dev/null 2>&1; then
    sudo "$@"
  else
    die "a .deb needs root" "Install sudo, run this as root, or leave --deb out."
  fi
}

deb() {
  asset=Polaris-linux-$arch.deb
  if command -v apt-get >/dev/null 2>&1; then
    with="apt-get install -y"
  elif command -v dpkg >/dev/null 2>&1; then
    with="dpkg -i"
  else
    die "the .deb is for Debian and Ubuntu" "Leave --deb out, or take --appimage."
  fi
  download "$asset"
  # apt reads the package as a user of its own.
  chmod 755 "$tmp"
  chmod 644 "$tmp/$asset"
  was=Installed
  if dpkg -s polaris-rust >/dev/null 2>&1; then was=Updated; fi
  [ "$(id -u)" = 0 ] || more "Installing the package. sudo may ask for your password."
  placed=1
  # shellcheck disable=SC2086 # a command and its options
  if ! run_root $with "$tmp/$asset" >"$tmp/log"; then
    cat "$tmp/log" >&2
    die "${with%% *} could not install the package"
  fi
  step "$was: the package polaris-rust"
  finish "polaris-rust, or Polaris in your app menu" \
    "this line again: the package belongs to your system" "sudo apt remove polaris-rust"
}

linux_remove() {
  dir=${dir:-${POLARIS_BIN_DIR:-$HOME/.local/bin}}
  share=${XDG_DATA_HOME:-$HOME/.local/share}
  if [ -e "$dir/polaris" ] && ! ours "$dir/polaris"; then
    note "$dir/polaris is another program: it stays."
  else
    remove "$dir/polaris"
  fi
  remove "$share/applications/polaris-rust.desktop"
  remove "$share/icons/hicolor/256x256/apps/polaris-rust.png"
  if [ "$removed" = 1 ] && command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$share/applications" >/dev/null 2>&1 || true
  fi
  if command -v dpkg >/dev/null 2>&1 && dpkg -s polaris-rust >/dev/null 2>&1; then
    note "The package polaris-rust is still there. Remove it with: sudo apt remove polaris-rust"
  fi
}

# --- macOS ----------------------------------------------------------------------------

app="Polaris Rust.app"

inside() { # app, key: what its Info.plist says
  /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null || true
}

# Where the app is, or goes: the Mac's Applications, or your own if you may not write there.
mac_folder() {
  [ -z "$dir" ] || return 0
  for dir in /Applications "$HOME/Applications"; do
    if [ -d "$dir/$app" ]; then return 0; fi
  done
  if [ -w /Applications ]; then dir=/Applications; fi
}

mac() {
  mac_folder
  download Polaris-macos-universal.zip
  mkdir "$tmp/unpack"
  ditto -xk "$tmp/Polaris-macos-universal.zip" "$tmp/unpack" || die "could not unpack the app"
  from=
  for one in "$tmp/unpack"/*.app; do
    if [ -d "$one" ]; then from=$one; fi
  done
  [ -n "$from" ] || die "there is no app in the package"
  app=${from##*/}
  dest=$dir/$app
  version=$(inside "$from" CFBundleShortVersionString)
  was=Installed before=
  if [ -d "$dest" ]; then was=Updated before=$(inside "$dest" CFBundleShortVersionString); fi
  mkdir -p "$dir" || die "could not make the folder $dir"
  # The new app lies ready beside the old one before that one goes.
  new=$dir/.polaris-new.$$
  ditto "$from" "$new" || die "could not write into $dir" "Choose a folder of your own: -s -- --dir ~/Applications"
  placed=1
  if [ -d "$dest" ]; then
    old=$dir/.polaris-old.$$
    mv "$dest" "$old" || die "macOS did not let the old app be replaced" \
      "Allow it to your terminal in System Settings $arrow Privacy & Security $arrow App Management," "or put $app into the Trash, and run this line again."
  fi
  mv "$new" "$dest" || die "could not put the app into $dir"
  new=
  if [ -n "$old" ]; then
    rm -rf "$old" 2>/dev/null || note "The old app could not be removed: $old"
    old=
  fi
  if [ -n "$before" ] && [ "$before" != "$version" ]; then
    step "$was from $before to $version: $(short "$dest")"
  else
    step "$was: $(short "$dest")${version:+ ($version)}"
  fi
  finish "open \"$dest\"   (or click it there)" \
    "Settings $arrow Updates, or this line again" "this line with  -s -- --uninstall  at its end"
}

mac_remove() {
  mac_folder
  if [ -d "$dir/$app" ] && [ "$(inside "$dir/$app" CFBundleIdentifier)" != app.polaris.rust ]; then
    note "$dir/$app is another app: it stays."
  else
    remove "$dir/$app"
  fi
}

# --- Both -----------------------------------------------------------------------------

remove() { # file or app
  [ -e "$1" ] || return 0
  rm -rf "$1" || die "could not remove $1"
  step "Removed $(short "$1")"
  removed=1
}

main() {
  look
  options "$@"
  trap cleanup 0
  trap stopped INT
  trap 'exit 1' HUP TERM
  if [ "$uninstall" = 1 ]; then
    case $(uname -s 2>/dev/null) in Darwin) mac_remove ;; *) linux_remove ;; esac
    if [ "$removed" = 1 ]; then
      more "Your threads, projects and settings are still in $(short "${POLARIS_HOME:-$HOME/.polaris}")."
      more "Delete that folder, too, if you do not want them any more."
    else
      more "Found nothing to remove in $dir."
    fi
    exit 0
  fi
  hello
  computer
  if [ -n "${SUDO_USER:-}" ] && [ -z "$dir" ] && [ "$mode" != deb ]; then
    die "run this line without sudo" "It installs into your own folders and needs no root."
  fi
  loaders
  tmp=$(mktemp -d "${TMPDIR:-/tmp}/polaris-install.XXXXXX") || die "could not make a temporary folder"
  release
  case $os in Darwin) mac ;; *) linux ;; esac
  [ "$tty" = 0 ] || echo
}

main "$@"
