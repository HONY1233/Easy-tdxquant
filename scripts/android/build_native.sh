#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROFILE="${1:-release}"
API="${ETDX_ANDROID_API:-26}"
ABIS="${ETDX_ANDROID_ABIS:-arm64-v8a x86_64}"

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    if [[ -n "${ANDROID_HOME:-}" && -d "${ANDROID_HOME}/ndk" ]]; then
        ANDROID_NDK_HOME="$(find "${ANDROID_HOME}/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
    elif [[ -d "${HOME}/Zcode/.tooling/android-sdk/ndk" ]]; then
        ANDROID_NDK_HOME="$(find "${HOME}/Zcode/.tooling/android-sdk/ndk" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
    fi
fi
if [[ -z "${ANDROID_NDK_HOME:-}" || ! -d "${ANDROID_NDK_HOME}" ]]; then
    echo "Android NDK not found; set ANDROID_NDK_HOME or ANDROID_HOME" >&2
    exit 1
fi

HOST_TAG="linux-x86_64"
if [[ "$(uname -s)" == "Darwin" ]]; then
    HOST_TAG="darwin-x86_64"
fi
TOOLCHAIN="${ANDROID_NDK_HOME}/toolchains/llvm/prebuilt/${HOST_TAG}"
if [[ ! -d "${TOOLCHAIN}/bin" ]]; then
    echo "NDK LLVM toolchain not found: ${TOOLCHAIN}" >&2
    exit 1
fi

if [[ -d "${HOME}/.agent/tools/cargo/bin" ]]; then
    export RUSTUP_HOME="${RUSTUP_HOME:-${HOME}/.agent/tools/rustup}"
    export CARGO_HOME="${CARGO_HOME:-${HOME}/.agent/tools/cargo}"
    export PATH="${CARGO_HOME}/bin:${PATH}"
fi

case "${PROFILE}" in
    release) BUILD_FLAG="--release"; PROFILE_DIR="release" ;;
    debug) BUILD_FLAG=""; PROFILE_DIR="debug" ;;
    *) echo "usage: $0 [release|debug]" >&2; exit 2 ;;
esac

strip_release() {
    local path="$1"
    if [[ -x "${TOOLCHAIN}/bin/llvm-strip" ]]; then
        "${TOOLCHAIN}/bin/llvm-strip" --strip-unneeded "${path}"
    fi
}

for abi in ${ABIS}; do
    case "${abi}" in
        "arm64-v8a")
            target="aarch64-linux-android"
            clang="aarch64-linux-android${API}-clang"
            cxx="aarch64-linux-android${API}-clang++"
            export CC_aarch64_linux_android="${TOOLCHAIN}/bin/${clang}"
            export CXX_aarch64_linux_android="${TOOLCHAIN}/bin/${cxx}"
            export AR_aarch64_linux_android="${TOOLCHAIN}/bin/llvm-ar"
            export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="${TOOLCHAIN}/bin/${clang}"
            ;;
        x86_64)
            target="x86_64-linux-android"
            clang="x86_64-linux-android${API}-clang"
            cxx="x86_64-linux-android${API}-clang++"
            export CC_x86_64_linux_android="${TOOLCHAIN}/bin/${clang}"
            export CXX_x86_64_linux_android="${TOOLCHAIN}/bin/${cxx}"
            export AR_x86_64_linux_android="${TOOLCHAIN}/bin/llvm-ar"
            export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="${TOOLCHAIN}/bin/${clang}"
            ;;
        *)
            echo "Unsupported ABI: ${abi} (supported: arm64-v8a, x86_64)" >&2
            exit 2
            ;;
    esac

    echo "Building etdx-android for ${abi} (${target}, ${PROFILE})"
    (
        cd "${ROOT}"
        cargo +1.89.0 build --locked -p etdx-android --target "${target}" ${BUILD_FLAG}
    )
    source_so="${ROOT}/target/${target}/${PROFILE_DIR}/libetdx_android.so"
    if [[ ! -f "${source_so}" ]]; then
        echo "Missing native output: ${source_so}" >&2
        exit 1
    fi
    destination="${ROOT}/android/app/src/main/jniLibs/${abi}/libetdx_android.so"
    mkdir -p "$(dirname "${destination}")"
    if [[ "${PROFILE}" == "release" ]]; then
        strip_release "${source_so}"
    fi
    cp "${source_so}" "${destination}"
    echo "Copied ${destination} ($(stat -c%s "${destination}" 2>/dev/null || wc -c < "${destination}") bytes)"
done
