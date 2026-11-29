#!/usr/bin/env bash
# Run this repo's CI locally with act, before pushing.
#
#   scripts/ci/act.sh list                     # job graph (no Docker work)
#   scripts/ci/act.sh plan                     # dryrun: resolve every job
#   scripts/ci/act.sh job specs                # cheapest real job
#   scripts/ci/act.sh job deny
#   scripts/ci/act.sh job js
#   scripts/ci/act.sh job rust                 # compiles the workspace
#   scripts/ci/act.sh chain                    # dispatch event, e2e_chain=true
#   scripts/ci/act.sh all                      # every push job
#
# Why act and not "push and watch": the failure modes here are plumbing
# (missing runner packages, wrong artifact prefixes, paths between jobs), and
# those only appear when the steps actually run. act already caught a missing
# PyYAML on the runner image and a runner.temp artifact bug.
#
# How it runs
#   * A pruned copy of the working tree (tracked + non-ignored untracked files,
#     plus .git) is created under $ACT_TREE. The real checkout is 14 GB of
#     node_modules/target, and act copies the workspace per job -- that is why
#     a naive run appears to hang.
#   * origin is pointed at that copy, so actions/checkout checks out your
#     current commit instead of fetching the pushed one.
#   * act mounts the pruned tree (--bind), so file writes during the job stay
#     in the throwaway tree and never become root-owned in your checkout.
#   * The image is catthehacker/ubuntu:act-latest, linux/arm64 by default
#     (emulated amd64 cannot untar under Apple Silicon). ACT_ARCH=linux/amd64
#     matches CI exactly when you need it.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
workflow=".github/workflows/ci.yml"
export DOCKER_HOST="${DOCKER_HOST:-unix://$HOME/.docker/run/docker.sock}"

if ! command -v act >/dev/null 2>&1; then
  echo "act is not installed. brew install act (>= 0.2.86; older releases have CVEs)." >&2
  exit 1
fi

need_docker() {
  if ! timeout 10 docker info --format '{{.ServerVersion}}' >/dev/null 2>&1; then
    cat >&2 <<'EOF'
Docker is not reachable. act needs a working engine:
  docker desktop start
  # if it says "already running" but `docker info` is empty, the backend is wedged:
  pkill -9 -f com.docker.backend && open -a Docker
EOF
    exit 1
  fi
}

prepare_tree() {
  local tree="${ACT_TREE:-${TMPDIR:-/tmp}/sezs-act-tree}"
  rm -rf "$tree"
  mkdir -p "$tree"
  # Tracked + untracked-but-not-ignored files, with working-tree contents.
  ( cd "$root" && git ls-files -co --exclude-standard -z | tar --null -T - -cf - ) | tar -xf - -C "$tree"
  cp -a "$root/.git" "$tree/.git"
  chmod -R u+w "$tree/.git" 2>/dev/null || true
  # Check out this copy, not the pushed remote.
  git -C "$tree" remote set-url origin "$tree"
  local branch
  branch=$(git -C "$root" rev-parse --abbrev-ref HEAD)
  if [ "$branch" = "HEAD" ]; then
    git -C "$tree" checkout -q --detach
  else
    git -C "$tree" checkout -q "$branch" 2>/dev/null || git -C "$tree" checkout -q -B "$branch"
  fi
  # Snapshot the working tree (including uncommitted edits) as a commit, so
  # actions/checkout cannot reset the container back to the pushed commit.
  git -C "$tree" add -A
  git -C "$tree" -c user.email=act@local -c user.name=act \
    commit -q --allow-empty -m "act snapshot $(date +%s)"
  printf '%s\n' "$tree"
}

run_act() {
  local tree
  tree=$(prepare_tree)
  echo "act tree: $tree ($(du -sh "$tree" | awk '{print $1}'))"
  trap '[ -n "${ACT_KEEP_TREE:-}" ] || rm -rf "'"$tree"'"' EXIT
  local args=(--bind -C "$tree" -W "$workflow")
  args+=(-P "ubuntu-latest=catthehacker/ubuntu:act-latest")
  args+=(--artifact-server-path "$tree/.act-artifacts")
  args+=(--container-architecture "${ACT_ARCH:-linux/arm64}")
  [ -n "${ACT_PULL:-}" ] && args+=(--pull) || args+=(--pull=false)
  act "${args[@]}" "$@"
}

case "${1:-list}" in
  list)
    act -l -W "$root/$workflow"
    ;;
  plan)
    run_act --dryrun push
    ;;
  job)
    job="${2:?usage: act.sh job <job-id>}"
    need_docker
    run_act push -j "$job"
    ;;
  chain)
    need_docker
    run_act workflow_dispatch --input e2e_chain=true --input e2e_strict=false
    ;;
  dispatch)
    need_docker
    shift || true
    run_act workflow_dispatch "$@"
    ;;
  tree)
    need_docker
    prepare_tree
    ;;
  all)
    need_docker
    run_act push
    ;;
  *)
    sed -n '2,30p' "$0"
    exit 2
    ;;
esac
