#!/usr/bin/env bash
# Reclaim retired Rust build output before the remaining Linux suites (HS2-P9S2VT, HS2-V1EKWV).
#
# Linux Platforms and per-commit CI build Clippy metadata and the workspace test executables
# before running the web and migrator suites on the same runner disk. The later fixture builds
# reuse the retained dependency artifacts (`target/debug/deps/*.rlib`, `target/debug/build`).
# The Nextest JUnit report under `target/nextest` remains available for profiling and upload.
# Log free space before and after the reclamation.
set -uo pipefail

echo "Free disk before reclaiming Rust test output:"
df -h /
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
fi

echo "Free disk after reclaiming Rust test output:"
df -h /
du -sh target 2>/dev/null || true
