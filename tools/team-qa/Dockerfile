# The build context is produced by stage.mjs. No production config is needed.
FROM node:22-slim@sha256:de170b39439eb0e5a3444ad7d60b015614a381e10fecae2e30ec9e735122f38d
ENV NODE_ENV=production PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 \
    QA_WEB=/srv/web MAT_ROOT=/srv/testers QA_STATE=/data \
    QA_ENTRY_FILE=/run/keys/entry QA_BIND=0.0.0.0 PORT=8790 HOME=/tmp \
    QA_INTERNAL_CADDY=1 QA_CHROME=/usr/bin/chromium-headless-shell
WORKDIR /srv/tools/team-qa
RUN apt-get update && apt-get install -y --no-install-recommends \
    chromium-headless-shell fonts-noto-cjk python3 ca-certificates \
    && test -x /usr/bin/chromium-headless-shell \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir /data && chown node:node /data
COPY --chown=node:node tools/team-qa/package*.json ./
RUN npm ci --omit=dev --ignore-scripts --no-fund --no-audit && npm cache clean --force
COPY --chown=node:node testers /srv/testers
COPY --chown=node:node tools /srv/tools
COPY --chown=node:node web /srv/web
ARG REVISION
ENV QA_REVISION=${REVISION}
USER node
EXPOSE 8790
HEALTHCHECK --interval=25s --timeout=5s --start-period=3s --retries=3 CMD ["node","health.mjs"]
CMD ["node","server.mjs"]
