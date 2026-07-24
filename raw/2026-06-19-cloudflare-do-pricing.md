<!--
source: https://developers.cloudflare.com/durable-objects/platform/pricing/
fetched: 2026-07-22 (curl + lynx -dump; nav chrome stripped, pricing sections
verbatim)
page last updated: Jun 19, 2026
-->

# Durable Objects — Pricing

Durable Objects can incur two types of billing: compute and storage.

Available on Workers Free and Workers Paid plans. Free plan: only SQLite storage
backend. Free plan limits reset daily at 00:00 UTC; exceeding one causes further
operations of that type to fail with an error.

## Compute billing

Billed for compute duration (wall-clock time) while the Durable Object is
actively running or is idle in memory but unable to hibernate. Durable Objects
that are idle and eligible for hibernation are not billed for duration, even
before the runtime has hibernated them. Requests to a Durable Object keep it
active or create the object if it was inactive.

|          | Free plan         | Paid plan                                   |
| -------- | ----------------- | ------------------------------------------- |
| Requests | 100,000 / day     | 1 million / month, + $0.15/million          |
| Duration | 13,000 GB-s / day | 400,000 GB-s / month, + $12.50/million GB-s |

Requests include HTTP requests, RPC sessions, WebSocket messages, and alarm
invocations.

Footnotes (abridged):

1. Each RPC session is billed as one request. Every RPC method call on a stub is
   its own session; subsequent calls on a returned RpcTarget stub are part of
   the same session and not billed separately.
2. A request is needed to create a WebSocket connection. No charge for outgoing
   WebSocket messages nor incoming protocol pings. For compute-requests billing
   only, a 20:1 ratio is applied to incoming WebSocket messages (100 incoming
   messages = 5 billed requests). The ratio does not affect metrics/analytics.
3. Auto-response messages handled by `state.setWebSocketAutoResponse()` do not
   incur wall-clock time and are not charged.
4. Duration is billed in wall-clock time as long as the Object is active and not
   eligible for hibernation, shared across all requests active at once.
   **Calling `accept()` on a WebSocket incurs duration charges for the entire
   time the WebSocket is connected.** Use the WebSocket Hibernation API to avoid
   incurring duration charges once event handlers finish.
5. Duration billing charges for the 128 MB of memory the Durable Object is
   allocated, **regardless of actual usage**. Objects of one class may share an
   isolate and physical machine, but are still billed as if each were allocated
   a full 128 MB.

## Storage billing (SQLite backend)

Storage billing for SQLite-backed DOs enabled January 2026 (target Jan 7, 2026);
only usage on/after that date incurs charges.

|                 | Workers Free plan | Workers Paid plan                                          |
| --------------- | ----------------- | ---------------------------------------------------------- |
| Rows read       | 5 million / day   | First 25 billion / month included, + $0.001 / million rows |
| Rows written    | 100,000 / day     | First 50 million / month included, + $1.00 / million rows  |
| SQL stored data | 5 GB (total)      | 5 GB-month, + $0.20 / GB-month                             |

Rows read and rows written included limits and rates match D1 pricing.


