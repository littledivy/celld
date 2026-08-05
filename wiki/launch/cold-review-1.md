# Cold review 1 — celld.dev, 2026-08-04

A context-free agent reviewed https://celld.dev/ as an outside visitor. No
repo access, no wiki, no git history — the public site, the public GitHub
repo, and whatever it could do by following the site's own instructions.
It read all five docs pages, ran `install.sh` into a temp root, stood up
MinIO, deployed a Counter with `celld deploy`, `kill -9`'d the node,
deleted the local state directory, restarted, and watched the counter come
back from the bucket. RPO=0 held; the bucket layout matched the docs.

Its verdict, short form: the docs and the product are strong, the
homepage oversells in places, and the old product name is still in
shipped artifacts. The demo it did in five minutes is the product, and
the homepage does not make anyone want to try it.

**The single biggest finding is not on this list.** Most of the wrong
strings a visitor hits — the Litestream README, `LITESTREAM_BIN` and
`GOMEMLIMIT` in `--help`, the AWS access key id logged at startup, the
`~/.aws` read — are in the **shipped v0.0.2 release**, not in this tree.
They were fixed here by the aws-sdk removal and the in-process replicator
and were verified fixed during this pass. A release is the fix. See
[[launch-tweet]]: the announcement must not point at a repository that
contradicts it.

Checked items were fixed on 2026-08-04 in the same commit as this file.
Unchecked items are open, with a note where a decision was made not to
act.

## Honesty and maturity

- [ ] ~~Put "alpha, v0.0.2" on the homepage above the fold.~~ **Declined,
      ry:** the homepage should not undersell. `/docs/security` and
      `/docs/limitations` both open on the alpha boundary, which is where
      an evaluator reads it. The footer now links Security directly.
- [ ] ~~Soften "Your Workers and Durable Objects code runs unchanged".~~
      **Declined for the page**, same reason — the claim keeps its
      `(supported APIs →)` link to the compat matrix, which is the
      evidence vehicle. It is still flagged for the launch tweet, where
      there is no such affordance ([[launch-tweet]]).
- [x] Add a footer: source, releases, docs, security, Apache-2.0, and
      Deno Land Inc. The page previously ended on the chalkboard with no
      licence, no repo link and no way to anything. It links releases
      rather than naming a version, so it cannot go stale.

## The numbers

`/docs/testing` says "A number without its conditions has no value." The
homepage violated it.

- [x] The key-characteristics table now carries its measurement
      conditions, in the same footnote style as the chart: speed and
      density are one node with trivial cells on an M-series laptop over
      loopback, with the 2 vCPU activation figure named so the laptop
      number is not read as fleet performance; durability is a 4 vCPU /
      8 GB single-region fleet against a region-local bucket. It links
      `/docs/testing`.
- [ ] Add a warm-cell request latency row (docs: p50 ~1.1 ms, p99 ~7 ms).
      **Not done** — it reads as underselling next to the stateless row,
      and the conditions footnote now explains the difference. Revisit if
      anyone actually raises the 0.3 ms / 7 ms gap.
- [ ] Reconcile failover: homepage `~20 s`, docs `~11 s at the tail`.
      Both are real measurements of different runs (three-node SIGKILL
      versus ten-node halt-two); the homepage publishes the slower one.
      Left alone, but the two pages should say which run each is.

## The cost chart

- [x] Tooltip said `Cells $486/mo` and `CELLS BREAKDOWN`. Now `celld`.
- [x] The "1× cheaper" contradiction is gone. `ratioText()` states
      "Durable Objects is cheaper here" wherever celld costs more, and
      gives one decimal below 10× — the 10-cell dot now reads honestly,
      and 8.5× is no longer rounded to 8×.
- [x] The "0.1 resident cells" label is gone; that dot reads "Under one
      resident cell". The tooltip takes an optional `data-head` for it.

## The evidence exhibits

The agent's first read of the Orange Cloud Report screenshot was that we
had fabricated a hostile review of Cloudflare. It checked: the 2/10, the
subscores and the date all match orangecloud.report exactly, and both
images *are* links to their sources. Nothing on screen said so.

- [x] Each exhibit now carries a source strip: "orangecloud.report ·
      12 July 2026" and "cloudflarestatus.com · 16 July 2026", with an
      external-link arrow. Both dates were verified against the live
      pages before being written down.
- [ ] Decide the register. A 2/10 "operationally terrifying" screenshot
      and a "Major Impact" outage banner still sit twelve lines above
      "we love Cloudflare … a love letter to their idea". The
      love-letter paragraph is the best on the page. Open.
- [ ] Minor: in the review screenshot the score numbers (2/7/4/5) sit
      half a row above their labels. A bug in the source page, but we
      display it.

## Stale strings — the rename never finished

- [x] `celld --help` line one read `celld — deterministic celld
      successor`. It now reads `celld — self-hosted, distributed Durable
      Objects`, the same line as the site. (The original was `celld2 —
      deterministic celld successor`, broken by the celld2 → celld
      promotion in `377ba9b`.)
- [x] `uninstall.sh` said "Removed the Cells runtime and retained
      releases", which was wrong twice: the name, and the fact that it
      deletes them. Now "Removed celld and its retained releases". The
      guard message no longer says "Cells" either.
- [x] `install.sh` claimed the release directory "appears only after
      verification" when the only check is gzip's CRC. It now says what
      it does.
- [x] `--help` no longer advertises the Managed Control Plane:
      `--control-plane` and `celld connect` are out of the usage block
      and the options list. **The functionality is untouched**, per ry —
      hidden, not removed.

## The README contradicts the site

