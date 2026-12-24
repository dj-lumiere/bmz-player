#!/usr/bin/env bash
# Cross build the Windows x64 portable ZIP on Linux, following the Windows job in
# .github/workflows/release-apps.yml.
#
#   scripts/cross-build-windows.sh
#
# Everything downloaded or built stays in BMZ_CROSS_DIR (default ../bmz-cross).
# Each dependency is prepared once, so later runs only rebuild changed Rust code.
#
# Settings (environment variables):
#   BMZ_CROSS_DIR          cache and output directory
#   BMZ_JOBS               parallel build jobs (default: CPU count, at most 12)
#   BMZ_UPDATE_PUBLIC_KEY  embedded update key, the same as the CI variable
#   BMZ_ZIP_LEVEL          ZIP compression level (default 1, which is fast)
#   BMZ_INCREMENTAL=1      incremental release build. Rebuilds are much faster and
#                          the code is a little less optimized than in CI.
#   BMZ_EXTRA_SKINS        skin folders to bundle, separated by ":" (for example the
#                          SocialSkin Dark folder of the Melodia repository). Each must
#                          sit in a Git work tree, only its tracked files are copied,
#                          and it should carry its own license notes.
#
# Running this accepts the Microsoft license for the MSVC CRT and Windows SDK
# that xwin downloads.
#
# Host requirements: rustup, LLVM (clang-cl, lld-link, llvm-lib, llvm-rc,
# llvm-nm, libclang), gcc, make, git, curl, unzip, python3, node, apt-get.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
root="${BMZ_CROSS_DIR:-$(dirname "$repo")/bmz-cross}"
mkdir -p "$root"/{bin,dl,out,sys}
root="$(cd "$root" && pwd)"
cpus="$(nproc)"
jobs="${BMZ_JOBS:-$((cpus < 12 ? cpus : 12))}"

step() { printf '==> [%4ds] %s\n' "$SECONDS" "$*"; }
die() { echo "error: $*" >&2; exit 1; }

# Values shared with CI come from the workflow so that they follow its updates.
workflow="$repo/.github/workflows/release-apps.yml"
workflow_value() { sed -n "s/^ *$1: *//p" "$workflow" | head -n 1 | tr -d '\r'; }
toolchain="$(workflow_value RUSTUP_TOOLCHAIN)"
target="$(workflow_value BMZ_WINDOWS_TARGET)"
vcpkg_commit="$(workflow_value BMZ_VCPKG_COMMIT)"
[[ -n "$toolchain" && -n "$target" && -n "$vcpkg_commit" ]] || die "cannot read $workflow"
target_var="${target//-/_}"

xwin_version=0.10.0
# The upstream release that provides the Microsoft runtime DLLs, and the hash of
# its windows-runtime.json, which lists the hash of every DLL
runtime_tag=v0.5.5
runtime_inventory_sha256=792fe4647f1e6a8560f28d0bc1e59c9e2556d6ca8cfae9cd1cb3373383e3026c

llvm_bin="${BMZ_LLVM_BIN:-/usr/lib/llvm-22/bin}"
[[ -x "$llvm_bin/clang-cl" ]] || llvm_bin="$(dirname "$(command -v clang-cl)")"
for tool in clang-cl lld-link llvm-lib llvm-rc llvm-nm; do
    [[ -x "$llvm_bin/$tool" ]] || die "$tool not found in $llvm_bin"
done
for tool in rustup gcc make git curl unzip python3 node; do
    command -v "$tool" >/dev/null || die "required command not found: $tool"
done
export PATH="$root/bin:$llvm_bin:$PATH"

fetch() { # url file sha256
    if [[ ! -f "$2" ]]; then
        curl -fL --retry 3 -o "$2.part" "$1"
        mv "$2.part" "$2"
    fi
    echo "${3,,}  $2" | sha256sum -c --quiet - || die "checksum mismatch: $2"
}

# NASM for the FFmpeg assembly code, unpacked without root if it is missing
if ! command -v nasm >/dev/null; then
    if [[ ! -x "$root/sys/usr/bin/nasm" ]]; then
        step "Unpacking NASM"
        (cd "$root/dl" && apt-get download nasm && dpkg-deb -x nasm_*.deb "$root/sys")
    fi
    export PATH="$root/sys/usr/bin:$PATH"
fi

