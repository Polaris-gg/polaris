#!/bin/sh
# The title and the notes of the rolling `rust-latest` release, so its page says what
# its files are: the commit of `main` they were built from, how to install them, and
# what changed since the last numbered release (`rust-v*`).
#
#   release-notes.sh title <owner/repo> <commit>
#   release-notes.sh notes <owner/repo> <commit> [most changes listed, 40]
#
# Run it in a clone that has the history and the tags. One line for each commit on
# `main` itself: a merged pull request by its title, anything else by its subject.
set -eu

what=${1:?title or notes}
repo=${2:?owner/repo}
commit=$(git rev-parse --verify --quiet "${3:?commit}^{commit}") || { echo "release-notes.sh: no commit $3 here" >&2; exit 1; }
most=${4:-40}

# The commit's own time, in UTC whatever this machine's time zone is.
when() {
  TZ=UTC0 git log -1 --date="format-local:$1" --format=%cd "$commit"
}

if [ "$what" = title ]; then
  echo "Polaris Rust (latest main build, $(when '%d %b %Y'))"
  exit 0
fi
[ "$what" = notes ] || { echo "release-notes.sh: title or notes, not $what" >&2; exit 1; }

short=$(git rev-parse --short=7 "$commit")
last=$(git describe --tags --match 'rust-v*' --abbrev=0 "$commit" 2>/dev/null || true)

cat <<NOTES
Built from \`main\` at [\`$short\`](https://github.com/$repo/commit/$commit) ($(when '%d %b %Y, %H:%M UTC')). Every build of \`main\` replaces the files below, so this release always holds the newest Polaris. The numbered releases (\`rust-v*\`) keep theirs.

### Install

| System | File |
| --- | --- |
| Windows, x64 | \`Polaris-windows-x86_64-setup.exe\` (installer) or \`Polaris-windows-x86_64.zip\` |
| Windows, ARM64 | \`Polaris-windows-aarch64-setup.exe\` or \`Polaris-windows-aarch64.zip\` |
| macOS 11 or later | \`Polaris-macos-universal.dmg\` or \`.zip\` (Intel and Apple silicon) |
| Linux, x86_64 and ARM64 | \`.AppImage\`, \`.deb\` or \`.tar.gz\` |

macOS and Linux in one line: \`curl -fsSL https://raw.githubusercontent.com/polaris-gg/polaris/main/rust/packaging/install.sh | sh\`

Nothing is signed by Apple or Microsoft. On Windows, SmartScreen shows "Windows protected your PC": click **More info**, then **Run anyway**. On macOS, the line above spares you the question; an app from the disk image is let in under **System Settings → Privacy & Security → Open Anyway**, and if macOS says it is damaged, run \`xattr -dr com.apple.quarantine "/Applications/Polaris Rust.app"\`. Each file has its SHA-256 beside it.

NOTES

if [ -n "$last" ]; then
  echo "### Changes since ${last#rust-v}"
  range="$last..$commit"
  all="https://github.com/$repo/compare/$last...$short"
else
  echo "### Latest changes"
  range=$commit
  all="https://github.com/$repo/commits/$commit"
fi
echo

# A record for each commit: subject, then body. `@` is kept from naming (and notifying) anyone.
git log --first-parent --format='%s%x1f%b%x1e' "$range" | awk -v RS='\036' -v FS='\037' -v most="$most" -v all="$all" '
  {
    subject = $1
    gsub(/^[\n\r]+|[\n\r]+$/, "", subject)
    if (subject == "") next
    line = subject
    if (subject ~ /^Merge pull request #[0-9]+ from /) {
      number = subject
      sub(/^Merge pull request #/, "", number)
      sub(/ .*/, "", number)
      title = ""
      parts = split($2, body, "\n")
      for (i = 1; i <= parts && title == ""; i++) {
        gsub(/^[ \t\r]+|[ \t\r]+$/, "", body[i])
        title = body[i]
      }
      if (title == "") {
        # No title was kept: the name of its branch.
        title = subject
        sub(/^Merge pull request #[0-9]+ from [^\/]*\//, "", title)
      }
      line = title " (#" number ")"
    } else if (subject ~ /^Merge (branch|remote-tracking branch|tag) /) {
      next
    }
    gsub(/@/, "@<!-- -->", line)
    n++
    if (n <= most) print "- " line
  }
  END {
    if (n == 0) print "Nothing since then."
    else if (n > most) print "- and [" (n - most) " earlier ones](" all ")"
  }
'
