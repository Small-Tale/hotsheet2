#!/usr/bin/env bash
set -euo pipefail

ubuntu_index_reachable() {
  local index
  index=$(curl --fail --silent --location --connect-timeout 3 --max-time 8 "$1/dists/$2/InRelease") || return 1
  # This probe only decides ordering. APT still verifies the signature.
  [[ "$index" == '-----BEGIN PGP SIGNED MESSAGE-----'* ]]
}

configure_ubuntu_archive() {
  local apt_dir=$1 suite=$2
  local canonical=https://archive.ubuntu.com/ubuntu azure=http://azure.archive.ubuntu.com/ubuntu
  local primary=$canonical fallback=$azure
  # HS2-VK3FC7: keep Canonical first when its index is reachable and switch
  # only to a working Azure mirror.
  if [[ -n "$suite" ]] && ! ubuntu_index_reachable "$canonical" "$suite" && ubuntu_index_reachable "$azure" "$suite"; then
    primary=$azure
    fallback=$canonical
    echo '::warning::Canonical Ubuntu index probe failed. Using Azure as the primary archive.' >&2
  fi
  local mirrors="$apt_dir/apt-mirrors.txt" sources="$apt_dir/sources.list.d/ubuntu.sources"
  if [[ -f "$mirrors" ]]; then
    printf '%s/\tpriority:1\n%s/\tpriority:2\n' "$primary" "$fallback" | sudo tee "$mirrors" >/dev/null
  elif [[ -f "$sources" ]]; then
    local updated
    updated=$(sed "s#${fallback//./[.]}#$primary#g" "$sources")
    printf '%s\n' "$updated" | sudo tee "$sources" >/dev/null
  else
    echo '::error::Ubuntu apt sources were not found' >&2
    return 1
  fi
  # A reachable index can still be followed by stalled package requests.
  printf '%s\n' 'Acquire::http::Timeout "8";' 'Acquire::https::Timeout "8";' |
    sudo tee "$apt_dir/apt.conf.d/99hotsheet-playwright-archive" >/dev/null
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  suite=$( . /etc/os-release; printf '%s' "${UBUNTU_CODENAME:-${VERSION_CODENAME:-}}" )
  configure_ubuntu_archive /etc/apt "$suite"
fi
