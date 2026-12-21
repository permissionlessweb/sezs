# SEZS secrets + sign-in

Last reviewed against `feat/unified` on 2026-12-21. The normative
specifications are [SEZS-0010 "Session"](../../../../docs/specs/sezs-0010-ticketing-process.md)
and [SEZS-0012 Email Process](../../../../docs/specs/sezs-0012-email-process.md).
If this file and those documents disagree, the specifications win.

Sign-in is served by `sezs-server` (`crates/sezs-server/src/session/` and
`crates/sezs-server/src/email/`). The static Next export cannot set
cookies; the server sets the HttpOnly cookie.

## Sign-in methods

| Method | Challenge `kind` | Session `kind` | Proof | Can hold a staff role? |
| --- | --- | --- | --- | --- |
| Zafu ZID | `zid` | `ed25519/zid` | Site-scoped ed25519 signature over the domain-separated challenge | No. Always `guest`. |
| Passkey | `passkey` | `p256/passkey` | WebAuthn P-256 assertion. The browser key is sealed to the passkey PRF and fails closed if PRF is unavailable. | No. Always `guest`. |
| Chain wallet (ADR-036) | `adr036` | `terp-bech32` | ADR-036 `signArbitrary` secp256k1 signature by a `terp1...` address | Yes. The live event-contract `roles {}` view maps curators/coordinators to `coordinator` and ushers to `usher`. |
| Email | - | `email` | One-time 6-digit code or link, mounted only when `SEZS_EMAIL_ENABLE` is set | No. Always `guest`, even after binding a passkey or ZID. |

Role is derived on the server from the HttpOnly session cookie only. A
request header never grants a role. See SEZS-0010 "Role derivation".

Shared cellar passwords are gone. The desk does not take a password.

```mermaid
flowchart TB
  subgraph signin [Sign-in]
    Z[Zafu ZID ed25519]
    P[Passkey P-256 + PRF-sealed browser key]
    A[Chain wallet ADR-036 secp256k1]
    E[Email code or link]
  end
  subgraph backend [sezs-server]
    S["/sezs/session/*"]
    M["/sezs/auth/email/*"]
    DB["SQLite WAL: challenges, passkeys, sessions, rate limits"]
    R["event contract roles view (terp-bech32 only)"]
  end
  Z --> S
  P --> S
  A --> S
  E --> M
  S --> DB
  M --> DB
  S --> R
  S -->|Set-Cookie HttpOnly SameSite=Strict| C1[sezs_session]
  M -->|Set-Cookie HttpOnly SameSite=Strict| C2[sezs_splash]
```

## Lifetimes and limits

| Item | Value |
| --- | --- |
| Session challenge | 2 minutes, single-use |
| Session | 12 hours |
| Email code | 10 minutes, 5 attempts |
| Email bind challenge | 2 minutes |
| Rate-limit window | 15 minutes |

Full tables are in SEZS-0010 and SEZS-0012.

## Cookies

| | Session | Email |
| --- | --- | --- |
| Name | `SEZS_COOKIE_NAME`, default `sezs_session` | `sezs_splash` |
| Path | `SEZS_COOKIE_PATH`, default `/` | `/` (ignores `SEZS_COOKIE_PATH`) |

## Known gaps

| Surface | Fact |
| --- | --- |
| Staff roles | Only ADR-036 (`terp-bech32`) sessions can be coordinator or usher. A ZID or passkey user who is staff on chain still shows `guest`. |
| Email availability | `src/auth/adapters/registry.ts` shows "Email sign-in is not available on this build." regardless of `SEZS_EMAIL_ENABLE`. |
| Cookie path | Email ignores `SEZS_COOKIE_PATH`; names differ between session and email. |
| Auth e2e in CI | `src/auth/e2e-node.mjs` and `e2e-http.mjs` are not in CI (`docs/CI.md` gap 6). |
| nginx | Email-auth include `apps/sezs/nginx/sezs-email-auth.inc` is opt-in in the single existing nginx. Do not add a second proxy. |
| CSP nonce | Not applied. Would need a body rewrite of Next scripts. |
| Email unbind | Binding exists. Unbind and secondary-factor rotation are still open. |
