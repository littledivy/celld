# Security policy

celld v0.0.1 is an alpha. Security fixes are made on the latest release line;
older alpha builds do not receive backports.

## Report a vulnerability

Email [ry@deno.com](mailto:ry@deno.com) with the subject `celld security`.
Please include the affected celld version or commit, the deployment topology,
and enough detail to reproduce the issue. Do not open a public issue or publish
an exploit before we have coordinated a fix.

We will acknowledge a report within three business days and keep the reporter
updated while we reproduce and remediate it. We will credit reporters in the
advisory unless they prefer not to be named.

## Security boundary

The fleet bucket and its credentials are administrator authority. Keep node
credentials scoped to one fleet bucket and rotate them after suspected
exposure.

Peer requests are authenticated, body-bound, clock-bounded, and
replay-protected, but celld does not encrypt peer HTTP. Advertise nodes only on
a trusted private network or an encrypted overlay such as WireGuard or
Tailscale. Do not expose the peer listener to the public internet.

Application authentication and public TLS termination remain the operator's
responsibility. See [limitations](docs/limitations.md) for the complete alpha
boundary.
