#!/usr/bin/env bash
# Droplet-side deploy: back up, swap, restart, prove the new build is serving, and roll
# back if it is not. CI streams this file over ssh:
#
#   ssh host "APP_PATH='…' EXPECTED_SHA='…' bash -s" < deploy/remote_deploy.sh
#
# Exit codes are a contract (GAP-33):
#   0  deployed: the service reports build_sha == EXPECTED_SHA
#   1  deploy failed; the rollback was VERIFIED (by SHA when the old one was read,
#      otherwise by health only, and the message says which)
#   2  the deploy refused to start (nothing touched; the message says so), or the
#      rollback failed or was impossible — production may be down
#
# No `set -e`: every call that matters is checked where it is made, so a failure picks
# its own branch instead of aborting halfway through a swap.
# deploy/test_remote_deploy.sh runs this file against PATH shims; keep them in step.
set -uo pipefail

: "${APP_PATH:?APP_PATH must be set}"
: "${EXPECTED_SHA:?EXPECTED_SHA must be set}"
HEALTH_URL="${HEALTH_URL:-http://127.0.0.1:3000/api/units}"
VERSION_URL="${VERSION_URL:-http://127.0.0.1:3000/api/version}"
SERVICE="${SERVICE:-mercs-and-mines}"
TIMEOUT_SECS="${TIMEOUT_SECS:-60}"
POLL_SECS="${POLL_SECS:-2}"
# The public homepage, fetched through nginx on this host (GAP-78): the real vhost,
# certificate, root and file permissions, with no DNS or hairpin dependency. Every other
# check here reads /api/ on loopback, which is how a 404 on / went unnoticed for three
# days (2026-10-25).
HOME_URL="${HOME_URL:-https://mercsandmines.com/}"
HOME_RESOLVE="${HOME_RESOLVE:-mercsandmines.com:443:127.0.0.1}"

# The host contract (GAP-55/56/78). These three commands, and no others, run under
# `sudo -n`; the host grants them NOPASSWD to the deploy user (absolute paths in sudoers,
# bare names here, resolved by secure_path). The probe below and every call site read
# these arrays, so a call can never drift from what the probe checked. The host must also
# keep nginx's www-data able to traverse to app/ (the setfacl u:www-data:x ACL); the
# homepage check below fails the deploy if it cannot.
SUDO_RESET_FAILED=(systemctl reset-failed "$SERVICE")
SUDO_RESTART=(systemctl restart "$SERVICE")
SUDO_JOURNAL=(journalctl -u "$SERVICE" -n 50 --no-pager)

CURRENT="$APP_PATH/mercs-server"
NEW="$APP_PATH/mercs-server.new"
PREV="$APP_PATH/mercs-server.prev"
# The front-end moves with the binary (GAP-54): CI uploads app.new/, the swap renames
# app -> app.prev and app.new -> app, and a rollback renames app.prev back.
APP_DIR="$APP_PATH/app"
APP_NEW="$APP_PATH/app.new"
APP_PREV="$APP_PATH/app.prev"
LAST_SHA=none

# Reads the served build SHA into SHA. On any failure SHA is empty, SHA_ERR says why,
# and the function fails. A SHA is never assumed.
read_served_sha() {
  local body rc
  SHA=""
  body=$(curl -sf --max-time 5 "$VERSION_URL")
  rc=$?
  if [ "$rc" -ne 0 ]; then
    SHA_ERR="curl exit $rc from $VERSION_URL"
    return 1
  fi
  SHA=$(printf '%s' "$body" | sed -n 's/.*"build_sha":"\([^"]*\)".*/\1/p')
  if [ -z "$SHA" ]; then
    SHA_ERR="no build_sha in the response from $VERSION_URL"
    return 1
  fi
}

# Polls until the served SHA equals $1, within TIMEOUT_SECS. LAST_SHA keeps the last
# SHA seen, or "none".
wait_for_sha() {
  local want=$1
  local deadline=$(( SECONDS + TIMEOUT_SECS ))
  LAST_SHA=none
  while :; do
    if read_served_sha; then
      LAST_SHA=$SHA
      [ "$SHA" = "$want" ] && return 0
    fi
    [ "$SECONDS" -ge "$deadline" ] && return 1
    sleep "$POLL_SECS"
  done
}

# Fetches HOME_URL through nginx once. Succeeds only on HTTP 200; HOME_CODE holds what
# came back ("000" when there was no answer at all).
home_ok() {
  HOME_CODE=$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 --resolve "$HOME_RESOLVE" "$HOME_URL")
  [ "$HOME_CODE" = 200 ]
}

# Polls until HEALTH_URL answers 200, within TIMEOUT_SECS. Used only when the old
# build's SHA could not be read (a pre-/api/version binary, or the service was down).
wait_for_health() {
  local deadline=$(( SECONDS + TIMEOUT_SECS ))
  while ! curl -sf --max-time 5 "$HEALTH_URL" >/dev/null 2>&1; do
    [ "$SECONDS" -ge "$deadline" ] && return 1
    sleep "$POLL_SECS"
  done
}

rollback_failed() {
  echo "::error::ROLLBACK FAILED: $1 Production may be down."
  exit 2
}