- [x] **Already fixed in this tree.** HEAD's README says celld
      replicates the SQLite database itself and that the image contains
      the `celld` binary. The Litestream text the agent read is in the
      v0.0.2 tag. Ships with the next release.

## Engine and compat bugs found while running it

- [x] **`request.url` ignored the `Host` header** and always returned
      `http://celld.local/…`, silently breaking hostname routing and
      absolute redirects. `request_url()` now prefers the absolute-form
      URI, then `X-Forwarded-Host`/`X-Forwarded-Proto`, then `Host`,
      keeping `celld.local` only for a request carrying none. Verified
      by hand: a plain request reports the listener, `Host: example.com`
      reports `http://example.com/x?a=1`, and a forwarded pair reports
      `https://app.example.com/x?a=1`.
- [x] **AWS access key id logged at INFO on startup.** Gone with the
      aws-sdk removal — verified, a bogus-bucket start now logs only
      `object_store` provider selection, no key material.
- [x] **`/docs/limitations` claimed celld does not read `~/.aws`.** True
      at HEAD: `object_store` 0.11.2 has no profile support and
      `AmazonS3Builder::from_env()` reads only `AWS_*`. The agent
      observed the old aws-sdk behaviour in v0.0.2. No doc change needed.
- [x] `celld diagnose` reported `rss_bytes=1` on macOS — the not-Linux
      sentinel printed as a measurement. It now reports `unknown`, the
      same way the report already handles a missing load age.
      `tests/lab/fleet.sh` treats `unknown` as unhealthy alongside `0`.
- [x] `ok listen 127.0.0.1:8080` inside `diagnose` read as a running
      listener. It now says `(bind check; diagnose does not serve)`.
      The bind itself is a real check and stays.

## Undisclosed surface

- [x] `celld connect` / `--control-plane` removed from `--help`; see
      above. The site never mentioned them and still does not.

## Install script

- [ ] The `docker run ghcr.io/denoland/celld` box shows the help screen
      rather than starting a node. **Kept deliberately, ry:** seeing the
      help text is the intended outcome of that box. A `--bucket
      s3://NAME` variant was tried and reverted.

## Site polish

- [x] 404s returned raw `{"error":"not_found"}` with no nav. The worker
      now serves a prerendered `404.html` in the docs shell for requests
      that accept HTML, and keeps the JSON body for API clients — both
      verified against a local wrangler dev. The assets binding is used
      rather than `not_found_handling`, which would have stopped
      `/api`, `/auth` and `/control` from reaching the worker at all.
- [x] Large vertical dead space between the architecture diagram and the
      Reliability panel. Closed by the diagram rework: the bucket went to
      34 x 60 cells and the single stacked card became three nodes with a
      traffic rail, so the drawing fills its own frame. Measured after:
      76 px from the diagram to the Reliability panel, 76 px from the
      chalkboard to the footer — a section gap, not a void.
- [x] Responsive CSS verified at 390 px by rendering the page in a narrow
      iframe (the browser tool still will not resize the window). No
      horizontal overflow: the document is 386 px inside a 390 px frame,
      and the cost chart fits without its scroll container engaging. The
      install boxes wrap, the exhibits go single-column, the portrait
      schematic replaces the landscape one, and the footer stacks. One
      real defect found and fixed: the chalkboard credit uses a negative
      top margin to sit under the note, and the phone breakpoint shrank
      the note's margin without shrinking the pull-up, so the two lines
      nearly touched.

Clean: no console errors, no dead links, all 11 links resolve.

## The one structural change

- [x] Give the hero a third path that is not a shell command. Rather
      than the reviewer's local-quickstart script, the hero now carries
      the [[north-star]] sentence itself, under "- or tell your agent -":
      *"create a distributed chat app with vite, use celld.dev and
      exe.dev, 5 VMs"*, copyable like the other two. The product's stated
      goal is to be reachable from one sentence, so the page shows the
      sentence instead of describing the property. It is styled as prose,
      not a command — no `$`, and it wraps.

      The sentence says **2 VMs**, which is the run
      [[round-7-friction-log]] actually records (2026-07-30,
      v0.0.1). A draft said 5; nothing in the wiki has ever run 5, and a
      sentence on the homepage is a promise that a stranger can paste it
      and succeed, so it went back to the number with a log behind it.

      Still worth doing before launch: round 7 reached a live app, but it
      needed MinIO plus hand-built systemd SSH tunnels — exe.dev VMs have
      no private network — and a custom embed script, because
      `celld deploy` rejected asset-bearing projects. Neither is in the
      sentence. Re-run it on the current build and log the result, so the
      homepage's promise rests on the shipping version rather than on
      v0.0.1.

## What is working, per the agent

Not a checklist — things not to break.

- "self-hosted, distributed Durable Objects" as the subtitle. Instant
  comprehension in two seconds, which it called rare.
- "The bucket is the coordinator — no membership protocol, no failure
  detector, no consensus." The whole product in five words.
- The KEY CHARACTERISTICS table reads like a real datasheet.
- `/docs/cloudflare-compat` naming its own silent gaps by name
  ("`connect()` currently gives an inert stub. It does not throw") — the
  most trustworthy page on the site, and nobody publishes that.
- `/docs/testing` on differential execution against workerd, deterministic
  simulation, and testing the checkers with deliberately broken protocol
  variants.
- "Self-hosting is not automatically more reliable. It makes the failure
  domain explicit and inspectable."
- The closing chalkboard, `celld = V8 + SQLite + LTX` / "a stateful
  distributed system that rests entirely on S3". The agent thought that
  second line is a better hero subtitle than the one we have.
