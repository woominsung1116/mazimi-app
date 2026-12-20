# Only the staged In-memory editor source, pinned tests and mobile tree are copied.
FROM node:22-slim@sha256:de170b39439eb0e5a3444ad7d60b015614a381e10fecae2e30ec9e735122f38d
ENV PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1 EXPO_NO_TELEMETRY=1 EXPO_NO_DOTENV=1 EXPO_OFFLINE=1 CI=1 \
    QA_CHROME=/usr/bin/chromium-headless-shell HOME=/tmp MAT_ROOT=/srv/testers \
    EXPO_PUBLIC_API_URL=http://127.0.0.1:8080
WORKDIR /srv/apps/mobile
COPY mobile/package*.json ./
RUN npm ci --no-audit --no-fund --ignore-scripts --legacy-peer-deps && npm cache clean --force
RUN apt-get update && apt-get install -y --no-install-recommends chromium-headless-shell fonts-noto-cjk python3 \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /srv/tools/team-qa
COPY tools/team-qa/package*.json ./
RUN npm ci --omit=dev --ignore-scripts --no-audit --no-fund && npm cache clean --force
COPY tools /srv/tools
COPY testers /srv/testers
COPY --chown=node:node mobile /srv/apps/mobile
ARG TREE
ENV QA_MOBILE_TREE=$TREE
USER node
ENTRYPOINT ["node","editor/preview.mjs"]
