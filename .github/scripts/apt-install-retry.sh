#!/usr/bin/env bash
# HS2-G172SG: install Ubuntu packages with bounded retries. A mirror that is
# mid-publish (ports.ubuntu.com, Platforms run 48130136854) can list a package
# version in a fresh index and still answer 404 for it, so each attempt runs
# `apt-get update` again before `install`. A timed-out command ends the step at
# once, because a privileged apt child can survive and hold the dpkg lock
# (HS2-EN9D1C).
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
apt_get=${APT_RETRY_APT_GET:-apt-get}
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

bounded_apt() {
  ${runner[@]+"${runner[@]}"} timeout --kill-after=30 "$attempt_seconds" "$apt_get" ${sources[@]+"${sources[@]}"} "$@"
}

for ((attempt = 1; attempt <= attempts; attempt++)); do
  status=0
  bounded_apt update && bounded_apt install -y "$@" && exit 0 || status=$?
  if ((status == 124 || status == 137)); then
    echo "::error::apt-get timed out after ${attempt_seconds}s on attempt $attempt; not retrying while an apt child may hold the dpkg lock" >&2
    exit "$status"
  fi
  echo "::warning::apt-get attempt $attempt of $attempts failed with status $status" >&2
  if ((attempt < attempts)); then
    sleep $((attempt * backoff_seconds))
  fi
done
echo "::error::apt-get install failed after three bounded attempts: $*" >&2
exit 1
