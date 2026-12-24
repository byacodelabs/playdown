#!/usr/bin/env bash
# Build the Android APK and sign it.
#
#   scripts/build-apk.sh                      # release key from ~/.playdown-signing/ (keystore + `pass`)
#   KEYSTORE=/path/x.jks KS_PASS=... scripts/build-apk.sh   # another release key
#   NO_RELEASE_KEY=1 scripts/build-apk.sh     # debug key (testing only)
#   UNSIGNED_ONLY=1 scripts/build-apk.sh           # aligned but unsigned (CI signs in a job of its own)
# Keep a backup of the release keystore: without it an installed app cannot be updated.
#
# Needs: JDK 17, Android SDK + NDK (ANDROID_HOME, NDK_HOME), Rust with the
# aarch64-linux-android target, pnpm. Output: ./playdown-mobile.apk
set -euo pipefail
cd "$(dirname "$0")/.."

: "${ANDROID_HOME:?set ANDROID_HOME}" "${NDK_HOME:?set NDK_HOME}"
[ -n "${JAVA_HOME:-}" ] && export PATH="$JAVA_HOME/bin:$PATH"

pnpm install --frozen-lockfile
pnpm tauri android build --apk --target aarch64

BT=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
UNSIGNED=src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk
# A template with X's: GNU mktemp (Linux, CI) refuses a name without them.
WORK=$(mktemp -d "${TMPDIR:-/tmp}/playdown-apk.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
ALIGNED="$WORK/aligned.apk"
"$BT/zipalign" -f -p 4 "$UNSIGNED" "$ALIGNED"

if [ -n "${UNSIGNED_ONLY:-}" ]; then
  cp "$ALIGNED" playdown-mobile-unsigned.apk
  echo "built (unsigned): $(pwd)/playdown-mobile-unsigned.apk"
  exit 0
fi

DEFAULT_DIR="$HOME/.playdown-signing"
if [ -z "${KEYSTORE:-}" ] && [ -z "${NO_RELEASE_KEY:-}" ] && [ -f "$DEFAULT_DIR/playdown-release.jks" ]; then
  KEYSTORE="$DEFAULT_DIR/playdown-release.jks"
  export KS_PASS="$(cat "$DEFAULT_DIR/pass")"
fi
if [ -n "${KEYSTORE:-}" ]; then
  "$BT/apksigner" sign --ks "$KEYSTORE" --ks-pass "env:KS_PASS" --out playdown-mobile.apk "$ALIGNED"
else
  echo "!! no KEYSTORE set: signing with the debug key. Do not distribute this build." >&2
  if [ ! -f "$HOME/.android/debug.keystore" ]; then
    mkdir -p "$HOME/.android"
    keytool -genkeypair -keystore "$HOME/.android/debug.keystore" -storepass android -keypass android \
      -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
  fi
  "$BT/apksigner" sign --ks "$HOME/.android/debug.keystore" --ks-pass pass:android --out playdown-mobile.apk "$ALIGNED"
fi
"$BT/apksigner" verify playdown-mobile.apk && echo "built: $(pwd)/playdown-mobile.apk"
