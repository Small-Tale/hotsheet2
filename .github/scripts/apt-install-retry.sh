#!/usr/bin/env bash
# HS2-G172SG: install Ubuntu packages with bounded retries. A mirror that is
# mid-publish (ports.ubuntu.com, Platforms run 48130136854) can list a package
# version in a fresh index and still answer 404 for it, so each attempt runs
# `apt-get update` again before `install`.
#
# HS2-QXX81G: a slow mirror (Azure, Platforms run 48403717260) can outlast the
# per-command bound mid-download. Each attempt therefore downloads first
# (`install --download-only`, which runs no dpkg) and installs from the cache
# second, so a retried download resumes from the .debs already fetched; apt also
# retries a stalled connection itself. A timeout no longer ends the step at
# once: the helper reaps leftover apt processes (never dpkg), waits a bounded
# time for every apt and dpkg lock to clear (a surviving child held the lock in
# HS2-EN9D1C and HS2-AYHP6S), repairs an interrupted dpkg run, and retries once.
# A second timeout, or locks that never clear, ends the step.
#
# Usage: apt-install-retry.sh <package>...
set -euo pipefail

if (($# == 0)); then
  echo '::error::apt-install-retry.sh needs at least one package' >&2
  exit 2
fi

attempts=3
attempt_seconds=${APT_RETRY_ATTEMPT_SECONDS:-480}
backoff_seconds=${APT_RETRY_BACKOFF_SECONDS:-15}
lock_wait_seconds=${APT_RETRY_LOCK_WAIT_SECONDS:-120}
lock_poll_seconds=${APT_RETRY_LOCK_POLL_SECONDS:-2}
apt_get=${APT_RETRY_APT_GET:-apt-get}
dpkg=${APT_RETRY_DPKG:-dpkg}
runner=()
[[ -n ${APT_RETRY_SUDO-sudo} ]] && runner=("${APT_RETRY_SUDO-sudo}")
apt_dir=${APT_RETRY_APT_DIR:-/etc/apt}

# HS2-EFZZE8: read only the Ubuntu archive, never a third-party feed. HS2-5ZM1TR: the
# runner image renamed ubuntu.sources (ubuntu-26.04 20261207.23), and apt silently
# reads nothing from a SourceList that is missing. Choose the Ubuntu archive files
# by content instead of by name, and give apt exactly those as its source parts.
ubuntu_source_files() {
  local file
  for file in "$apt_dir"/sources.list.d/*.sources "$apt_dir"/sources.list.d/*.list "$apt_dir"/sources.list; do
    [[ -f "$file" ]] || continue
    grep -Eq '^[^#]*(ubuntu\.com/ubuntu|apt-mirrors\.txt)' "$file" && printf '%s\n' "$file"
  done
}

parts=$(mktemp -d)
trap 'rm -rf -- "$parts"' EXIT
chosen=()
while IFS= read -r file; do
  chosen+=("$file")
  # Keep the extension: apt reads *.sources as deb822 and *.list as one-line entries.
  base=${file##*/}
  [[ "$base" == sources.list ]] && base=ubuntu-sources.list
  cp -- "$file" "$parts/${#chosen[@]}-$base"
done < <(ubuntu_source_files)
if ((${#chosen[@]})); then
  echo "Ubuntu apt sources: ${chosen[*]}"
  sources=(-o "Dir::Etc::SourceList=$parts/none.list" -o "Dir::Etc::SourceParts=$parts")
else
  echo "::warning::No Ubuntu archive source found under $apt_dir; using the system apt sources" >&2
  ls -la "$apt_dir/sources.list.d" >&2 || true
  sources=()
fi

# HS2-QXX81G: apt retries a stalled connection and gives up on a silent one,
# while a slow but moving download continues under the per-command bound.
acquire=(-o Acquire::Retries=3 -o Acquire::http::Timeout=60 -o Acquire::https::Timeout=60)

bounded_apt() {
  ${runner[@]+"${runner[@]}"} timeout --kill-after=30 "$attempt_seconds" "$apt_get" ${sources[@]+"${sources[@]}"} "${acquire[@]}" "$@"
}

locks=(/var/lib/dpkg/lock-frontend /var/lib/dpkg/lock /var/cache/apt/archives/lock /var/lib/apt/lists/lock)

# Exit 0 while any process still holds an apt or dpkg lock.
locks_held() {
  if [[ -n ${APT_RETRY_LOCK_CMD-} ]]; then
    bash -c "$APT_RETRY_LOCK_CMD"
  else
    ${runner[@]+"${runner[@]}"} fuser "${locks[@]}" >/dev/null 2>&1
  fi
}

# Stop apt processes a timed-out command left behind. dpkg is never killed: an
# interrupted dpkg run is repaired with `dpkg --configure -a` instead.
reap_apt() {
  if [[ -n ${APT_RETRY_REAP_CMD-} ]]; then
    bash -c "$APT_RETRY_REAP_CMD" || true
    return
  fi
  local signal
  for signal in TERM KILL; do
    ${runner[@]+"${runner[@]}"} pkill "-$signal" -x apt-get || true
    ${runner[@]+"${runner[@]}"} pkill "-$signal" -f '^/usr/lib/apt/methods/' || true
    if [[ $signal == TERM ]]; then sleep 5; fi
  done
  return 0
}

# Wait, bounded, until no process holds an apt or dpkg lock.
wait_for_locks() {
  local waited=0
  while locks_held; do
    if ((waited >= lock_wait_seconds)); then
      return 1
    fi
    sleep "$lock_poll_seconds"
    waited=$((waited + lock_poll_seconds))
  done
}

# Recover from a timed-out apt command so the next attempt can take the locks.
recover_from_timeout() {
  local phase=$1
  reap_apt
  if ! wait_for_locks; then
    echo "::error::apt and dpkg locks still held ${lock_wait_seconds}s after the timeout; not retrying" >&2
    return 1
  fi
  if [[ $phase == install ]]; then
    ${runner[@]+"${runner[@]}"} timeout --kill-after=30 "$attempt_seconds" "$dpkg" --configure -a || {
      echo "::error::dpkg --configure -a did not repair the interrupted install" >&2
      return 1
    }
  fi
}

timeouts=0
for ((attempt = 1; attempt <= attempts; attempt++)); do
  status=0
  phase=update
  if bounded_apt update; then
    phase=download
    if bounded_apt install -y --download-only "$@"; then
      phase=install
      bounded_apt install -y "$@" && exit 0 || status=$?
    else
      status=$?
    fi
  else
    status=$?
  fi
  if ((status == 124 || status == 137)); then
    timeouts=$((timeouts + 1))
    if ((timeouts > 1)); then
      echo "::error::apt-get $phase timed out after ${attempt_seconds}s again on attempt $attempt; not retrying a second timeout" >&2
      exit "$status"
    fi
    echo "::warning::apt-get $phase timed out after ${attempt_seconds}s on attempt $attempt; waiting for apt to release its locks before one retry" >&2
    recover_from_timeout "$phase" || exit "$status"
  else
    echo "::warning::apt-get attempt $attempt of $attempts failed with status $status" >&2
  fi
  if ((attempt < attempts)); then
    sleep $((attempt * backoff_seconds))
  fi
done
echo "::error::apt-get install failed after three bounded attempts: $*" >&2
exit 1
