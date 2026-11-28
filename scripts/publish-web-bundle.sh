#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
git diff --quiet HEAD
source_commit=$(git rev-parse HEAD)
test -f dist/web/duet_bg.wasm
tar -czf dist/ios-web.tar.gz -C dist/web .
archive=$(git hash-object -w dist/ios-web.tar.gz)
source_blob=$(printf '%s\n' "$source_commit" | git hash-object -w --stdin)
tree=$(printf '100644 blob %s\tweb.tar.gz\n100644 blob %s\tSOURCE_COMMIT\n' "$archive" "$source_blob" | git mktree)
commit=$(git commit-tree "$tree" -m "iOS bundle built locally from $source_commit")
git push origin "$commit:refs/heads/ios-assets-$source_commit"
