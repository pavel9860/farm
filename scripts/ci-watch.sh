#!/usr/bin/env bash
# Poll the CI run for a commit and print each job's failures as soon as that
# job finishes (job logs are served per job, before the whole run is done).
# Usage: scripts/ci-watch.sh [sha] [repo]    exit 0 = all green, 1 = failures
set -u
REPO=${2:-$(gh repo view --json nameWithOwner -q .nameWithOwner)}
SHA=${1:-$(git rev-parse HEAD)}
SEEN=" "
echo "watching $REPO @ ${SHA:0:7}"
RUN=""
for _ in $(seq 1 60); do
  RUN=$(gh run list --repo "$REPO" --commit "$SHA" --limit 1 --json databaseId -q '.[0].databaseId' 2>/dev/null)
  [ -n "$RUN" ] && break
  sleep 10
done
[ -z "$RUN" ] && { echo "no run found"; exit 2; }
echo "run $RUN"
fail=0
while :; do
  json=$(gh run view "$RUN" --repo "$REPO" --json status,conclusion,jobs 2>/dev/null) || { sleep 10; continue; }
  while IFS=$'\t' read -r id name status conclusion; do
    case "$SEEN" in *" $id "*) continue;; esac
    [ "$status" = completed ] || continue
    SEEN="$SEEN$id "
    echo "--- $name: $conclusion"
    if [ "$conclusion" = failure ]; then
      fail=1
      gh api "repos/$REPO/actions/jobs/$id/logs" 2>/dev/null | sed -E 's/\x1b\[[0-9;]*m//g; s/^[0-9T:.Z-]+ //' > "/tmp/ci-$id.log"
      grep -E "^test .* FAILED|^error(\[|:)|^ *--> |panicked at|^  left:|^ right:|^failures:|Os \{|##\[error\]" "/tmp/ci-$id.log" \
        | grep -v "^error: could not compile\|waiting for other" | awk '!s[$0]++' | cut -c1-230 | head -${CI_LINES:-60}
      echo "(full log: /tmp/ci-$id.log)"
    fi
  done < <(echo "$json" | jq -r '.jobs[]|[.databaseId,.name,.status,(.conclusion//"")]|@tsv')
  [ "$(echo "$json" | jq -r .status)" = completed ] && break
  sleep 15
done
[ $fail = 0 ] && echo "ALL GREEN" || echo "FAILURES"
exit $fail
