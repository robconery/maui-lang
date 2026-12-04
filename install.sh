#!/bin/sh
# Installs the latest `maui` from GitHub Releases into ~/.local/bin.
#
#   curl -fsSL https://raw.githubusercontent.com/robconery/maui-lang/main/install.sh | sh
#
# It downloads one archive for this machine, checks its SHA-256 against the
# checksum published next to it, and copies the binary. Nothing else is touched.

set -eu

repo="robconery/maui-lang"
base="https://github.com/$repo/releases/latest/download"
dest="$HOME/.local/bin"

fail() {
  printf 'error: %s\n  fix: %s\n' "$1" "$2" >&2
  exit 1
}

case "$(uname -s)" in
  Darwin) os="apple-darwin" ;;
  Linux) os="unknown-linux-gnu" ;;
  *) fail "no prebuilt maui for $(uname -s)" "on Windows, download maui-x86_64-pc-windows-msvc.zip from https://github.com/$repo/releases" ;;
esac

case "$(uname -m)" in
  x86_64 | amd64) arch="x86_64" ;;
  arm64 | aarch64) arch="aarch64" ;;
  *) fail "no prebuilt maui for $(uname -m)" "build from source: https://github.com/$repo#building-from-source" ;;
esac

# An Intel shell on Apple silicon (Rosetta) still gets the native binary.
if [ "$os" = "apple-darwin" ] && [ "$arch" = "x86_64" ] &&
  [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
  arch="aarch64"
fi

command -v curl >/dev/null || fail "curl is not installed" "install curl and run this again"

name="maui-$arch-$os"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

printf 'Fetching %s\n' "$name.tar.gz"
curl -fsSL "$base/$name.tar.gz" -o "$tmp/$name.tar.gz" ||
  fail "could not download $base/$name.tar.gz" "check https://github.com/$repo/releases for a published release"
curl -fsSL "$base/$name.tar.gz.sha256" -o "$tmp/$name.tar.gz.sha256" ||
  fail "could not download the checksum for $name.tar.gz" "try again; if it persists, open an issue"

want="$(cut -d ' ' -f 1 <"$tmp/$name.tar.gz.sha256")"
if command -v sha256sum >/dev/null; then
  got="$(sha256sum "$tmp/$name.tar.gz" | cut -d ' ' -f 1)"
else
  got="$(shasum -a 256 "$tmp/$name.tar.gz" | cut -d ' ' -f 1)"
fi
[ "$want" = "$got" ] || fail "checksum mismatch for $name.tar.gz" "do not use this download; try again, and open an issue if it repeats"

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
mkdir -p "$dest"
cp "$tmp/$name/maui" "$dest/maui"
chmod 755 "$dest/maui"

printf 'Installed maui to %s/maui\n' "$dest"
case ":$PATH:" in
  *":$dest:"*) printf 'Run `maui new hello` to start.\n' ;;
  *) printf '%s is not on your PATH.\n  fix: add `export PATH="%s:$PATH"` to your shell profile, then open a new terminal\n' "$dest" "$dest" ;;
esac
