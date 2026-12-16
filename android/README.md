# jot on Android (first cut)

jot itself, built for Android: `src/main.rs` as a library (`libjot.so`),
loaded by Android's NativeActivity, drawn through Vulkan (wgpu), terminals by
libghostty-vt (built by zig for Android). It opens a window on woodwind's
session, as `jot ssh woodwind` does. To try the stack, not yet the phone's
layout (see the "jot: Android" canvas).

## Day to day (pnpm, from the repository's root)

    pnpm emu            # the emulator, headless (crewdroid)
    pnpm emu:gui        # the emulator in a window instead
    pnpm apk            # build, install, bridge, run: asks which device
    pnpm apk:build      # the APK for the device's CPU (x86_64 emulator, arm64 phone)
    pnpm apk:install
    pnpm apk:bridge     # let the device reach this machine's session
    pnpm apk:run
    pnpm apk:logs       # jot's log (panics too)
    pnpm apk:shot       # a screenshot, to android/target/shot.png
    pnpm emu:down

Each asks which device when more than one is connected (the emulator
first, phones by model); `-s SERIAL` or `--emu` says it, and so does
JOT_SERIAL:

    pnpm apk -s 51061FDCQ000GS     # a phone plugged in, USB debugging on
    pnpm apk --emu

The phone reaches the session through the USB cable for now, so it stays
plugged in.

## Needs

The Android SDK at `~/Android/Sdk` (platform 35, build-tools 35.0.0, an NDK),
`cargo-ndk`, the Rust targets `x86_64-linux-android` and
`aarch64-linux-android`, zig (for libghostty-vt), socat, and jot on the PATH
(its `jot bridge`). `android/build-apk.sh ABI` makes the APK without Gradle.

## Reaching the session (for now)

No ssh on the phone: jot runs Android's `nc 127.0.0.1 5690` where the
desktop runs `ssh HOST jot bridge`. `pnpm apk:bridge` runs `jot bridge`
behind a socket only you can open (mode 600) and gives it to the device with
`adb reverse`. Pairing and reaching woodwind from anywhere (Tailscale) come
later.

## Not yet

The soft keyboard is asked for but untried (the emulator image has no
keyboard app); gestures beyond scroll and swipe; the clipboard (kept in jot);
notifications.
