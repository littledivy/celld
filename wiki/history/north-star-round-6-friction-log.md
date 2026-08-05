# North Star round 6: default stable path

Date: 2026-07-27

Scope: give a fresh agent only the launch sentence and public product
surfaces. Build a new real-time Vite chat app on a new exe.dev VM using the
default celld.dev installer, then prove public HTTPS and two-client WSS.

Credential hygiene: this record excludes deploy, storage, enrollment, and API
credentials. The one-time enrollment URL is deliberately omitted.

## Result

The default path succeeded.

- VM and public URL: <https://northstar-r6-chat.exe.xyz>
- Installation: `inst_5cd66cbd24cf0d0a112f8b0658713a65`
- Script: `northstar-r6-chat`
- Wrangler deployment: `ed14288e-82b0-4697-bd36-926dbff68dc2`
- Runtime version: `93d57d4cdab5a1e8`
- HTTP proof: `200`, expected `Northstar Chat · Cells` document
- WSS proof: two independent public clients received the same message,
  payload, and server-assigned ID
  `ca6ca133-6c2c-4368-8641-300626898174`

The agent began outside the repository, did not inspect source, history, the
wiki, prior projects, VMs, or deployments, and installed the default stable
channel with the literal public command. One browser approval was the only
human intervention.

## Timeline

- Created the new `northstar-r6-chat` exe.dev VM and accepted its host key on
  first SSH contact.
- Installed stable with `curl -fsSL celld.dev/install.sh | sh`.
- Started celld on `0.0.0.0:8000`, approved its one-time enrollment link, and
  confirmed the control-plane connection.
- Created a new app from the public Vite chat scaffold.
- Installed Node.js 22 after discovering that a default exe.dev Ubuntu VM has
  neither Node nor npm.
- Built the single-file Vite client and Durable Object Worker.
- Used `celld token` to obtain the three Wrangler exports without persisting or
  logging their values.
- Deployed `northstar-r6-chat` through Wrangler and restarted celld with the
  explicit script selector required by the shared environment.
- Selected port 8000 in exe.dev, made the proxy public, and verified HTTPS plus
  a real broadcast between two public WebSocket clients.
- Confirmed the celld process, listener, and public HTTP endpoint remained live
  after the proof.

## Friction and ambiguity

1. **A fresh exe.dev VM does not include Node or npm.** Celld's docs state the
   Wrangler minimum but do not give the fresh-VM installation step. The agent
   installed Node.js 22 before it could run `npm install`.
2. **Installations are hard to identify in the dashboard.** Rows are displayed
   as `celld`, so the VM corresponding to an installation is not apparent.
3. **A shared environment requires script selection.** Once an account has
   several deployments, bare `celld` exits with the available names and asks
   for `--script NAME`. The error is actionable, but the copy-paste exe.dev
   recipe assumes an empty environment.
   **Resolved 2026-07-28:** a fleet now has one current application and every
   node loads its latest successfully committed deployment.
4. **The Wrangler URL is a compatibility placeholder.** The actual public URL
   is the exe.dev VM URL. The docs explain this, but it is easy to treat
   Wrangler's final line as authoritative.
5. **Native Wrangler static assets remain unsupported.** The public scaffold
   avoids the gap by importing a single-file Vite build as a Worker text
   module.
6. **First SSH contact needs host-key acceptance.** The documented celld.dev
   recipe already includes `StrictHostKeyChecking=accept-new`; the new-VM
   output itself does not mention it.

## Product interpretation

Stable promotion and the prior platform fixes moved the literal default path
from blocked to proven. The next work is no longer “make deployment possible.”
It is deciding how much scaffolding celld.dev should own, removing the fresh-VM
Node surprise, naming installations after their hosts, and deciding whether
reusable headless enrollment belongs in the product.
