# syntax=docker/dockerfile:1.17@sha256:38387523653efa0039f8e1c89bb74a30504e76ee9f565e25c9a09841f9427b05
#
# fenzbd: minimal multi-arch (linux/amd64, linux/arm64) image built FROM scratch.
#
# Both architectures are cross-compiled on the build host's native architecture, so there
# is no QEMU emulation anywhere:
#   * fenzbd  : cargo-zigbuild  -> <arch>-unknown-linux-musl, fully static, `dist` profile
#   * unrar   : `zig c++ -target <arch>-linux-musl`, fully static
# The final stage picks the binaries for $TARGETARCH. BuildKit only builds the stages the
# requested platform needs, so a single-arch build never compiles the other architecture.
#
# Build:  docker build -t fenzbd .
#         docker buildx build --platform linux/amd64,linux/arm64 -t fenzbd .

ARG TARGETARCH
ARG RUST_IMAGE=rust:1.99.1-trixie@sha256:8a4e90c7946b74626488b1446f712c0fe0ed1a596cbd3d871684bc9c5433ae07
ARG NODE_IMAGE=node:24-slim@sha256:f3690d9da7fcdea20facb2f14f08cbd0f6e442164d8b4bae44f11e850597b48f
ARG DEBIAN_IMAGE=debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

# ---- pinned third-party inputs (every download is SHA-256 verified) ---------------------
ARG ZIG_VERSION=0.17.1
ARG ZIG_SHA256_X86_64=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
ARG ZIG_SHA256_AARCH64=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795
ARG CARGO_ZIGBUILD_VERSION=0.24.1
ARG CARGO_ZIGBUILD_SHA256_X86_64=32581c8e13f27a807bb244aaaac870522f5b51263c766cf77b1a99771ce9fa5c
ARG CARGO_ZIGBUILD_SHA256_AARCH64=70bb4c9cc71a6d16211b9079996e3cd588671053312adeff4d043499ed887601
# RARLAB's freeware unrar source. Its licence permits redistributing the unrar binary
# (not creating RAR-compatible compressors). See README / docs/RELEASING.md.
ARG UNRAR_VERSION=7.3.2
ARG UNRAR_SHA256=f61a1160d6e2ebbda2ad353c8e82f62ab4312f97fde23c6c2c982d25e0014f99
# pnpm for the web build, fetched from the npm registry and verified against this SHA-512
# (same hash corepack would pin in web/package.json `packageManager`). Keep web/package.json's
# `packageManager` equal to "pnpm@${PNPM_VERSION}+sha512.${PNPM_SHA512}".
ARG PNPM_VERSION=12.28.0
ARG PNPM_SHA512=1dbe73bc3b975a92803cb58b5e65e761ac22e60990e6bc5b5d89b73df616eec74aaee5f83290ddd628fec2988fe869fbfb88117f68a2c86c5d125bdab7321369

# ---- web UI (only when web/package.json exists) -----------------------------------------
FROM --platform=$BUILDPLATFORM ${NODE_IMAGE} AS web
ARG PNPM_VERSION PNPM_SHA512
WORKDIR /src
COPY . .
# The SPA build writes into crates/fenzbd-api/ui (embedded by rust-embed). Before web/
# lands this is a no-op and the committed ui/ is used as-is. Lifecycle scripts of
# dependencies are disabled (--ignore-scripts); enable one explicitly if a dep truly needs it.
RUN set -eux; \
    if [ -f web/package.json ]; then \
      node -e 'fetch(process.argv[1]).then(r=>{if(!r.ok)throw new Error(r.status);return r.arrayBuffer()}).then(b=>require("fs").writeFileSync("/tmp/pnpm.tgz",Buffer.from(b)))' \
        "https://registry.npmjs.org/pnpm/-/pnpm-${PNPM_VERSION}.tgz"; \
      echo "${PNPM_SHA512}  /tmp/pnpm.tgz" | sha512sum -c -; \
      npm install -g --ignore-scripts /tmp/pnpm.tgz; \
      pnpm -C web install --frozen-lockfile --ignore-scripts; \
      pnpm -C web build; \
    else echo "no web/package.json: using the committed ui/"; fi

