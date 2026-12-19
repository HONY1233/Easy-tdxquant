#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MODE="${1:-debug}"
NATIVE_PROFILE="${ETDX_NATIVE_PROFILE:-release}"

if [[ -z "${JAVA_HOME:-}" && -d "${HOME}/Zcode/.tooling/jdk-21.0.2" ]]; then
    export JAVA_HOME="${HOME}/Zcode/.tooling/jdk-21.0.2"
fi
if [[ -z "${ANDROID_HOME:-}" && -d "${HOME}/Zcode/.tooling/android-sdk" ]]; then
    export ANDROID_HOME="${HOME}/Zcode/.tooling/android-sdk"
fi
if [[ -n "${JAVA_HOME:-}" ]]; then
    export PATH="${JAVA_HOME}/bin:${PATH}"
fi
if [[ -z "${ANDROID_HOME:-}" || ! -d "${ANDROID_HOME}" ]]; then
    echo "Android SDK not found; set ANDROID_HOME" >&2
    exit 1
fi

if [[ ! -f "${ROOT}/android/local.properties" ]]; then
    printf 'sdk.dir=%s\n' "${ANDROID_HOME}" > "${ROOT}/android/local.properties"
fi

"${ROOT}/scripts/android/build_native.sh" "${NATIVE_PROFILE}"

case "${MODE}" in
    debug) TASK="assembleDebug" ;;
    release) TASK="assembleRelease" ;;
    *) echo "usage: $0 [debug|release]" >&2; exit 2 ;;
esac

GRADLE_ARGS=()
if [[ "${MODE}" == "debug" && -n "${ETDX_DEBUG_ABI:-}" ]]; then
    GRADLE_ARGS+=("-PetdxDebugAbi=${ETDX_DEBUG_ABI}")
fi
if [[ "${MODE}" == "release" && -n "${ETDX_RELEASE_ABI:-}" ]]; then
    GRADLE_ARGS+=("-PetdxReleaseAbi=${ETDX_RELEASE_ABI}")
fi

cd "${ROOT}/android"
./gradlew --no-daemon "${TASK}" "${GRADLE_ARGS[@]}"