# Rust toolchain
if ! rustup run "$toolchain" rustc -V >/dev/null 2>&1 ||
    ! rustup component list --toolchain "$toolchain" --installed | grep -q '^rust-src'; then
    step "Installing Rust $toolchain"
    rustup toolchain install "$toolchain" --profile minimal --component rust-src
fi

# MSVC CRT and Windows SDK
xwin="$root/xwin"
if [[ ! -f "$xwin/.done" ]]; then
    step "Downloading the MSVC CRT and Windows SDK"
    archive="$root/dl/xwin-$xwin_version.tar.gz"
    [[ -f "$archive" ]] || curl -fL --retry 3 -o "$archive" \
        "https://github.com/Jake-Shadle/xwin/releases/download/$xwin_version/xwin-$xwin_version-x86_64-unknown-linux-musl.tar.gz"
    tar -xzf "$archive" -C "$root/bin" --strip-components=1 \
        "xwin-$xwin_version-x86_64-unknown-linux-musl/xwin"
    "$root/bin/xwin" --accept-license --arch x86_64 --cache-dir "$root/dl/xwin" \
        splat --output "$xwin"
    touch "$xwin/.done"
fi
msvc_includes=("$xwin/crt/include" "$xwin/sdk/include/ucrt" "$xwin/sdk/include/um"
    "$xwin/sdk/include/shared" "$xwin/sdk/include/winrt")
msvc_libs=("$xwin/crt/lib/x86_64" "$xwin/sdk/lib/um/x86_64" "$xwin/sdk/lib/ucrt/x86_64")
win_include="$(IFS=';'; echo "${msvc_includes[*]}")"
win_lib="$(IFS=';'; echo "${msvc_libs[*]}")"

# llvm-rc takes the place of rc.exe. "--" keeps a Unix input path from being
# read as an option.
cat >"$root/bin/rc.exe" <<EOF
#!/usr/bin/env bash
exec env INCLUDE="$win_include" "$llvm_bin/llvm-rc" "\${@:1:\$#-1}" -- "\${!#}"
EOF
chmod +x "$root/bin/rc.exe"
# FFmpeg's makedef script calls lib.exe
ln -sf "$llvm_bin/llvm-lib" "$root/bin/lib.exe"

# FFmpeg, built from the same source, patches and options as the vcpkg port in CI
ffmpeg="$root/ffmpeg"
ffmpeg_configure=(
    --toolchain=msvc --target-os=win32 --arch=x86_64 --enable-cross-compile
    --cc=clang-cl --cxx=clang-cl --ld=lld-link --ar=llvm-lib --nm=llvm-nm
    --ranlib=: --strip=: --host-cc=gcc --host-ld=gcc
    --host-cflags= --host-ldflags= --pkg-config=false
    --enable-pic --disable-doc --enable-runtime-cpudetect --disable-autodetect
    --enable-w32threads --enable-d3d11va --enable-d3d12va --enable-dxva2 --enable-mediafoundation
    --disable-ffmpeg --disable-ffplay --disable-ffprobe
    --enable-avcodec --enable-avdevice --enable-avformat --enable-avfilter
    --enable-swresample --enable-swscale
    --disable-network --disable-static --enable-shared --enable-optimizations
    # MSVC has no inline assembly, so CI builds without it
    --disable-inline-asm
    "--extra-cflags=--target=x86_64-pc-windows-msvc -MD -O2 -DHAVE_UNISTD_H=0"
    "--extra-ldflags=-OPT:REF -OPT:ICF"
)
ffmpeg_key="$vcpkg_commit $(printf '%s\n' "${ffmpeg_configure[@]}" | sha256sum | cut -c1-16)"
if [[ "$(cat "$ffmpeg/.done" 2>/dev/null)" != "$ffmpeg_key" ]]; then
    step "Fetching the vcpkg FFmpeg port"
    port_repo="$root/vcpkg-port"
    [[ -d "$port_repo/.git" ]] || git init -q "$port_repo"
    git -C "$port_repo" sparse-checkout set ports/ffmpeg
    git -C "$port_repo" fetch -q --depth 1 --filter=blob:none \
        https://github.com/microsoft/vcpkg.git "$vcpkg_commit"
    git -C "$port_repo" -c advice.detachedHead=false checkout -q --detach FETCH_HEAD
    port="$port_repo/ports/ffmpeg"

    version="$(sed -n 's/^ *"version": *"\(.*\)",/\1/p' "$port/vcpkg.json" | head -n 1)"
    sha512="$(sed -n 's/^ *SHA512 \([0-9a-f]*\).*/\1/p' "$port/portfile.cmake" | head -n 1)"
    source_archive="$root/dl/ffmpeg-n$version.tar.gz"
    [[ -f "$source_archive" ]] || curl -fL --retry 3 -o "$source_archive" \
        "https://github.com/ffmpeg/ffmpeg/archive/n$version.tar.gz"
    echo "$sha512  $source_archive" | sha512sum -c --quiet - || die "FFmpeg source checksum mismatch"

    step "Building FFmpeg $version"
    rm -rf "$root/ffmpeg-build" "$ffmpeg"
    mkdir -p "$root/ffmpeg-build/src" "$root/ffmpeg-build/obj"
    tar -xzf "$source_archive" -C "$root/ffmpeg-build/src" --strip-components=1
    while read -r patch_name; do
        (cd "$root/ffmpeg-build/src" && patch -s -p1 <"$port/$patch_name")
    done < <(sed -n '/PATCHES/,/^)/s/^ *\([0-9][0-9A-Za-z._-]*\.patch\).*/\1/p' "$port/portfile.cmake")
    (
        cd "$root/ffmpeg-build/obj"
        export INCLUDE="$win_include" LIB="$win_lib"
        # makedef lists the exported symbols with $NM
        export NM=llvm-nm
        ../src/configure --prefix="$ffmpeg" "${ffmpeg_configure[@]}" >configure.log ||
            { tail -n 30 ffbuild/config.log; exit 1; }
        make -j"$jobs" >make.log 2>&1 || { grep -i -B3 'error' make.log | head -n 40; exit 1; }
        make install >install.log 2>&1 || { tail -n 30 install.log; exit 1; }
    )
    # FFmpeg installs the MSVC import libraries next to the DLLs
    mkdir -p "$ffmpeg/lib"
    find "$ffmpeg/bin" -name '*.lib' -exec cp {} "$ffmpeg/lib/" \;
    for lib in avcodec avdevice avfilter avformat avutil swresample swscale; do
        [[ -f "$ffmpeg/lib/$lib.lib" ]] || die "missing import library: $lib.lib"
    done
    echo "$ffmpeg_key" >"$ffmpeg/.done"
