#!/usr/bin/env bash
# Build RARLAB's freeware unrar natively on macOS or Windows, from the source tarball pinned
# (version + SHA-256) in the Dockerfile. Linux builds happen inside the Dockerfile instead.
#
#   scripts/build-unrar.sh OUT_DIR [ARCH]
#
# macOS:   ARCH is arm64 or x86_64 (default: the host's). Writes OUT_DIR/unrar.
# Windows: ARCH must be x64 (UnRAR.vcxproj has no ARM64 configuration). Needs Visual Studio
#          with the C++ workload (present on GitHub's windows runners). Writes OUT_DIR/unrar.exe
#          with the static CRT, so no Visual C++ redistributable is needed.
set -euo pipefail

out=${1:?usage: build-unrar.sh OUT_DIR [ARCH]}
arch=${2:-}
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n 's/^ARG UNRAR_VERSION=//p' "$root/Dockerfile")
sha256=$(sed -n 's/^ARG UNRAR_SHA256=//p' "$root/Dockerfile")
[[ -n "$version" && -n "$sha256" ]] || { echo "UNRAR_VERSION/UNRAR_SHA256 not found in Dockerfile" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL --retry 3 -o "$work/unrar.tgz" "https://www.rarlab.com/rar/unrarsrc-${version}.tar.gz"
if command -v sha256sum >/dev/null; then
  echo "${sha256}  $work/unrar.tgz" | sha256sum -c -
else
  echo "${sha256}  $work/unrar.tgz" | shasum -a 256 -c -
fi
mkdir "$work/src"
tar -xzf "$work/unrar.tgz" -C "$work/src" --strip-components=1
mkdir -p "$out"

case "$(uname -s)" in
  Darwin)
    arch=${arch:-$(uname -m)}
    case "$arch" in arm64 | x86_64) ;; *) echo "unsupported macOS arch $arch" >&2; exit 1 ;; esac
    export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-11.0}
    make -C "$work/src" -f makefile -j"$(sysctl -n hw.ncpu)" unrar \
      CXX="c++ -arch $arch" STRIP=strip \
      CXXFLAGS="-O2 -std=c++14 -DRAR_SMP -D_FILE_OFFSET_BITS=64 -D_LARGEFILE_SOURCE" \
      LDFLAGS="-arch $arch -pthread"
    install -m 0755 "$work/src/unrar" "$out/unrar"
    ;;
  MINGW* | MSYS* | CYGWIN*)
    arch=${arch:-x64}
    [[ "$arch" == x64 ]] || { echo "unsupported Windows arch $arch (only x64)" >&2; exit 1; }
    vswhere="$(cygpath -u "${ProgramFiles:-C:\\Program Files} (x86)")/Microsoft Visual Studio/Installer/vswhere.exe"
    msbuild=$("$vswhere" -latest -requires Microsoft.Component.MSBuild -find 'MSBuild\**\Bin\MSBuild.exe' | head -1 | tr -d '\r')
    [[ -n "$msbuild" ]] || { echo "MSBuild not found (install Visual Studio with C++)" >&2; exit 1; }
    msbuild=$(cygpath -u "$msbuild")
    # The project pins the long-gone v140_xp toolset; build with the installed one instead.
    case "$("$msbuild" -version -nologo | tail -1 | tr -d '\r' | cut -d. -f1)" in
      16) toolset=v142 ;;
      17) toolset=v143 ;;
      18) toolset=v145 ;;
      *) echo "unknown MSBuild version" >&2; exit 1 ;;
    esac
    (cd "$work/src" && "$msbuild" UnRAR.vcxproj -nologo -m -v:minimal \
      -p:Configuration=Release -p:Platform=x64 -p:PlatformToolset="$toolset" \
      -p:WindowsTargetPlatformVersion=10.0)
    exe=$(find "$work/src" -iname 'unrar.exe' -path '*Release*' | head -1)
    [[ -n "$exe" ]] || { echo "UnRAR.exe was not produced" >&2; exit 1; }
    cp "$exe" "$out/unrar.exe"
    ;;
  *)
    echo "use the Dockerfile to build unrar on $(uname -s)" >&2
    exit 1
    ;;
esac
"$out/unrar" | sed -n 1,2p
