#!/bin/sh
# jot on Android, first cut: libjot.so built with cargo-ndk, packed into an
# APK with the SDK's build-tools (no Gradle), signed with a debug key.
#   android/build-apk.sh [x86_64|arm64-v8a ...]   (default: x86_64)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
bt=$sdk/build-tools/35.0.0
export ANDROID_NDK_HOME=${JOT_NDK:-$(ls -d "$sdk"/ndk/* | sort -V | tail -1)}
abis=${*:-x86_64}
out=$here/target/apk
# Only the ABIs asked for this time.
rm -rf "$out/stage"
mkdir -p "$out/stage/lib"
cd "$here"
for abi in $abis; do
    cargo ndk -t "$abi" -P 26 -o "$out/stage/lib" build --release
done
"$bt/aapt2" link -o "$out/unsigned.apk" --manifest AndroidManifest.xml -I "$sdk/platforms/android-35/android.jar"
(cd "$out/stage" && zip -qr "$out/unsigned.apk" lib)
"$bt/zipalign" -f -p 4 "$out/unsigned.apk" "$out/aligned.apk"
# Android's own debug key (~/.android/debug.keystore), the same for every
# build here: a phone takes an update only from the key it was installed
# with, and a key under target/ went with each fresh checkout.
key=${JOT_KEYSTORE:-$HOME/.android/debug.keystore}
mkdir -p "$(dirname "$key")"
[ -f "$key" ] || keytool -genkeypair -keystore "$key" -storepass android -keypass android -alias androiddebugkey -dname "CN=Android Debug,O=Android,C=US" -keyalg RSA -keysize 2048 -validity 10000 >/dev/null 2>&1
"$bt/apksigner" sign --ks "$key" --ks-pass pass:android --key-pass pass:android --out "$out/jot.apk" "$out/aligned.apk"
ls -la "$out/jot.apk"
