# Releasing fenzbd

Images and binaries are published by exactly one workflow,
[`.github/workflows/release.yml`](../.github/workflows/release.yml). It runs only when a GitHub
Release is **published** (no manual dispatch, no push trigger).

## Cutting a release

1. Bump `version` under `[workspace.package]` in `Cargo.toml` and merge it to `main`.
2. A repository admin creates the release (this also creates the tag `vX.Y.Z`):
   `gh release create vX.Y.Z --target main --generate-notes` (add `--prerelease` for `-rc.N`).
3. The workflow then:
   - checks that the tag equals the workspace version;
   - builds the web UI once and, from it, native macOS (aarch64, x86_64; deployment target 11.0)
     and Windows (x86_64, static CRT) binaries, each with `unrar` built by
     `scripts/build-unrar.sh` from the same pinned source. Nothing is pushed unless all of these
     build;
   - builds the web UI inside the Dockerfile (`web/dist/client`, embedded by `fenzbd-api`'s build.rs)
     (`pnpm -C web install --frozen-lockfile && pnpm -C web build`);
   - cross-compiles static musl binaries (x86_64, aarch64) and the multi-arch image, with no
     QEMU;
   - pushes `ghcr.io/menelsystems/fenzbd` tagged `X.Y.Z`, `X.Y` (stable only), `latest`
     (stable only) and `sha-<short>`, with BuildKit provenance (`mode=max`) and an SBOM;
   - creates GitHub build-provenance and SBOM attestations for the image digest, and signs the
     digest with cosign (keyless, Sigstore);
   - uploads `fenzbd-vX.Y.Z-linux-{x86_64,aarch64}-musl.tar.gz`,
     `fenzbd-vX.Y.Z-macos-{aarch64,x86_64}.tar.gz`, `fenzbd-vX.Y.Z-windows-x86_64.zip` and
     `SHA256SUMS` to the Release and attests every archive;
   - a second job pulls the image by digest and runs the verification commands below.

The archives contain `fenzbd`, `unrar`, the README and the licences (Linux: README only if the
licences are missing). The macOS and Windows binaries are not code-signed or notarized: that needs
an Apple Developer ID and a Windows signing certificate, which the project does not have. The image's `unrar` is built from
RARLAB's freeware source (`unrarsrc-7.3.2`, SHA-256 pinned in the Dockerfile). RARLAB's licence
allows free redistribution of the `unrar` binary; it does not allow using the source to recreate
the RAR compression algorithm. fenzbd only extracts.

## What protects publishing

| Control | Where | Effect |
| --- | --- | --- |
| Ruleset `release-tags` (id 29078253) | repo settings | Only repository admins can create, update or delete tags `v*`; tags cannot be moved or force-pushed after a release. Releases therefore need an admin. |
| Environment `release` (id 30087812237) | repo settings | A deployment tag policy only: the publish job can only deploy from `v*` tags. It adds no approval step, and repository admins can bypass it. A required reviewer can be added to the environment if a human sign-off before each publish is wanted. |
| Workflow `permissions` | `release.yml` | Top level is `{}`; each job asks only for what it needs. |
| Pinned actions | `release.yml` | Every third-party action is pinned to a full commit SHA. |

## GHCR package settings (manual, after the first release)

GHCR package settings only exist once the first image has been pushed, and several of them have
no API. After the first release:

1. Open <https://github.com/orgs/menelsystems/packages/container/fenzbd/settings>.
2. **Connect repository**: link the package to `menelsystems/fenzbd` (it normally links
   automatically from the `org.opencontainers.image.source` label; confirm it did).
3. **Manage Actions access**: add `menelsystems/fenzbd` with role **Write**, and remove any other
   repositories.
4. **Manage access**: remove individual users and teams with Write or Admin, leaving only the
   linked repository (and org owners, who cannot be removed).
5. **Change visibility**: set to **Public** so anyone can pull and verify.
6. Optionally disable "Inherit access from source repository" if you want package permissions
   managed only by steps 3 and 4.

## Be honest: what this does and does not guarantee

These settings reduce who can publish. They do not make it impossible. An organisation owner
holding a personal access token with `write:packages` can still `docker push` to
`ghcr.io/menelsystems/fenzbd` by hand, and could even reuse a tag name.

The guarantee comes from verification. Every legitimate image carries a GitHub build-provenance
attestation and a cosign signature whose signing identity is
`menelsystems/fenzbd/.github/workflows/release.yml@refs/tags/v*`. An image pushed from a laptop has
neither, so both checks below fail for it. Consumers must verify; do not trust a tag.

```sh
# GitHub attestation (needs the gh CLI)
gh attestation verify oci://ghcr.io/menelsystems/fenzbd:<tag> \
  --repo menelsystems/fenzbd \
  --signer-workflow menelsystems/fenzbd/.github/workflows/release.yml

# cosign signature
cosign verify \
  --certificate-identity-regexp '^https://github\.com/menelsystems/fenzbd/\.github/workflows/release\.yml@refs/tags/v[0-9][^@]*$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  ghcr.io/menelsystems/fenzbd:<tag>
```

Binary tarballs: `gh attestation verify fenzbd-vX.Y.Z-linux-x86_64-musl.tar.gz --repo menelsystems/fenzbd`.

For anything automated, resolve the tag to a digest once, verify that digest, and pin the digest
(never re-resolve the tag after verifying, since a tag can move):

```sh
digest=$(docker buildx imagetools inspect ghcr.io/menelsystems/fenzbd:<tag> --format '{{.Manifest.Digest}}')
# run the gh attestation / cosign verify commands above against ghcr.io/menelsystems/fenzbd@$digest
# then deploy ghcr.io/menelsystems/fenzbd@$digest
```

Provenance and the cosign signature are on the image index digest. The per-platform SPDX SBOMs
are attested against each platform's manifest digest (an SBOM describes one platform image).

### Enforce it in Kubernetes

Sigstore policy-controller (`ClusterImagePolicy`); label the namespace with
`policy.sigstore.dev/include=true`:

```yaml
apiVersion: policy.sigstore.dev/v1beta1
kind: ClusterImagePolicy
metadata:
  name: fenzbd-signed-by-release-workflow
spec:
  images:
    - glob: ghcr.io/menelsystems/fenzbd**
  authorities:
    - keyless:
        url: https://fulcio.sigstore.dev
        identities:
          - issuer: https://token.actions.githubusercontent.com
            subjectRegExp: '^https://github\.com/menelsystems/fenzbd/\.github/workflows/release\.yml@refs/tags/v[0-9][^@]*$'
      ctlog:
        url: https://rekor.sigstore.dev
```

Kyverno equivalent:

```yaml
apiVersion: kyverno.io/v1
kind: ClusterPolicy
metadata:
  name: verify-fenzbd-image
spec:
  validationFailureAction: Enforce
  webhookTimeoutSeconds: 30
  rules:
    - name: signed-by-release-workflow
      match:
        any:
          - resources:
              kinds: [Pod]
      verifyImages:
        - imageReferences: ["ghcr.io/menelsystems/fenzbd*"]
          mutateDigest: true
          required: true
          attestors:
            - entries:
                - keyless:
                    issuer: https://token.actions.githubusercontent.com
                    subjectRegExp: '^https://github\.com/menelsystems/fenzbd/\.github/workflows/release\.yml@refs/tags/v[0-9][^@]*$'
                    rekor:
                      url: https://rekor.sigstore.dev
```

### Docker Compose

Compose cannot verify signatures itself; verify first, then deploy the digest:

```sh
cosign verify --certificate-identity-regexp '^https://github\.com/menelsystems/fenzbd/\.github/workflows/release\.yml@refs/tags/v[0-9][^@]*$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  ghcr.io/menelsystems/fenzbd:1.2.3 > /dev/null && echo verified
docker buildx imagetools inspect ghcr.io/menelsystems/fenzbd:1.2.3 --format '{{.Manifest.Digest}}'
```

```yaml
services:
  fenzbd:
    # Digest printed by the command above, after the verification passed.
    image: ghcr.io/menelsystems/fenzbd:1.2.3@sha256:<digest>
    user: "65532:65532"
    ports: ["8080:8080"]
    volumes:
      - ./config:/config
      - ./downloads:/downloads
    environment:
      TZ: Europe/Berlin
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    restart: unless-stopped
```

## Image design notes

- **Multi-arch without QEMU**: the Dockerfile cross-compiles both architectures on the build
  host's native architecture (`cargo-zigbuild` for fenzbd, `zig c++ -target <arch>-linux-musl`
  for `unrar`) and picks the right binaries per `TARGETARCH` in the `scratch` stage. We chose this
  over per-arch native runners plus a manifest merge because it is one job on one runner, the two
  compiles run in parallel and share one cache, the binary tarballs come from the very same build,
  and it needs no extra merge/digest plumbing. Zig, cargo-zigbuild, unrar and the base images are
  all pinned and SHA-256 verified.
