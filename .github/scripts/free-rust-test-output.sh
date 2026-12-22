#!/usr/bin/env bash
# Reclaim retired Rust build output before the remaining suites (HS2-P9S2VT, HS2-V1EKWV, HS2-M784BD).
#
# Linux and Windows Platforms and per-commit CI build Clippy metadata and the workspace test
# executables before running the web and migrator suites on the same runner disk. The later
# fixture builds reuse the retained dependency artifacts (`target/debug/deps/*.rlib`,
# `target/debug/build`). The Nextest JUnit report under `target/nextest` remains available for
# profiling and upload. Log free space before and after the reclamation: `/` and, because a
# Windows checkout lives on D: while `/` is Git Bash's C:, the checkout's own filesystem.
set -uo pipefail

echo "Free disk before reclaiming Rust test output:"
df -h /
df -h .
du -sh target 2>/dev/null || true

# Clippy's separate target directory (`cargo lint`) and the incremental caches of the
# workspace crates. Neither is read by a later step.
for path in target/clippy target/debug/incremental; do
  if [ -e "$path" ]; then
    echo "Removing $path"
    rm -rf "$path"
  else
    echo "Skipping $path (absent)"
  fi
done

# Test executables are the extensionless files in deps (`<crate>-<hash>`); libraries keep
# their `.rlib`, `.rmeta`, `.so` or `.d` suffix and stay for the binary rebuild.
if [ -d target/debug/deps ]; then
  count=$(find target/debug/deps -maxdepth 1 -type f ! -name '*.*' | wc -l)
  echo "Removing $count test executables from target/debug/deps"
  find target/debug/deps -maxdepth 1 -type f ! -name '*.*' -delete

  # HS2-M784BD: Windows test executables are `<crate>-<16 hex>.exe`, each with a large `.pdb`
  # of the same stem. Proc-macro `.dll` files and their `.dll.lib`, `.exp` and `.pdb` stay.
  count=0
  while IFS= read -r -d '' executable; do
    rm -f "$executable" "${executable%.exe}.pdb"
    count=$((count + 1))
  done < <(find target/debug/deps -maxdepth 1 -type f -name '*-[0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f][0-9a-f].exe' -print0)
  echo "Removed $count Windows test executables and their debug files from target/debug/deps"
fi

echo "Free disk after reclaiming Rust test output:"
df -h /
df -h .
du -sh target 2>/dev/null || true
