// Post-deploy check of the relay limit's usage query: node deploy/relay-usage.mjs
//
// The Worker refuses the relay to everyone at RELAY_TOTAL_BUDGET_BYTES, by asking
// Cloudflare's analytics for the account's TURN egress. It fails open: with a broken query
// the relay just goes on past the free allowance. This sends the same query (the file the
// Worker is built with) with the same token and expects a number back. It prints whether
// the use is under the limit, not the figure: the logs of this repository are public.
//
//   CF_ANALYTICS_TOKEN, RELAY_ACCOUNT_ID   as for deploy-worker.sh; without them, skips
//   CF_GRAPHQL_URL                         another endpoint, for trying this script out
import { readFile } from 'node:fs/promises';

const WINDOW_DAYS = 30; // cf_usage.rs WINDOW_DAYS
const ATTEMPTS = 4;
const { CF_ANALYTICS_TOKEN: token, RELAY_ACCOUNT_ID: account } = process.env;
const url = process.env.CF_GRAPHQL_URL || 'https://api.cloudflare.com/client/v4/graphql';

if (!token || !account) {
  console.log('::notice::Relay usage not checked: no CF_ANALYTICS_TOKEN or account id.');
  process.exit(0);
}

const castcorder = new URL('../castcorder/', import.meta.url);
const query = await readFile(new URL('crates/castcorder-mailbox/src/cf_total_usage.graphql', castcorder), 'utf8');
const config = await readFile(new URL('worker/wrangler.jsonc', castcorder), 'utf8');
const budget = Number(config.match(/"RELAY_TOTAL_BUDGET_BYTES":\s*"(\d+)"/)?.[1]);
if (!Number.isFinite(budget)) {
  console.log('::error::No RELAY_TOTAL_BUDGET_BYTES in castcorder/worker/wrangler.jsonc.');
  process.exit(1);
}

const day = (ms) => new Date(ms).toISOString().slice(0, 10);
const now = Date.now();
const variables = { account, from: day(now - (WINDOW_DAYS - 1) * 86_400_000), to: day(now) };

/** The egress bytes, or throws with what was wrong with the answer. */
async function egress() {
  const res = await fetch(url, {
    method: 'POST',
    headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
    body: JSON.stringify({ query, variables }),
    signal: AbortSignal.timeout(15000),
  });
  const text = await res.text();
  if (!res.ok) throw new Error('HTTP ' + res.status + ': ' + text.slice(0, 300));
  const answer = JSON.parse(text);
  if (answer.errors?.length) throw new Error(JSON.stringify(answer.errors).slice(0, 300));
  const groups = answer.data?.viewer?.accounts?.[0]?.callsTurnUsageAdaptiveGroups;
  if (!Array.isArray(groups)) throw new Error('no usage groups for the account');
  const bytes = groups.reduce((sum, g) => sum + g.sum.egressBytes, 0);
  if (!Number.isFinite(bytes)) throw new Error('egressBytes is not a number');
  return { bytes, groups: groups.length };
}

for (let attempt = 1; ; attempt++) {
  try {
    const { bytes, groups } = await egress();
    console.log('RELAY USAGE OK: Cloudflare answered the query (' + groups + ' group(s)), '
      + (bytes < budget ? 'under' : 'AT OR OVER') + ' the limit for all hosts.');
    if (bytes >= budget) console.log('::warning::The relay is stopped for every host: its 30-day limit is reached.');
    process.exit(0);
  } catch (e) {
    console.log('attempt ' + attempt + ': ' + e.message);
    if (attempt >= ATTEMPTS) {
      console.log('::error::The relay usage query does not work, so the relay limit for all hosts is not enforced (deploy/README.md).');
      process.exit(1);
    }
    await new Promise((r) => setTimeout(r, 2000 * attempt));
  }
}