- **Size**: the `dist` profile (fat LTO, one codegen unit, stripped, `opt-level = 3`,
  `panic = "unwind"`) gives a ~14 MB fenzbd; the whole amd64 image is about 18 MB (uncompressed, `docker image inspect`). CI fails a PR
  if the amd64 image grows past the budget in `.github/workflows/ci.yml`.
- **Zoneinfo**: all zones, recompiled in the compact "slim" TZif format, cost about 230 KB, under
  the 400 KB threshold, so the complete database is included and any `TZ=Area/City` works
  (checked against musl, including DST after 2037).
- **TLS roots**: the image has no CA bundle. NNTP and SMTP use the bundled webpki roots; the HTTP
  client (RSS, URL grabber, notifications) falls back to bundled roots when the OS trust store is
  empty.
- **Pinning**: the `# syntax=` frontend and every base image (`rust`, `node`, `debian`) are pinned
  by `@sha256` digest. pnpm is fetched from the npm registry and verified against a pinned SHA-512
  (`web/package.json` `packageManager` has no hash, so the hash lives in the Dockerfile args;
  keep the versions equal), and the web install uses `--frozen-lockfile --ignore-scripts`. Zoneinfo is
  compiled from the `tzdata.zi` in the digest-pinned Debian image, so it is reproducible.