fi

# ASIO SDK, with the release and checksum of prepare-asio-sdk.ps1
asio_release="$(sed -n "s/^\$release = '\(.*\)'.*/\1/p" "$repo/scripts/prepare-asio-sdk.ps1" | tr -d '\r')"
asio_sha256="$(sed -n "s/^\$sha256 = '\(.*\)'.*/\1/p" "$repo/scripts/prepare-asio-sdk.ps1" | tr -d '\r')"
asio="$root/asio/$asio_release"
if [[ ! -f "$asio/.done" ]]; then
    step "Downloading the ASIO SDK"
    fetch "https://download.steinberg.net/sdk_downloads/$asio_release.zip" \
        "$root/dl/$asio_release.zip" "$asio_sha256"
    rm -rf "$asio" && mkdir -p "$asio"
    unzip -q "$root/dl/$asio_release.zip" -d "$asio"
    touch "$asio/.done"
fi

# Microsoft VC and UCRT DLLs. They are taken unmodified from an official
# Windows release, where CI copied them from Visual Studio and the Windows SDK.
# Only those files are downloaded from the large ZIP, using HTTP ranges.
runtime="$root/runtime-$runtime_tag"
if [[ ! -f "$runtime/.done" ]]; then
    step "Fetching the Microsoft runtime DLLs"
    rm -rf "$runtime" && mkdir -p "$runtime"
    python3 -I - "$runtime" "$runtime_inventory_sha256" \
        "https://github.com/hyrorre/bmz-player/releases/download/$runtime_tag/bmz-player-$runtime_tag-windows-x64-portable.zip" <<'EOF'
import hashlib, io, json, os, sys, urllib.request, zipfile

output, inventory_sha256, url = sys.argv[1:]


class Remote(io.RawIOBase):
    def __init__(self):
        with self.get("bytes=0-0") as response:
            self.size = int(response.headers["Content-Range"].split("/")[1])
        self.position = 0

    def get(self, span):
        request = urllib.request.Request(url, headers={"Range": span})
        return urllib.request.urlopen(request, timeout=60)

    def seekable(self):
        return True

    def readable(self):
        return True

    def tell(self):
        return self.position

    def seek(self, offset, whence=0):
        self.position = offset + (0, self.position, self.size)[whence]
        return self.position

    def readinto(self, buffer):
        length = min(len(buffer), self.size - self.position)
        if length <= 0:
            return 0
        with self.get(f"bytes={self.position}-{self.position + length - 1}") as response:
            data = response.read()
        buffer[: len(data)] = data
        self.position += len(data)
        return len(data)


