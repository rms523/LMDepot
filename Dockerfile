# Stage 1: Build React + Vite frontend
FROM node:22-slim AS frontend
WORKDIR /app
COPY package.json package-lock.json* ./
RUN npm install
COPY index.html tsconfig.json tsconfig.node.json vite.config.ts ./
COPY public ./public
COPY src ./src
RUN npm run build

# Stage 2: Build Rust server with embedded frontend assets
FROM rust:1.83-slim AS backend
WORKDIR /app
COPY --from=frontend /app/dist ./dist
COPY server ./server
WORKDIR /app/server
RUN cargo build --release

# Stage 3: Minimal runtime image
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates procps util-linux \
    && rm -rf /var/lib/apt/lists/*

COPY --from=backend /app/server/target/release/lmdepot /usr/local/bin/lmdepot

ENV LMDEPOT_HOST=0.0.0.0 \
    LMDEPOT_PORT=7842 \
    LMDEPOT_DATA_DIR=/data

VOLUME ["/data"]
EXPOSE 7842

ENTRYPOINT ["/usr/local/bin/lmdepot"]
