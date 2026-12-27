FROM rust:1.91-bookworm AS build
WORKDIR /app
COPY Cargo.toml ./
COPY src ./src
COPY migrations ./migrations
COPY static ./static
RUN cargo build --release
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* && groupadd -g 10001 profet && useradd -u 10001 -g profet -m profet && mkdir /data && chown profet:profet /data
COPY --from=build /app/target/release/aarets-profet /usr/local/bin/profet
USER profet
ENV DATABASE_URL=sqlite:///data/profet.sqlite
ENV PORT=8080
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s CMD curl --fail --silent http://127.0.0.1:8080/health || exit 1
CMD ["profet"]
