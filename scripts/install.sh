#!/bin/sh
# Install the Synapse CLI on Linux: a container, a devcontainer, or a server.
#
#   curl -fsSL https://raw.githubusercontent.com/wess/synapse/main/scripts/install.sh | sh
#   ... | sh -s -- --version 1.22.0 --data /synapse --connect
#
# The binary is static (musl), so it runs on Debian, Ubuntu, Alpine, and
# anything else with a Linux kernel. The download is checked against the
# release's published SHA-256 before anything is installed.
set -eu

repo="wess/synapse"
version=""
data="${SYNAPSE_DATA:-}"
connect=0
archive=""
bindir="${SYNAPSE_BIN_DIR:-}"

say() { printf '%s\n' "$*"; }
fail() { printf 'synapse install: %s\n' "$*" >&2; exit 1; }

usage() {
	cat <<'EOF'
Usage: install.sh [--version <x.y.z>] [--data <folder>] [--bin <folder>] [--connect]

  --version <x.y.z>  Install this release rather than the latest
  --data <folder>    Prepare this folder as the store (usually a mounted volume)
                     and make it yours if a fresh volume left it owned by root
  --bin <folder>     Install here (default /usr/local/bin with root or sudo,
                     otherwise ~/.local/bin)
  --connect          Run `synapse connect` afterwards, for the tools installed
  --archive <file>   Install from a downloaded synapse-linux-*.tar.gz
EOF
}

while [ $# -gt 0 ]; do
	case "$1" in
	--version) [ $# -ge 2 ] || fail "--version needs a value"; version="${2#v}"; shift 2 ;;
	--data) [ $# -ge 2 ] || fail "--data needs a value"; data="$2"; shift 2 ;;
	--bin) [ $# -ge 2 ] || fail "--bin needs a value"; bindir="$2"; shift 2 ;;
	--archive) [ $# -ge 2 ] || fail "--archive needs a value"; archive="$2"; shift 2 ;;
	--connect) connect=1; shift ;;
	-h | --help) usage; exit 0 ;;
	*) fail "unknown option $1 (see --help)" ;;
	esac
done

[ "$(uname -s)" = Linux ] || fail "this installer is for Linux; on macOS install with Homebrew or the app"
case "$(uname -m)" in
x86_64 | amd64) arch=x86_64 ;;
aarch64 | arm64) arch=aarch64 ;;
*) fail "no build for $(uname -m); build crates/synapsecore from source" ;;
esac
case "$version" in
"" | [0-9]*.[0-9]*.[0-9]*) ;;
*) fail "--version takes a release number like 1.22.0" ;;
esac

# Root, or sudo that will not stop to ask, or neither.
if [ "$(id -u)" = 0 ]; then
	sudo=""
elif command -v sudo >/dev/null 2>&1 && sudo -n true 2>/dev/null; then
	sudo="sudo"
else
	sudo="none"
fi
as() {
	if [ "$sudo" = none ]; then "$@"; elif [ -n "$sudo" ]; then sudo "$@"; else "$@"; fi
}
if [ -z "$bindir" ]; then
	if [ "$sudo" = none ]; then bindir="$HOME/.local/bin"; else bindir="/usr/local/bin"; fi
fi

fetch() {
	if command -v curl >/dev/null 2>&1; then
		curl -fsSL --retry 3 -o "$2" "$1"
	elif command -v wget >/dev/null 2>&1; then
		wget -q -O "$2" "$1"
	else
		fail "needs curl or wget"
	fi
}

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM
asset="synapse-linux-$arch.tar.gz"

if [ -n "$archive" ]; then
	[ -f "$archive" ] || fail "$archive does not exist"
	cp "$archive" "$work/$asset"
else
	if [ -n "$version" ]; then
		base="https://github.com/$repo/releases/download/v$version"
	else
		base="https://github.com/$repo/releases/latest/download"
	fi
	say "Downloading $asset${version:+ $version}"
	fetch "$base/$asset" "$work/$asset" || fail "could not download $base/$asset"
	fetch "$base/$asset.sha256" "$work/$asset.sha256" || fail "could not download the checksum"
	expected="$(cut -d' ' -f1 "$work/$asset.sha256")"
	if command -v sha256sum >/dev/null 2>&1; then
		actual="$(sha256sum "$work/$asset" | cut -d' ' -f1)"
	else
		actual="$(shasum -a 256 "$work/$asset" | cut -d' ' -f1)"
	fi
	[ -n "$expected" ] && [ "$expected" = "$actual" ] || fail "checksum mismatch for $asset; nothing was installed"
fi

tar -xzf "$work/$asset" -C "$work" synapse || fail "$asset does not hold a synapse binary"
as mkdir -p "$bindir"
as install -m 0755 "$work/synapse" "$bindir/synapse" 2>/dev/null ||
	as cp "$work/synapse" "$bindir/synapse"
as chmod 0755 "$bindir/synapse"
say "Installed $("$bindir/synapse" version) to $bindir/synapse"

if [ -n "$data" ]; then
	# A named volume mounts owned by root the first time. Synapse keeps its
	# store owner-only, so the folder has to belong to whoever runs the agents.
	[ -d "$data" ] || as mkdir -p "$data"
	if [ ! -w "$data" ] || [ ! -O "$data" ]; then
		[ "$sudo" != none ] || fail "$data is not yours and there is no sudo to change that; chown it to $(id -un)"
		as chown "$(id -u):$(id -g)" "$data"
	fi
	chmod 0700 "$data"
	say "Store folder $data is ready"
fi

case ":$PATH:" in
*":$bindir:"*) ;;
*) say "Add $bindir to PATH to run synapse by name." ;;
esac

if [ "$connect" = 1 ]; then
	# An image without an agent CLI yet is not a failed install: say so and
	# leave the container starting.
	if [ -n "$data" ]; then
		SYNAPSE_DATA="$data" "$bindir/synapse" connect || say "Run \`synapse connect\` once an agent CLI is installed."
	else
		"$bindir/synapse" connect || say "Run \`synapse connect\` once an agent CLI is installed."
	fi
fi
