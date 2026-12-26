#!/usr/bin/env bash
# Deploy the Worker (castcorder/worker) with wrangler to one Cloudflare account: what
# both deploy jobs of .github/workflows/deploy.yml run (deploy/README.md).
#
#   CLOUDFLARE_API_TOKEN, CLOUDFLARE_ACCOUNT_ID   the account to deploy to
#   DOMAIN       serve it at this custom domain; empty: at the account's workers.dev
#   FORWARD_TO   pass every /ws on to this rendezvous instead of serving mailboxes
#   CF_TURN_KEY_ID, CF_TURN_API_TOKEN             the relay (none: RELAY=none)
#   CF_ANALYTICS_TOKEN, RELAY_ACCOUNT_ID          its metering, in the relay's account
#
# The relay's key belongs to the account that made it, and that account is billed for
# it, whichever account the Worker runs in. The secrets go up with the new version
# (--secrets-file), written to a private temporary file by jq and never echoed.
# Appends url=<the deployed origin> to $GITHUB_OUTPUT.
set -euo pipefail

cd "$(dirname "$0")/../castcorder/worker"
tmp="${RUNNER_TEMP:-$(mktemp -d)}"
secrets="$tmp/worker-secrets.json"
trap 'rm -f "$secrets"' EXIT

args=(deploy --message "${GITHUB_SHA:0:12} (run $GITHUB_RUN_ID)")
if [ -n "${DOMAIN:-}" ]; then args+=(--domain "$DOMAIN"); fi
if [ -n "${FORWARD_TO:-}" ]; then args+=(--var "FORWARD_TO:$FORWARD_TO"); fi
if [ -n "${CF_TURN_KEY_ID:-}" ] && [ -n "${CF_TURN_API_TOKEN:-}" ]; then
  # Both deployments derive the key they share from the relay's token, which both hold.
  forward_key=$(printf 'castcorder forward %s' "$CF_TURN_API_TOKEN" | sha256sum | cut -d' ' -f1)
  echo "::add-mask::$forward_key"
  (umask 077 && jq -n --arg id "$CF_TURN_KEY_ID" --arg token "$CF_TURN_API_TOKEN" \
    --arg analytics "${CF_ANALYTICS_TOKEN:-}" --arg account "${RELAY_ACCOUNT_ID:-}" \
    --arg forward "$forward_key" \
    '{CF_TURN_KEY_ID: $id, CF_TURN_API_TOKEN: $token, FORWARD_KEY: $forward}
     + (if $analytics != "" then {CF_ANALYTICS_TOKEN: $analytics, CF_ACCOUNT_ID: $account} else {} end)' \
    > "$secrets")
  if [ -z "${CF_ANALYTICS_TOKEN:-}" ]; then
    echo "::warning::No CF_ANALYTICS_TOKEN in the production environment: relay use is not metered per host key (run task deploy:infra)."
  fi
  args+=(--secrets-file "$secrets")
else
  echo "::warning::No CF_TURN_KEY_ID/CF_TURN_API_TOKEN in the production environment: deploying with RELAY=none (no relay for calls that need one)."
  args+=(--var RELAY:none)
fi

node node_modules/wrangler/bin/wrangler.js "${args[@]}" 2>&1 | tee "$tmp/deploy.log"

if [ -n "${DOMAIN:-}" ]; then
  url="https://$DOMAIN"
else
  url=$(grep -oE 'https://[a-z0-9.-]+\.workers\.dev' "$tmp/deploy.log" | head -n 1 || true)
  if [ -z "$url" ]; then
    echo "::error::wrangler printed no workers.dev URL (is the account's workers.dev subdomain registered?)"
    exit 1
  fi
fi
echo "url=$url" >> "${GITHUB_OUTPUT:-/dev/stdout}"
if ! grep -qF "\"$url\"" ../crates/castcorder-host/src/lib.rs; then
  echo "::warning::Deployed at $url, which is not one of the apps' PROJECT_ORIGINS in castcorder/crates/castcorder-host/src/lib.rs (deploy/README.md)."
fi
