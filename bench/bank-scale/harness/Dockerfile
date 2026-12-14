# SPDX-License-Identifier: Apache-2.0
# The bank-scale harness as a container on the servers' own Docker network (no published-port proxy
# in the path): a JRE, the Linux build of the JNI binding, iproute2 (tc netem adds the round-trip
# time on the harness's eth0, the same for both targets) and the docker CLI (the probes read the
# servers' cgroups through the mounted socket).
#   docker build -f bench/bank-scale/harness/Dockerfile -t oliviadb-bench:dev .
FROM rust:1.100-trixie@sha256:6dcfb310c01d394058c01a3ab1ce8aea6a6c2b837ec4a8d0ce388251d7abcfc5 AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p oliviadb-dli-jni \
 && mkdir -p /out && cp target/release/liboliviadb_dli_jni.so /out/

FROM docker:cli AS dockercli

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update && apt-get install -y --no-install-recommends openjdk-21-jre-headless iproute2 procps ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/liboliviadb_dli_jni.so /opt/liboliviadb_dli_jni.so
COPY --from=dockercli /usr/local/bin/docker /usr/local/bin/docker