def save(name, data):
    with open(os.path.join(output, name), "wb") as file:
        file.write(data)


with zipfile.ZipFile(io.BufferedReader(Remote(), 1 << 16)) as archive:
    # The release keeps the DLLs in dll/ or next to the executable
    names = {n.rsplit("/", 1)[1].lower(): n for n in archive.namelist() if n.lower().endswith(".dll")}
    licenses = "BMZ Player/resources/licenses/"
    inventory = archive.read(licenses + "windows-runtime.json")
    if hashlib.sha256(inventory).hexdigest() != inventory_sha256:
        sys.exit("windows-runtime.json checksum mismatch")
    save("windows-runtime.json", inventory)
    save("windows-runtime-notice.txt", archive.read(licenses + "windows-runtime-notice.txt"))
    for entry in json.loads(inventory.decode("utf-8-sig")):
        data = archive.read(names[entry["name"].lower()])
        if hashlib.sha256(data).hexdigest() != entry["sha256"]:
            sys.exit(f"checksum mismatch: {entry['name']}")
        save(entry["name"], data)
EOF
    touch "$runtime/.done"
fi

# cargo-about for the Rust license report
if [[ ! -x "$root/tools/bin/cargo-about" ]]; then
    step "Installing cargo-about"
    cargo install --locked --features cli cargo-about --root "$root/tools" \
        --target-dir "$root/tools/build" -j "$jobs"
fi

# Only submodules that were never checked out, so local skin work is left alone
missing="$(git -C "$repo" submodule status | sed -n 's/^-[0-9a-f]* \([^ ]*\).*/\1/p')"
if [[ -n "$missing" ]]; then
    step "Checking out submodules"
    # shellcheck disable=SC2086
    git -C "$repo" submodule update --init -- $missing
fi

# Cross compilation environment. Host build scripts keep using the Linux tools.
export CARGO_TARGET_DIR="$root/target"
if [[ "${BMZ_INCREMENTAL:-}" == 1 ]]; then
    export CARGO_INCREMENTAL=1
fi
export "CARGO_TARGET_${target_var^^}_LINKER=lld-link"
export "CC_$target_var=clang-cl" "CXX_$target_var=clang-cl" "AR_$target_var=llvm-lib"
export "CFLAGS_$target_var=--target=x86_64-pc-windows-msvc"
export "CXXFLAGS_$target_var=--target=x86_64-pc-windows-msvc /EHsc"
bindgen_args="--target=x86_64-pc-windows-msvc"
for dir in "${msvc_includes[@]}"; do bindgen_args+=" -isystem$dir"; done
export "BINDGEN_EXTRA_CLANG_ARGS_$target_var=$bindgen_args"
export LIBCLANG_PATH="${LIBCLANG_PATH:-$(dirname "$llvm_bin")/lib}"
# clang-cl and lld-link read these two. gcc ignores them.
export INCLUDE="$win_include" LIB="$win_lib"
export FFMPEG_DIR="$ffmpeg"
export CPAL_ASIO_DIR="$asio/ASIOSDK"
# asio-sys looks for vcvarsall.bat unless this is set
export VCINSTALLDIR="$xwin"
# Read by crates/bmz-player/build.rs to find rc.exe
export BMZ_RC_TOOLKIT_DIR="$root/bin"

cargo_build=(cargo "+$toolchain" build -Z build-std=std,panic_abort --locked
    --target "$target" --release -j "$jobs")

cd "$repo"
step "Building bmz-player"
"${cargo_build[@]}" -p bmz-player
step "Building bmz-updater"
# Static CRT like CI. A separate target directory keeps the two sets of flags
# from invalidating each other.
(
    export CARGO_TARGET_DIR="$root/target-updater"
    export CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+crt-static"
    "${cargo_build[@]}" -p bmz-updater
)

step "Packaging"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1 | tr -d '\r')"
stage="$root/stage/BMZ Player"
resources="$stage/resources"
licenses="$resources/licenses"
rm -rf "$root/stage"
mkdir -p "$stage/updater" "$resources/skins" "$resources/songs" "$resources/fonts/noto-cjk" "$licenses"

