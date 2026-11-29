#!/usr/bin/env bash
# Resolve the pooled ict-ci binary (our ICTRS test harness) without compiling it.
#
#   scripts/e2e/fetch-ict-ci.sh --print-pin          # key=value for GITHUB_OUTPUT
#   scripts/e2e/fetch-ict-ci.sh --dest ~/.ict-rs/ict-ci
#
# Resolution order:
#   1. $DEST/ict-ci already executable           -> done (cache hit)
#   2. $ICT_CI_TARBALL (local file)              -> verify sha256, extract
#   3. $ICT_CI_TARBALL_URL (http/https)          -> verify sha256, extract
#   4. $ICT_CI_BASE_URL/commits/<sha>/<tarball>  -> verify sha256, extract
#   5. SEZS_ICT_CI_REBUILD=1 and $_ICT_RS_SRC    -> docker build -f Dockerfile.ci
#
# The pin lives in deploy/BINARIES.toml under [ict_ci]. Nothing here silently
# falls back to `cargo build`: a missing prebuilt is an explicit, actionable
# error, because compiling ict-rs is the single slowest step in chain e2e.
set -uo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
dest="${ICT_CI_DEST:-$HOME/.ict-rs/ict-ci}"
print_pin=0
allow_foreign=0

while [ $# -gt 0 ]; do
  case "$1" in
    --dest) dest="${2:?--dest needs a value}"; shift 2 ;;
    --print-pin) print_pin=1; shift ;;
    --allow-foreign) allow_foreign=1; shift ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

read_pin() { # key
  python3 - "$root/deploy/BINARIES.toml" "$1" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as fh:
    data = tomllib.load(fh)
pin = data.get("ict_ci", {})
print(pin.get(sys.argv[2], ""))
PY
}

commit="$(read_pin commit)"
sha256="$(read_pin sha256)"
tarball="$(read_pin tarball)"
host="$(read_pin host)"
os_name="$(read_pin os)"
arch="$(read_pin arch)"

if [ -z "$commit" ] || [ -z "$sha256" ] || [ -z "$tarball" ]; then
  echo "ERROR: deploy/BINARIES.toml [ict_ci] needs commit, sha256, and tarball" >&2
  exit 1
fi

base_url="${ICT_CI_BASE_URL:-${host%/}/releases/ict-rs/commits/$commit}"
pin_url="$(read_pin url)"
if [ -n "${ICT_CI_TARBALL_URL:-}" ]; then
  tarball_url="$ICT_CI_TARBALL_URL"
elif [ -n "$pin_url" ]; then
  tarball_url="$pin_url"
else
  tarball_url="$base_url/$tarball"
fi

host_os=$(uname -s | tr '[:upper:]' '[:lower:]')
case "$host_os" in darwin) host_os=darwin ;; linux) host_os=linux ;; *) : ;; esac
host_arch=$(uname -m | sed -e 's/^aarch64$/aarch64/' -e 's/^arm64$/aarch64/')

if [ "$print_pin" = "1" ]; then
  printf 'commit=%s\n' "$commit"
  printf 'sha256=%s\n' "$sha256"
  printf 'tarball=%s\n' "$tarball"
  printf 'url=%s\n' "$tarball_url"
  printf 'os=%s\n' "${os_name:-$host_os}"
  printf 'arch=%s\n' "${arch:-$host_arch}"
  exit 0
fi

have_bin() { [ -x "$dest/ict-ci" ]; }

if have_bin; then
  echo "ict-ci: cache hit at $dest (commit $commit)"
  exit 0
fi

if [ -n "${os_name:-}" ] && [ "$allow_foreign" != "1" ]; then
  if [ "$os_name" != "$host_os" ] || { [ -n "${arch:-}" ] && [ "$arch" != "$host_arch" ]; }; then
    cat >&2 <<EOF
ERROR: the pinned ict-ci tarball is $os_name/$arch but this host is $host_os/$host_arch.
       The chain e2e needs a matching prebuilt. Options:
         * run on a matching runner (CI uses ubuntu-latest / linux x86_64)
         * SEZS_ICT_CI_REBUILD=1 with ICT_RS_SRC=<ict-rs checkout> to build locally
         * pass --allow-foreign to extract anyway (the binary will not run)
EOF
    exit 1
  fi
fi

mkdir -p "$dest"

verify_and_extract() { # file
  local file="$1" got want
  got=$(shasum -a 256 "$file" | awk '{print $1}')
  want=$(printf '%s' "$sha256" | tr '[:upper:]' '[:lower:]')
  if [ "$got" != "$want" ]; then
    echo "ERROR: sha256 mismatch for $file" >&2
    echo "  want $want" >&2
    echo "  got  $got" >&2
    return 1
  fi
  tar -C "$dest" -xzf "$file"
  chmod +x "$dest/ict-ci" "$dest"/examples/* 2>/dev/null || true
  [ -x "$dest/ict-ci" ] || { echo "ERROR: $file did not contain ict-ci" >&2; return 1; }
  printf '%s\n' "$commit" > "$dest/SOURCE_COMMIT"
  echo "ict-ci: extracted $file -> $dest (commit $commit)"
}

if [ -n "${ICT_CI_TARBALL:-}" ]; then
  echo "ict-ci: using local tarball $ICT_CI_TARBALL"
  verify_and_extract "$ICT_CI_TARBALL" && exit 0
  exit 1
fi

tmp=$(mktemp -d "${TMPDIR:-/tmp}/ict-ci-XXXXXX")
trap 'rm -rf "$tmp"' EXIT

if curl -fsSL --retry 2 --max-time 300 -o "$tmp/$tarball" "$tarball_url"; then
  verify_and_extract "$tmp/$tarball" && exit 0
  exit 1
fi

echo "ict-ci: no prebuilt at $tarball_url" >&2

if [ "${SEZS_ICT_CI_REBUILD:-0}" = "1" ]; then
  src="${ICT_RS_SRC:-${TERP_CORE_ROOT:-}/crates/ict-rs}"
  if [ ! -f "$src/Dockerfile.ci" ]; then
    echo "ERROR: SEZS_ICT_CI_REBUILD=1 but no ict-rs checkout (set ICT_RS_SRC or TERP_CORE_ROOT)" >&2
    exit 1
  fi
  echo "ict-ci: rebuilding linux/amd64 via $src/Dockerfile.ci" >&2
  ( cd "$(dirname "$src")" && docker build --platform linux/amd64 -f "$src/Dockerfile.ci" \
      -t ict-rs-ci:sezs --target export . >/dev/null ) || {
    echo "ERROR: docker build failed" >&2; exit 1; }
  cid=$(docker create ict-rs-ci:sezs)
  docker cp "$cid:/out/." "$dest" >/dev/null
  docker rm -f "$cid" >/dev/null
  chmod +x "$dest/ict-ci" "$dest"/examples/* 2>/dev/null || true
  printf '%s\n' "$commit" > "$dest/SOURCE_COMMIT"
  echo "ict-ci: rebuilt into $dest (commit $commit)"
  exit 0
fi

cat >&2 <<EOF
ERROR: could not obtain a pooled ict-ci binary.
  pin:     $commit ($tarball, sha256 ${sha256:0:12}...)
  tried:   $tarball_url
  To unblock, pick one:
    * publish the tarball:  cd crates/ict-rs && just ci-checkpoint
    * or set ICT_CI_TARBALL=/path/to/$tarball
    * or set SEZS_ICT_CI_REBUILD=1 ICT_RS_SRC=<terp-core>/crates/ict-rs
EOF
exit 1
