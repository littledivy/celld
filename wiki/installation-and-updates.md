# Installing, starting, and updating celld

**Summary.** Installation, control-plane authentication, and runtime startup
are three separate operations. The installer only verifies and atomically
replaces the `celld` executable. Running `celld` authenticates with Cells Cloud
by default, then starts the engine only when its bucket configuration is
present. `celld --no-control-plane` is the explicit standalone escape hatch.

## User flow

Install or update the current stable binary:

```sh
curl -fsSL https://celld.dev/install.sh | sh
```

The installer:

1. detects macOS/Linux and x86-64/ARM64;
2. resolves the `stable` release pointer;
3. downloads the matching gzip and `SHA256SUMS`;
4. verifies the archive;
5. atomically replaces `~/.local/bin/celld`; and
6. prints the command to start it.

It does **not** execute the downloaded binary. Installation must not
accidentally start a partially configured service, turn a package update into
an enrollment attempt, or leave a daemon attached to the installer's terminal.

Start normally:

```sh
celld
```

If this machine is not connected, `celld` creates a short-lived device claim,
prints a URL shaped like:

```text
https://celld.dev/control/auth/<one-time-code>
```

and waits for approval. The browser authenticates the operator, selects the
environment (`prod` by default), and returns an instance credential to the
waiting process. An already-connected machine skips this step.

Cells Cloud remains optional and off the serving/data path. Run standalone
with:

```sh
celld --no-control-plane
```

`CELLD_CLOUD=off` remains the non-CLI equivalent for service managers.

## Runtime configuration

Authentication does not supply or custody the customer's bucket credentials.
Before the engine can serve, the operator must provide the runtime's bucket
configuration, including:

```sh
export S3_ENDPOINT=https://...
export CELLS_BUCKET=...
export CELLS_SCRIPT=...
```

and the applicable AWS/S3 credentials. Missing required runtime configuration
is a startup error. `celld` must fail once with the missing setting; it must not
enter a node-lease retry loop against implicit MinIO/test defaults.

This ordering is deliberate:

1. default startup establishes the optional control-plane identity;
2. runtime configuration is validated;
3. only then are the S3 client, deploy agent, node lease, replication, and
   serving loop started.

The `--no-control-plane` flag skips step 1, not step 2.

## Selecting a release

Stable is the default. Operators can install the tested tip or an exact
immutable release:

```sh
curl -fsSL https://celld.dev/install.sh | CELLD_CHANNEL=edge sh
curl -fsSL https://celld.dev/install.sh | CELLD_VERSION=<full-commit-sha> sh
```

Rerunning the installer is the update operation. There is no separate
self-update path in the binary yet.

## Publishing a new version

Pushing a runtime change to `denoland/cells` `main` is the source event. The
private release gate polls every fifteen minutes, or it can be started
immediately:

```sh
gh workflow run release-edge.yml -R denoland/celld.dev
```

The gate checks the exact current `cells` `main` SHA, runs the public workspace
tests plus the hidden Workerd-derived corpus and deterministic simulator,
builds and validates four native binaries, uploads immutable artifacts to R2,
and advances `edge`.

After inspecting the green run, promote those already-tested bytes:

```sh
sha=$(curl -fsSL https://celld.dev/releases/channels/edge)
gh workflow run promote-release.yml -R denoland/celld.dev -f sha="$sha"
```

Promotion changes only the `stable` pointer; it does not rebuild. Users receive
that version the next time they run the normal install command.

## 2026-07-24 bootstrap failure

The first R2 release contained the public `cells` `main` from before the new
`connect` subcommand. The installer executed:

```sh
celld connect --env prod
```

but that older binary ignored the unknown arguments and entered normal daemon
startup with implicit local test defaults. With no real bucket configured, it
printed repeated:

```text
node-lease acquire failed; retrying (bucket not ready?)
```

This exposed three required invariants:

- unknown CLI arguments must fail instead of falling through to daemon startup;
- the installer must not execute the installed binary; and
- daemon startup must validate required bucket configuration before attempting
  a lease.

The warnings were a symptom of the wrong startup path, not a condition to hide
with quieter logging.