# Never prints ROLLED BACK before the re-poll succeeds, and never names a SHA it did
# not read.
rollback() {
  [ -f "$PREV" ] || rollback_failed "no previous binary to restore."
  echo "Restoring mercs-server.prev..."
  mv "$PREV" "$CURRENT" || rollback_failed "could not move mercs-server.prev into place."
  chmod +x "$CURRENT" || rollback_failed "could not make the restored binary executable."
  if [ -d "$APP_PREV" ]; then
    echo "Restoring app.prev/..."
    { rm -rf "$APP_DIR" && mv "$APP_PREV" "$APP_DIR"; } || rollback_failed "could not move app.prev/ into place."
  else
    echo "no app.prev/: the host had no app/ before this deploy, so the new app/ stays in place."
  fi
  sudo -n "${SUDO_RESET_FAILED[@]}" || true
  sudo -n "${SUDO_RESTART[@]}" || rollback_failed "systemctl restart failed after the restore."

  if [ -n "$OLD_SHA" ]; then
    if wait_for_sha "$OLD_SHA"; then
      echo "::error::Deploy failed; ROLLED BACK to $OLD_SHA (verified)"
      exit 1
    fi
    rollback_failed "previous binary did not come back as $OLD_SHA (last seen: $LAST_SHA; if the restart ran, the on-disk .prev may differ from what was running)."
  fi
  if wait_for_health; then
    echo "::error::Deploy failed; ROLLED BACK (previous build's SHA unknown; health only)"
    exit 1
  fi
  rollback_failed "previous binary did not answer $HEALTH_URL within ${TIMEOUT_SECS}s."
}

deploy_failed() {
  echo "::error::DEPLOY FAILED — $1"
  echo "----- last 50 journal lines -----"
  sudo -n "${SUDO_JOURNAL[@]}" || true
  echo "---------------------------------"
  rollback
}

if [ ! -f "$NEW" ]; then
  echo "::error::$NEW not found — nothing to deploy. The running service was not touched."
  exit 2
fi
if [ ! -d "$APP_NEW" ]; then
  echo "::error::$APP_NEW is missing or not a directory — nothing to deploy. The running service was not touched."
  exit 2
fi

# Probe every privileged command before anything changes (GAP-55). A refused command
# would otherwise fail after the swap, and its rollback's restart would be refused too,
# reporting "production may be down" while the old process is still running untouched.
probe_sudo() {
  sudo -n -l "$@" >/dev/null 2>&1 || { echo "::error::sudo -n -l refused '$*'. The running service was not touched."; exit 2; }
}
probe_sudo "${SUDO_RESET_FAILED[@]}"
probe_sudo "${SUDO_RESTART[@]}"
probe_sudo "${SUDO_JOURNAL[@]}"

# The homepage must already answer through nginx. If it does not, the fault is on the
# host (nginx, its certificate, or a permission on app/), and swapping builds cannot fix
# it, so refuse before touching anything. A first deploy has no live app/ to serve yet.
if [ -d "$APP_DIR" ] && ! home_ok; then
  echo "::error::$HOME_URL answered $HOME_CODE through nginx before the deploy (want 200). The running service was not touched."
  exit 2
fi

# 1. The running build's SHA, read before anything changes.
OLD_SHA=""
if read_served_sha; then
  OLD_SHA=$SHA
  echo "Running build: $OLD_SHA"
else
  echo "old SHA unknown ($SHA_ERR); a rollback can be verified by health only."
fi

# 2. Back up. A stale .prev is removed even when there is no current binary, so a
# rollback can never restore a binary older than the one that was running.
if ! rm -f "$PREV"; then
  echo "::error::could not remove the stale mercs-server.prev. The running service was not touched."
  exit 2
fi
if [ -f "$CURRENT" ]; then
  if ! cp -a "$CURRENT" "$PREV"; then
    echo "::error::could not back up the current binary. The running service was not touched."
    exit 2
  fi
  echo "Backed up current binary -> mercs-server.prev"
else
  echo "no previous binary; rollback unavailable"
fi
if ! rm -rf "$APP_PREV"; then
  echo "::error::could not remove the stale app.prev/. The running service was not touched."
  exit 2
fi

# 3. Swap: the binary, then app/. A host with no live app/ (a first deploy) has nothing
# to keep, so it skips straight to installing app.new/.
mv "$NEW" "$CURRENT" || deploy_failed "could not move mercs-server.new into place."
chmod +x "$CURRENT" || deploy_failed "could not make the new binary executable."
if [ -e "$APP_DIR" ]; then
  mv "$APP_DIR" "$APP_PREV" || deploy_failed "could not move app/ to app.prev/."
fi
mv "$APP_NEW" "$APP_DIR" || deploy_failed "could not move app.new/ into place."

# 4. Restart. `systemctl restart` succeeds once the process forks, so it proves nothing
# by itself; the SHA poll below is the evidence. main.rs connects Postgres and Redis and
# runs every migration before it binds, so a served SHA proves the whole startup path.
sudo -n "${SUDO_RESET_FAILED[@]}" || true
sudo -n "${SUDO_RESTART[@]}" || deploy_failed "systemctl restart failed."

# 5. Prove the new build is the one serving, then that the homepage still answers.
echo "Polling $VERSION_URL for build_sha $EXPECTED_SHA, up to ${TIMEOUT_SECS}s..."
if ! wait_for_sha "$EXPECTED_SHA"; then
  deploy_failed "the service did not report build_sha $EXPECTED_SHA within ${TIMEOUT_SECS}s (last seen: $LAST_SHA)."
fi
if ! home_ok; then
  deploy_failed "$HOME_URL answered $HOME_CODE through nginx after the swap (want 200)."
fi
echo "DEPLOYED $EXPECTED_SHA"
exit 0
