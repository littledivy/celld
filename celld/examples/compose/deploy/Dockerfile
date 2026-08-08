# celld deploy needs esbuild on PATH for Worker code; graft the locally
# built celld binary (the `celld-image` build context is the celld
# service's image) onto a Node image with esbuild.
FROM celld-image AS celld

FROM node:22-bookworm-slim
RUN npm install -g esbuild
COPY --from=celld /usr/local/bin/celld /usr/local/bin/celld
ENTRYPOINT ["celld"]
