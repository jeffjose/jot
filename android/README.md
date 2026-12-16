# jot on Android (first cut)

jot itself, built for Android: `src/main.rs` as a library (`libjot.so`),
loaded by Android's NativeActivity, drawn through Vulkan (wgpu), terminals by
libghostty-vt (built by zig for Android). It opens a window on woodwind's
session, as `jot ssh woodwind` does. To try the stack, not yet the phone's
layout (see the "jot: Android" canvas).

## Build

Needs the Android SDK at `~/Android/Sdk` (platform 35, build-tools 35.0.0,
an NDK), `cargo-ndk`, and the Rust targets `x86_64-linux-android` (emulator)
and `aarch64-linux-android` (phone).

    android/build-apk.sh                 # x86_64, for the emulator
    android/build-apk.sh arm64-v8a       # a phone

The APK is `android/target/apk/jot.apk`.

## Reaching the session (for now)

No ssh on the phone: jot runs Android's `nc 127.0.0.1 5690` where the
desktop runs `ssh HOST jot bridge`. On woodwind, `jot bridge` behind a
socket only you can open, given to the emulator by adb:

    S=/run/user/$(id -u)/jot-android-bridge.sock
    socat UNIX-LISTEN:$S,mode=600,fork EXEC:"$(which jot) bridge" &
    adb -s emulator-5580 reverse tcp:5690 localfilesystem:$S

Pairing and reaching woodwind from anywhere (Tailscale) come later.

## Run

    adb -s emulator-5580 install -r android/target/apk/jot.apk
    adb -s emulator-5580 shell am start -n dev.jot.android/android.app.NativeActivity
    adb -s emulator-5580 logcat -s jot

## Not yet

The phone's layout (one terminal at a time), the soft keyboard (keys come
from adb or a hardware keyboard), gestures (a finger is the mouse), the
clipboard (kept in jot), notifications.
