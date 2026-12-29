#!/bin/sh
set -eu
api="${GITIGNORE_SYNC_API_URL:-https://api.github.com/repos/kirchDev/gitignore-sync}"
base="${GITIGNORE_SYNC_RELEASE_URL:-https://github.com/kirchDev/gitignore-sync/releases/download}"
printf '%s\n' "${api%/}" "${base%/}"
if [ "${1-}" = download-failed ]; then exit 1; fi
