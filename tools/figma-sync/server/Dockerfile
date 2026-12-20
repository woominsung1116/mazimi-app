FROM node:22-slim@sha256:de170b39439eb0e5a3444ad7d60b015614a381e10fecae2e30ec9e735122f38d AS client
ENV NODE_ENV=production HOME=/data CODEX_HOME=/data/.codex PATH=/srv/node_modules/.bin:$PATH
WORKDIR /srv
COPY package.json package-lock.json ./
RUN apt-get update && apt-get install --no-install-recommends -y ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && npm ci --omit=dev --ignore-scripts --no-fund --no-audit \
    && npm cache clean --force && codex --version \
    && mkdir -p /data/.codex && chown -R node:node /data && chmod 700 /data /data/.codex
COPY config.toml entry.sh ./
USER node
ENTRYPOINT ["sh","/srv/entry.sh"]
CMD ["codex","mcp","list"]

FROM client AS worker
COPY client.mjs render.mjs sync.mjs worker.mjs ./
CMD ["node","worker.mjs"]