# ---- cross toolchain ---------------------------------------------------------------------
FROM --platform=$BUILDPLATFORM ${RUST_IMAGE} AS toolchain
ARG BUILDARCH
ARG ZIG_VERSION ZIG_SHA256_X86_64 ZIG_SHA256_AARCH64
ARG CARGO_ZIGBUILD_VERSION CARGO_ZIGBUILD_SHA256_X86_64 CARGO_ZIGBUILD_SHA256_AARCH64
RUN set -eux; \
    case "$BUILDARCH" in \
      amd64) HOST=x86_64;  ZIG_SHA="$ZIG_SHA256_X86_64";  CZB_SHA="$CARGO_ZIGBUILD_SHA256_X86_64" ;; \
      arm64) HOST=aarch64; ZIG_SHA="$ZIG_SHA256_AARCH64"; CZB_SHA="$CARGO_ZIGBUILD_SHA256_AARCH64" ;; \
      *) echo "unsupported build arch $BUILDARCH" >&2; exit 1 ;; \
    esac; \
    cd /tmp; \
    curl -fsSLO "https://ziglang.org/download/${ZIG_VERSION}/zig-${HOST}-linux-${ZIG_VERSION}.tar.xz"; \
    echo "${ZIG_SHA}  zig-${HOST}-linux-${ZIG_VERSION}.tar.xz" | sha256sum -c -; \
    mkdir /opt/zig; tar -xJf "zig-${HOST}-linux-${ZIG_VERSION}.tar.xz" -C /opt/zig --strip-components=1; \
    ln -s /opt/zig/zig /usr/local/bin/zig; \
    curl -fsSLO "https://github.com/rust-cross/cargo-zigbuild/releases/download/v${CARGO_ZIGBUILD_VERSION}/cargo-zigbuild-${HOST}-unknown-linux-gnu.tar.xz"; \
    echo "${CZB_SHA}  cargo-zigbuild-${HOST}-unknown-linux-gnu.tar.xz" | sha256sum -c -; \
    tar -xJf "cargo-zigbuild-${HOST}-unknown-linux-gnu.tar.xz" -C /usr/local/bin --strip-components=1 \
      "cargo-zigbuild-${HOST}-unknown-linux-gnu/cargo-zigbuild" 2>/dev/null \
      || tar -xJf "cargo-zigbuild-${HOST}-unknown-linux-gnu.tar.xz" -C /usr/local/bin cargo-zigbuild; \
    rm -f /tmp/*.tar.xz; \
    zig version; cargo-zigbuild --version

# ---- fenzbd (static musl, dist profile) --------------------------------------------------
FROM toolchain AS src
WORKDIR /src
COPY . .
COPY --from=web /src/crates/fenzbd-api/ui /src/crates/fenzbd-api/ui

FROM src AS fenzbd-amd64
ARG TARGET=x86_64-unknown-linux-musl
RUN --mount=type=cache,id=fenzbd-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=fenzbd-target-amd64,target=/src/target \
    --mount=type=cache,id=fenzbd-zig-amd64,target=/root/.cache/cargo-zigbuild \
    set -eux; \
    rustup target add "$TARGET"; \
    cargo zigbuild --locked --profile dist --target "$TARGET" -p fenzbd; \
    install -D "target/$TARGET/dist/fenzbd" /out/fenzbd

FROM src AS fenzbd-arm64
ARG TARGET=aarch64-unknown-linux-musl
RUN --mount=type=cache,id=fenzbd-cargo-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=fenzbd-target-arm64,target=/src/target \
    --mount=type=cache,id=fenzbd-zig-arm64,target=/root/.cache/cargo-zigbuild \
    set -eux; \
    rustup target add "$TARGET"; \
    cargo zigbuild --locked --profile dist --target "$TARGET" -p fenzbd; \
    install -D "target/$TARGET/dist/fenzbd" /out/fenzbd

# ---- unrar (static, from RARLAB source) --------------------------------------------------
FROM toolchain AS unrar-src
ARG UNRAR_VERSION UNRAR_SHA256
RUN set -eux; \
    curl -fsSLo /tmp/unrar.tgz "https://www.rarlab.com/rar/unrarsrc-${UNRAR_VERSION}.tar.gz"; \
    echo "${UNRAR_SHA256}  /tmp/unrar.tgz" | sha256sum -c -; \
    mkdir /unrar; tar -xzf /tmp/unrar.tgz -C /unrar --strip-components=1

FROM unrar-src AS unrar-amd64
ARG ZT=x86_64-linux-musl
RUN set -eux; cd /unrar; \
    make -f makefile -j"$(nproc)" unrar \
      CXX="zig c++ -target $ZT" STRIP=true \
      CXXFLAGS="-Os -fPIC -std=c++14 -DRAR_SMP -DRARDLL_NO -D_FILE_OFFSET_BITS=64 -D_LARGEFILE_SOURCE" \
      LDFLAGS="-static -pthread -s"; \
    install -D unrar /out/unrar

FROM unrar-src AS unrar-arm64
ARG ZT=aarch64-linux-musl
RUN set -eux; cd /unrar; \
    make -f makefile -j"$(nproc)" unrar \
      CXX="zig c++ -target $ZT" STRIP=true \
      CXXFLAGS="-Os -fPIC -std=c++14 -DRAR_SMP -DRARDLL_NO -D_FILE_OFFSET_BITS=64 -D_LARGEFILE_SOURCE" \
      LDFLAGS="-static -pthread -s"; \
    install -D unrar /out/unrar

# ---- arch-independent files: passwd/group, writable dirs, zoneinfo -----------------------
FROM --platform=$BUILDPLATFORM ${DEBIAN_IMAGE} AS meta
# zoneinfo comes from the digest-pinned base image (tzdata.zi source), so it is reproducible.
RUN set -eux; \
    mkdir -p /rootfs/etc /rootfs/config /rootfs/downloads /rootfs/usr/share/zoneinfo; \
    echo 'fenzbd:x:65532:65532:fenzbd:/config:/sbin/nologin' > /rootfs/etc/passwd; \
    echo 'fenzbd:x:65532:' > /rootfs/etc/group; \
    # Re-compile tzdata in the compact "slim" TZif format (POSIX TZ footer instead of
    # pre-expanded transitions): all zones fit in a few hundred KB instead of ~1 MB+.
    # Only the canonical names are kept (no posix/ right/ duplicates).
    zic -b slim -d /rootfs/usr/share/zoneinfo /usr/share/zoneinfo/tzdata.zi; \
    du -sk /rootfs/usr/share/zoneinfo

# Select this platform's binaries (COPY --from cannot expand variables, FROM can).
FROM fenzbd-${TARGETARCH} AS fenzbd-bin
FROM unrar-${TARGETARCH} AS unrar-bin

# ---- release tarball inputs: `docker build --target binaries -o out .` -------------------
FROM scratch AS binaries
COPY --from=fenzbd-amd64 /out/fenzbd /x86_64/fenzbd
COPY --from=unrar-amd64 /out/unrar /x86_64/unrar
COPY --from=fenzbd-arm64 /out/fenzbd /aarch64/fenzbd
COPY --from=unrar-arm64 /out/unrar /aarch64/unrar

# ---- final image -------------------------------------------------------------------------
FROM scratch
ARG VERSION=dev
ARG REVISION=unknown
LABEL org.opencontainers.image.title="fenzbd" \
      org.opencontainers.image.description="A sabnzbd-compatible Usenet downloader written in Rust" \
      org.opencontainers.image.source="https://github.com/menelsystems/fenzbd" \
      org.opencontainers.image.url="https://github.com/menelsystems/fenzbd" \
      org.opencontainers.image.documentation="https://github.com/menelsystems/fenzbd#docker" \
      org.opencontainers.image.licenses="GPL-2.0-or-later" \
      org.opencontainers.image.vendor="menelsystems" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}"

COPY --from=meta /rootfs/etc/ /etc/
COPY --from=meta /rootfs/usr/share/zoneinfo/ /usr/share/zoneinfo/
COPY --from=meta --chown=65532:65532 /rootfs/config /config
COPY --from=meta --chown=65532:65532 /rootfs/downloads /downloads
COPY --from=fenzbd-bin /out/fenzbd /usr/bin/fenzbd
COPY --from=unrar-bin /out/unrar /usr/bin/unrar

ENV FENZBD_UNRAR=/usr/bin/unrar \
    HOME=/config
USER 65532:65532
WORKDIR /config
EXPOSE 8080
VOLUME ["/config", "/downloads"]
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
  CMD ["/usr/bin/fenzbd", "healthcheck", "127.0.0.1:8080"]
ENTRYPOINT ["/usr/bin/fenzbd", "-f", "/config/sabnzbd.ini", "-s", "0.0.0.0:8080"]
