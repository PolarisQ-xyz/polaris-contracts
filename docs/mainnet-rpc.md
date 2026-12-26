# Mainnet RPC provider and rate-limit/cost plan (#46)

On testnet, everything talks to SDF's free `https://soroban-testnet.stellar.org`.
**There is no mainnet equivalent.** SDF publishes public RPC endpoints for
testnet and futurenet only, and the Stellar CLI ships its `mainnet` network
with the RPC URL literally set to `Bring Your Own:
https://developers.stellar.org/docs/data/rpc/rpc-providers`. Before mainnet,
we need a chosen provider, a plan sized for real traffic, and a way to check
that the plan's limits hold. This was an unnumbered bullet in #15's checklist.

Prices and limits below were read from vendor pages on 2026-12-21. They
change often. Re-read them when signing up (see
[Before signing up](#before-signing-up)).

## Decision

| Role | Provider / plan | Cost | Why |
|---|---|---|---|
| **Primary**: `polaris-oracle` and deploys | **Chainstack, Growth** (20M req/mo, 250 RPS) | **$49/mo** | Flat 1 request unit per Stellar call, `sendTransaction` included, so cost is predictable. Cheapest plan that fits the target scenario. The RPS cap is about 10× the modelled peak. |
| **Browser**: Freighter trades in `polaris-frontend` | **Chainstack, Developer**, on a **separate key** (3M req/mo, 25 RPS) | **$0** | The browser's RPC URL is public, so it must not be the oracle's key. A separate key means a leaked or abused one can only exhaust its own quota. |
| **Failover**: oracle only | **`https://mainnet.sorobanrpc.com`** (keyless, different operator) | **$0** | Keeps settlement alive if Chainstack is down. It publishes its limit (60 req / 10 s), which covers the write path at target load. |

**Launch budget: $49/month**, provided `polaris-oracle` uses event-driven
reads ([strategy B](#read-strategy-is-the-cost-lever)). If it keeps polling
every market's five getters every 15 s (strategy A), the target scenario
needs **Chainstack Pro at $199/month**. Upgrade triggers are in
[When to revisit](#when-to-revisit).

## Who calls RPC

| Caller | What it sends | Where the key lives |
|---|---|---|
| `polaris-oracle` (server) | Every read behind the REST API the frontend polls; email-wallet trades (`/auth/email/trade`); market deploy + `initialize`; `settle`; perpetual `record_price_checkpoint`; the event indexer's `getEvents`; `getHealth` for `/admin/network` | `STELLAR_RPC_URL` as a Fly secret. Never in the browser. |
| `polaris-frontend` (browser) | Freighter trades only. `lib/freighter-wallet.ts` builds, simulates, signs and submits directly against RPC. All reads go through the oracle. | `NEXT_PUBLIC_STELLAR_RPC_URL`, inlined into the JS bundle at build time, so **anyone can read it**. |
| `scripts/deploy.sh` / an operator's `stellar` CLI | Contract uploads, deploys, admin invokes | The operator's shell: `STELLAR_RPC_URL`, `STELLAR_NETWORK_PASSPHRASE`, and `STELLAR_RPC_HEADERS` for a header key |

The browser row is why the browser gets its own key. Whatever goes in
`NEXT_PUBLIC_STELLAR_RPC_URL` is published, and so is any API key embedded
in it.

## Traffic model

The numbers below come from a small model rather than from measurement.
There is no mainnet traffic yet, and `polaris-oracle`'s exact call pattern
isn't in this repo. Every input is listed so the model can be re-run when
real numbers exist.

**Per-operation call counts**

| Operation | RPC calls | Breakdown |
|---|---|---|
| Contract read | 1 | `simulateTransaction` |
| Oracle-submitted transaction | 6 | `getLedgerEntries` (source account) + `simulateTransaction` + `sendTransaction` + about 3 `getTransaction` polls until the next ledger closes |
| Freighter trade (browser) | 8 | Same 6, plus 2 `getLedgerEntries` to resolve the contract's wasm hash for the spec cache |
| Market creation | 12 | deploy + `initialize`: 2 transactions |
| Settlement | 6 | 1 transaction |
| Perpetual checkpoint | 6 per perpetual every 5 min | Cadence is set in `polaris-oracle`. **5 min is an assumption.** |
| Event indexer | 1 every 5 s | One `getEvents` per ledger. Mainnet closes a ledger every ~5–6 s. 5 s is the conservative end. |
| Health | 2 every 30 s | `/admin/network` refetches every 30 s, plus the oracle's own check |

**Scenarios**

| | Open markets | Perpetuals | Trades/day | Markets created (= settled)/day |
|---|---|---|---|---|
| Launch | 10 | 2 | 500 | 5 |
| Target | 50 | 10 | 5,000 | 20 |
| Stress | 200 | 25 | 50,000 | 100 |

**Peak** is the steady load, plus trades arriving at 10× the daily average,
plus a whole day's settlements landing in the same minute (markets that
share an expiry). For the oracle budget, every trade is assumed to be an
email-wallet trade. That's the worst case, because those trades go through
the oracle's key.

### Read strategy is the cost lever

How the oracle keeps market state fresh dominates everything else:

- **A: poll.** Every 15 s (the frontend's refetch interval), read every
  open market and perpetual's five getters: `get_market`, `is_paused`,
  `get_redstone_oracle`, `get_fee`, `get_price` (the shape #157 describes).
- **B: event-driven.** Tail `getEvents` once per ledger. After a trade,
  re-read only the touched market (5 reads). Do a full resync of every
  market every 10 minutes as a safety net. Since #39, events carry
  absolute post-trade pool values, which is what makes this viable.

| Scenario | A: avg RPS | A: req/month | A: peak RPS | B: avg RPS | B: req/month | B: peak RPS | Browser: req/month | Browser: peak RPS |
|---|---|---|---|---|---|---|---|---|
| Launch | 4.3 | 11.3M | 5.2 | 0.5 | 1.2M | 1.5 | 0.1M | 0.5 |
| Target | 20.8 | 54.0M | 25.9 | 1.6 | 4.2M | 9.3 | 1.2M | 4.6 |
| Stress | 79.3 | 205.4M | 120.5 | 9.0 | 23.4M | 76.3 | 12.0M | 46.3 |

Two conclusions:

1. **Rate limits are not the binding constraint. Monthly quota is.** The
   highest peak in the table (120.5 RPS, stress on strategy A) is under
   half of Chainstack Growth's 250 RPS cap.
2. **Strategy A costs about 13× strategy B in requests.** It moves the
   target scenario from Growth to Pro. #157's aggregate read would cut A's
   reads by 5× on its own. An event-driven cache cuts them further.

## Candidates and cost

Stellar's [provider list](https://developers.stellar.org/docs/data/apis/rpc/providers)
names 19 mainnet providers. Two of them publish Stellar-specific
per-request pricing that the model can be priced against:

| Plan | $/month | Included | RPS | Overage | Billing unit |
|---|---|---|---|---|---|
| Chainstack Developer | 0 | 3M | 25 | none | 1 unit per call, every method |
| **Chainstack Growth** | **49** | **20M** | **250** | $20 / 1M | 1 unit per call |
| Chainstack Pro | 199 | 80M | 400 | $15 / 1M | 1 unit per call |
| Chainstack Business | 499 | 200M | 600 | $12.50 / 1M | 1 unit per call |
| QuickNode Build | 49 | 80M credits (8M calls) | 50 | n/a | 10 credits per call |
| QuickNode Accelerate | 249 | 450M credits (45M calls) | 125 | n/a | 10 credits per call |

Monthly cost of the oracle's load under each strategy:

| Scenario | Chainstack, A | Chainstack, B | QuickNode, A | QuickNode, B |
|---|---|---|---|---|
| Launch | $49 (Growth) | $49 (Growth)¹ | $249 (Accelerate) | $49 (Build) |
| Target | $199 (Pro) | $49 (Growth) | over Accelerate's 45M calls | $49 (Build) |
| Stress | $566.50 (Business + 5.4M overage) | $117 (Growth + 3.4M overage) | over Accelerate | $249 (Accelerate: 76 RPS peak exceeds Build's 50) |

¹ The launch load under strategy B fits the free Developer plan. Production
runs on a paid plan anyway, for support and so the oracle never shares a
free quota with anything else.

Chainstack is cheaper or equal in every cell and has more RPS headroom.
That's the basis for the decision. Two trade-offs we accept:

- **No archive RPC.** Stellar's archive RPC only serves `getLedgers` for
  deep history. Nothing in Polaris calls `getLedgers`. The indexer uses
  `getEvents`, whose ~7-day default retention is the same everywhere.
- **The Chainstack figures come from Chainstack's own pages** (updated
  2026-12-18). The QuickNode figures are second-hand, from Chainstack's
  comparison page, because QuickNode's pricing page returned 404 when
  checked. Validation Cloud, Blockdaemon and the rest of the list publish
  no Stellar per-request pricing that could be compared. Dedicated nodes
  (Chainstack: about $547/month for a mainnet node with 500 GB) only make
  sense above the stress scenario.

Keyless public endpoints are no-SLA fallbacks, not primaries:
`mainnet.sorobanrpc.com` publishes 60 requests per 10 s, and Tatum's keyless
endpoint allows 5 requests per minute. Gateway, Nodies, OnFinality and
Lightsail Quasar publish no limits.

## Failover

Why the oracle needs a second endpoint: `cancel()` becomes permissionless
once `expiry + grace_period` passes with no settlement. If the primary RPC
is down for longer than a market's grace period (3600 s in the deploy
recipe), that market gets cancelled rather than settled, and holders on the
winning side receive 0.5 per share instead of 1.

So the oracle should fail over to `https://mainnet.sorobanrpc.com` (a
different operator, so not a shared failure) on repeated 5xx, 429 or
timeouts from the primary. While on the failover:

- Keep the write path running: `settle`, checkpoints, email-wallet trades,
  and the indexer's `getEvents`. Under strategy B at target load this is
  about 1.6 RPS, well under the failover's ~6 RPS.
- Serve reads from cache and stop the full resync, so the failover's quota
  goes to the write path.

Under strategy A the full read load (about 21 RPS at target) does not fit
the failover. That's one more reason to move to B before mainnet.

## Confirming the limits

`scripts/rpc-probe.sh` sends `getLatestLedger` at a fixed rate and fails on
any 429, 5xx, timeout, or JSON-RPC error. Before launch, run it against
each endpoint we rely on, at that endpoint's modelled peak for the target
scenario:

```sh
# Primary (oracle key). 26 RPS covers strategy A's target peak, and B's.
RPC_HEADER="<header the provider documents>: $ORACLE_RPC_KEY" \
  scripts/rpc-probe.sh "$PRIMARY_URL" 26 60

# Browser key. 5 RPS is the target peak for Freighter trades.
scripts/rpc-probe.sh "$BROWSER_URL" 5 60

# Failover. Only at the rate it would carry. Don't load-test a free
# public endpoint beyond that.
scripts/rpc-probe.sh https://mainnet.sorobanrpc.com 2 30
```

**Pass means** every request succeeds and p95 latency is under 1 s. For
comparison, a probe from a home connection to the testnet endpoint showed
p95 ≈ 1.5 s. Measure from the Fly region the oracle runs in, not from a
laptop. A probe run costs `rps × seconds` requests against the quota. That's
1,560 for the primary run, which is negligible.

### Before signing up

The vendor figures above are marketing pages. Confirm these with the
provider before paying:

- [ ] The Stellar price and quota match the table above, and
      `simulateTransaction`/`sendTransaction` aren't weighted heavier than
      other methods.
- [ ] `getEvents` retention is at least the ~7-day default. The indexer
      bootstraps with `get_position()` if it falls further behind (README,
      "Event schema").
- [ ] The key can go in a header, not only the URL, so it stays out of
      logs. The CLI takes it through `STELLAR_RPC_HEADERS`.
- [ ] The browser key can be restricted to the frontend's origin. If it
      can't, give the browser a keyless public endpoint instead: those
      limits apply per user IP, which is per user.
- [ ] Usage alerts can be set, at 80% of the monthly quota.
- [ ] Overage behaviour: is it billed or throttled? Being throttled at
      quota mid-settlement is the failure we're sizing against.

## Configuration

| Where | Variable | Mainnet value |
|---|---|---|
| `polaris-oracle` (Fly secret) | `STELLAR_RPC_URL` | Chainstack primary endpoint |
| `polaris-oracle` | `STELLAR_NETWORK_PASSPHRASE` | `Public Global Stellar Network ; September 2015` |
| `polaris-frontend` (Vercel) | `NEXT_PUBLIC_STELLAR_RPC_URL` | Chainstack browser key endpoint. **Not** the oracle's. |
| `polaris-frontend` | `NEXT_PUBLIC_STELLAR_NETWORK_PASSPHRASE` | `Public Global Stellar Network ; September 2015` |
| Operator shell, for `scripts/deploy.sh mainnet …` | `STELLAR_RPC_URL`, `STELLAR_NETWORK_PASSPHRASE`, `STELLAR_RPC_HEADERS` | Primary endpoint, mainnet passphrase, key header |

`scripts/deploy.sh` now asks the endpoint which network it serves
(`stellar network info`) and refuses to continue on a mismatch, before
anything is uploaded. This matters because `STELLAR_RPC_URL` plus
`STELLAR_NETWORK_PASSPHRASE` silently override `--network`. Without the
check, testnet values left in a shell would deploy a "mainnet" contract to
testnet and record it in `deployments/mainnet.json`.

## Follow-ups outside this repo

- **`polaris-oracle`:** add a failover URL (e.g.
  `STELLAR_RPC_FALLBACK_URL`) with the behaviour described in
  [Failover](#failover). Send the provider key as a header. Move market
  reads to strategy B, or adopt #157's aggregate read once it lands. Log
  RPC calls per method so this model can be replaced with measured numbers.
- **`polaris-frontend`:** `lib/freighter-wallet.ts` reads
  `config.sorobanRpcUrl`, but `lib/config.ts` exports `stellarRpcUrl`. As
  of `f8bc386` (2026-12-20), Freighter trades are handed an `undefined`
  RPC URL on every network. This is independent of the provider choice,
  but must be fixed before the browser key is of any use.

## When to revisit

- Usage passes 80% of the monthly quota (16M on Growth): move up a plan,
  or move the oracle to strategy B if it's still on A.
- Measured peak passes 50% of the plan's RPS cap (125 on Growth).
- The failover is used for more than a few minutes in a month: pay for a
  second keyed provider instead of relying on a public endpoint.
- Monthly spend would pass about $550: price a dedicated node.
- Any provider's pricing page changes: re-run the cost table.