cp "$root/target/$target/release/bmz-player.exe" "$stage/"
cp "$root/target-updater/$target/release/bmz-updater.exe" "$stage/updater/"

copy_tree() { # repository directory, destination. Takes files that Git does not ignore.
    local source="$1" destination="$2" file
    [[ -d "$source" ]] || die "missing directory: $source"
    mkdir -p "$destination"
    destination="$(cd "$destination" && pwd)"
    (
        cd "$source"
        # A submodule lists its own files. ".git" and ".DS_Store" stay out, and so
        # do files that were deleted but are still in the index.
        git ls-files -z -co --exclude-standard . |
            while IFS= read -r -d '' file; do
                [[ "$file" == .DS_Store || "$file" == */.DS_Store || ! -f "$file" ]] ||
                    printf '%s\0' "$file"
            done |
            xargs -0 -r cp --parents -t "$destination"
    )
}
for skin in default Rmz-skin mz-select Luxez-Flat; do
    copy_tree "data/skins/$skin" "$resources/skins/$skin"
done
# Bundled skins from other repositories: tracked files only, so user data and
# caches that the skin writes stay out.
if [[ -n "${BMZ_EXTRA_SKINS:-}" ]]; then
    IFS=: read -r -a extra_skins <<<"$BMZ_EXTRA_SKINS"
    for skin_dir in "${extra_skins[@]}"; do
        [[ -d "$skin_dir" ]] || die "missing skin folder: $skin_dir"
        skin_name="$(basename "$skin_dir")"
        skin_dest="$resources/skins/$skin_name"
        mkdir -p "$skin_dest"
        skin_dest="$(cd "$skin_dest" && pwd)"
        (
            cd "$skin_dir"
            git ls-files -z . |
                while IFS= read -r -d '' file; do
                    [[ -f "$file" ]] && printf '%s\0' "$file"
                done |
                xargs -0 -r cp --parents -t "$skin_dest"
        )
    done
fi
copy_tree data/songs/sample-playable "$resources/songs/sample-playable"
copy_tree data/ai_models "$resources/ai_models"
cp docs/skins-README.txt "$resources/skins/README.txt"
cp data/fonts/noto-cjk/NotoSansCJK-Regular.ttc "$resources/fonts/noto-cjk/"
cp LICENSE "$licenses/BMZ-GPL-3.0-only.txt"
cp docs/licenses.md "$licenses/license-notes.md"
cp THIRD-PARTY-NOTICES.txt "$licenses/third-party-notices.txt"
cp data/fonts/noto-cjk/LICENSE "$licenses/NotoSansCJK-OFL-1.1.txt"
cp assets/app-icon/bmz-player.ico "$resources/bmz-player.ico"

# The license report only changes with the dependency list
about_key="$(cat Cargo.lock about.toml about.hbs | sha256sum | cut -c1-16)"
about="$root/licenses-$about_key.txt"
if [[ ! -s "$about" ]]; then
    step "Generating the Rust dependency license report"
    PATH="$root/tools/bin:$PATH" cargo "+$toolchain" about generate --workspace --locked --fail \
        --target "$target" --output-file "$about.part" about.hbs
    mv "$about.part" "$about"
fi
cp "$about" "$licenses/rust-dependency-licenses.txt"

cp "$ffmpeg"/bin/*.dll "$stage/"
cp "$runtime"/*.dll "$stage/"
cp "$runtime"/windows-runtime.json "$runtime"/windows-runtime-notice.txt "$licenses/"

node scripts/generate-update-metadata.mjs package "$stage" portable windows-x64 "$version" grouped flat

zip="$root/out/bmz-player-windows-x64-portable.zip"
rm -f "$zip"
python3 -I - "$root/stage" "$zip" "${BMZ_ZIP_LEVEL:-1}" <<'EOF'
import os, sys, zipfile

base, output, level = sys.argv[1], sys.argv[2], int(sys.argv[3])
with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED, compresslevel=level) as archive:
    for directory, subdirectories, files in os.walk(base):
        subdirectories.sort()
        # Compress-Archive in CI adds an entry for a directory without files
        if not files and directory != base:
            archive.write(directory, os.path.relpath(directory, base))
        for name in sorted(files):
            path = os.path.join(directory, name)
            stored = name.lower().endswith((".mp4", ".jpg", ".ogg", ".mp3", ".webm"))
            archive.write(path, os.path.relpath(path, base), zipfile.ZIP_STORED if stored else None)
EOF
step "Done: $zip"
