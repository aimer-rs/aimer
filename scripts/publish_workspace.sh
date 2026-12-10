#!/usr/bin/env bash
# Publish every publishable workspace crate to crates.io in dependency order.
#
#   scripts/publish_workspace.sh --list    print the publish order and exit
#   scripts/publish_workspace.sh           upload the crates
#
# A crate is skipped when its version is already on crates.io, so the script
# can be run again after a failure and picks up where it stopped. It stops at
# the first error, except for rate limits: when crates.io answers 429 with a
# "try again after <time>" message, the script waits until that time and
# retries the same crate.

set -euo pipefail

cd "$(dirname "$0")/.."

ALLOW_DIRTY="--allow-dirty"   # the working tree has uncommitted changes
INDEX_WAIT_SECONDS=120       # how long to wait for an upload to show in the index
MAX_RATE_LIMIT_RETRIES=20    # give up on one crate after this many rate-limit waits
EXTRA_WAIT_SECONDS=5         # small margin after the time crates.io gives

# Print "<name> <version>" for each publishable crate, in dependency order.
publish_order() {
  cargo metadata --no-deps --format-version 1 | python3 -c '
import json, sys
meta = json.load(sys.stdin)
pkgs = {p["name"]: p for p in meta["packages"] if p.get("publish") != []}
deps = {
    n: {d["name"] for d in p["dependencies"]
        if d["name"] in pkgs and d.get("kind") in (None, "build")}
    for n, p in pkgs.items()
}
done, order = set(), []
while len(order) < len(pkgs):
    ready = sorted(n for n in pkgs if n not in done and deps[n] <= done)
    if not ready:
        sys.exit("dependency cycle among: " + ", ".join(sorted(set(pkgs) - done)))
    for n in ready:
        order.append(n)
        done.add(n)
for n in order:
    print(n, pkgs[n]["version"])
'
}

# Path of a crate in the sparse index (see the cargo book).
index_path() {
  local name=$1
  local len=${#name}
  if   [ "$len" -eq 1 ]; then echo "1/$name"
  elif [ "$len" -eq 2 ]; then echo "2/$name"
  elif [ "$len" -eq 3 ]; then echo "3/${name:0:1}/$name"
  else echo "${name:0:2}/${name:2:2}/$name"
  fi
}

# True if this exact version is listed in the crates.io index.
on_index() {
  local name=$1 version=$2
  curl -fsS -A "aimer-publish-script/1.0" \
    "https://index.crates.io/$(index_path "$name")" 2>/dev/null \
    | grep -q "\"vers\":\"$version\""
}

# Seconds to wait for a "try again after <RFC 2822 date>" message in $1.
# Prints nothing if the output has no such message.
rate_limit_seconds() {
  python3 - "$1" <<'PY'
import email.utils, re, sys, time
text = open(sys.argv[1], errors="replace").read()
m = re.search(r"try again after ([A-Za-z]{3}, \d{1,2} [A-Za-z]{3} \d{4} [\d:]{8} GMT)", text)
if not m:
    sys.exit(0)
when = email.utils.parsedate_to_datetime(m.group(1)).timestamp()
print(max(0, int(when - time.time())))
PY
}

# Upload one crate. Retries after a rate limit; any other failure exits the script.
publish_crate() {
  local name=$1 version=$2
  local attempt=0 log wait_for
  log=$(mktemp)
  trap 'rm -f "$log"' RETURN

  while :; do
    echo "publish $name $version"
    if cargo publish -p "$name" $ALLOW_DIRTY 2>&1 | tee "$log"; then
      return 0
    fi

    wait_for=$(rate_limit_seconds "$log")
    if [ -z "$wait_for" ]; then
      echo "error: cargo publish failed for $name $version (not a rate limit)" >&2
      exit 1
    fi

    attempt=$((attempt + 1))
    if [ "$attempt" -gt "$MAX_RATE_LIMIT_RETRIES" ]; then
      echo "error: $name $version still rate limited after $MAX_RATE_LIMIT_RETRIES retries" >&2
      exit 1
    fi

    countdown $((wait_for + EXTRA_WAIT_SECONDS)) "$name"
  done
}

# Show a live countdown on one terminal line until $1 seconds have passed.
countdown() {
  local total=$1 name=$2 left resume
  resume=$(date -r $(( $(date +%s) + total )) "+%H:%M:%S" 2>/dev/null || date "+%H:%M:%S")
  echo "rate limited by crates.io; retrying $name at about $resume"
  for ((left = total; left > 0; left--)); do
    printf '\r  waiting %4ds ' "$left"
    sleep 1
  done
  printf '\r  waiting    0s, retrying now\n'
}

if [ "${1:-}" = "--list" ]; then
  publish_order
  exit 0
fi

publish_order | while read -r name version; do
  if on_index "$name" "$version"; then
    echo "skip   $name $version (already on crates.io)"
    continue
  fi

  publish_crate "$name" "$version"

  # Wait until the index shows the new version, so the next crate can resolve it.
  waited=0
  until on_index "$name" "$version"; do
    if [ "$waited" -ge "$INDEX_WAIT_SECONDS" ]; then
      echo "error: $name $version is not in the index after ${INDEX_WAIT_SECONDS}s" >&2
      exit 1
    fi
    sleep 5
    waited=$((waited + 5))
  done
  echo "ok     $name $version"
done
