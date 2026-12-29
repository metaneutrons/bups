#!/usr/bin/env bash
# Audits, installs and tests the Homebrew formula against local release files,
# before anything is public.
#
# Usage: test-formula.sh <directory with bups.rb and its archives> <tag>
set -euo pipefail

candidate=$1
tag=$2
version=${tag#v}
port=38080
tap=bups/qualification
work=$(mktemp -d)

export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_ENV_HINTS=1
# A fresh cache: an archive cached under the same URL would otherwise be
# installed instead of the candidate's bytes.
export HOMEBREW_CACHE="$work/cache"
mkdir -p "$HOMEBREW_CACHE"

python3 -m http.server "$port" --bind 127.0.0.1 --directory "$candidate" \
  > "$work/http.log" 2>&1 &
server=$!
cleanup() {
  brew uninstall --force bups > /dev/null 2>&1 || true
  brew untap "$tap" > /dev/null 2>&1 || true
  kill "$server" 2> /dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT
curl --fail --silent --retry 20 --retry-delay 1 --retry-connrefused \
  --output /dev/null "http://127.0.0.1:$port/bups.rb"

# This tap is created here and holds only the candidate, so trusting it
# extends to no other tap.
brew tap-new --no-git "$tap"
brew trust --tap "$tap"
formula="$(brew --repository "$tap")/Formula/bups.rb"

# Audited exactly as it will be published, then installed from local files.
cp "$candidate/bups.rb" "$formula"
brew audit --strict "$tap/bups"
sed -E "s#https://github.com/[^\"]*/releases/download/[^/\"]+/#http://127.0.0.1:$port/#g" \
  "$candidate/bups.rb" > "$formula"
[ "$(grep -c "http://127.0.0.1:$port/bups-$version-" "$formula")" -eq 4 ]
brew install --formula "$tap/bups"
brew test "$tap/bups"
grep -q "GET /bups-$version-.*\.tar\.gz" "$work/http.log"
echo "bups $version installs from the candidate"
