# Security

celld is an alpha. It is not safe for hostile multi-tenant use. Security
fixes go to the latest release only. Older alpha builds do not receive
fixes.

## Trust starts at your bucket

The S3-compatible bucket is the root of authority for the fleet. The
ownership of each cell is a compare-and-swap lease in that bucket. The
bucket also holds the deployments, the cell state, the node leases, and
the shared peer-authentication secret. The person who holds the bucket
credentials controls the fleet. Handle the credentials as administrator
access. Give each credential the scope of one fleet bucket only. If you
think that a credential is known to others, replace it.

## Peers authenticate, but do not encrypt

Each node-to-node request has an HMAC, a body signature, a clock limit,
and replay protection. Thus a false peer cannot get access, and a
captured request cannot be sent again. But celld does not terminate TLS
on the peer protocol. That traffic is plain HTTP. Advertise the nodes
only on a private network that you trust, or on an encrypted overlay such
as WireGuard or Tailscale. Do not show the peer listener to the public
internet.

## Single-writer isolation

Each cell is a SQLite database with one writer. One node owns a cell at a
time. An ownership epoch fences each cell. Thus a node that lost its
lease cannot damage the state. There is no shared multi-tenant scheduler
and no shared placement layer. The damage limit of a fleet is its own
machines, its own network, and its own bucket. It is never the workload
of a different tenant. A defective cell can only touch its own database.

## The operator's responsibility

celld serves requests and coordinates ownership. It does not authenticate
the end users of your application. It does not terminate public TLS. Put
your own authentication and TLS in front of your ingress. Keep the peers
on networks that you trust. Keep the bucket credentials secret. See the
[limitations](limitations.md) for the full alpha boundary.
