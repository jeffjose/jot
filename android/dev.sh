#!/bin/sh
# jot on Android, day to day:
#   android/dev.sh emu       start the emulator (crewdroid, headless) and wait for it
#   android/dev.sh gui       the emulator in a window (instead of emu)
#   android/dev.sh view      watch a headless one in a window (scrcpy)
#   android/dev.sh build     build the APK (x86_64, for the emulator)
#   android/dev.sh install   install it on the emulator
#   android/dev.sh bridge    let the emulator reach this machine's session
#   android/dev.sh run       start jot on the emulator (again: restarted)
#   android/dev.sh logs      jot's log
#   android/dev.sh shot      a screenshot, to android/target/shot.png
#   android/dev.sh go        build, install, bridge, run
#   android/dev.sh down      stop the bridge and the emulator
# Only the emulator is ever addressed (JOT_SERIAL, default emulator-5580),
# never a phone plugged in.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
export ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
export ANDROID_SDK_ROOT=$ANDROID_HOME
export PATH=$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH
serial=${JOT_SERIAL:-emulator-5580}
adb="adb -s $serial"
sock=/run/user/$(id -u)/jot-android-bridge.sock
pidfile=$here/target/bridge.pid

case "${1:-}" in
emu)
    npx -y crewdroid up --count 1
    adb -s "$serial" wait-for-device
    echo "emulator up: $serial"
    ;;
gui)
    # The same phone as `emu`, in a window of its own (one at a time on
    # the port: a headless one is stopped first). Read-only, as crewdroid
    # starts it: what is installed goes with it, so `go` again after.
    if adb devices | grep -q "^$serial"; then
        $adb emu kill >/dev/null 2>&1 || true
        while adb devices | grep -q "^$serial"; do sleep 0.5; done
    fi
    port=${serial#emulator-}
    setsid emulator -avd "${JOT_AVD:-crew-android-34-google_atd}" -port "$port" -gpu host -feature Vulkan \
        -no-audio -no-boot-anim -read-only >"$here/target/emulator.log" 2>&1 &
    adb -s "$serial" wait-for-device
    until [ "$($adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do sleep 1; done
    echo "emulator up in a window: $serial"
    ;;
view)
    command -v scrcpy >/dev/null || { echo "scrcpy is not installed (sudo apt install scrcpy)"; exit 1; }
    scrcpy -s "$serial" --window-title "jot on Android" &
    ;;
build)
    "$here/build-apk.sh" x86_64
    ;;
install)
    $adb install -r "$here/target/apk/jot.apk"
    ;;
bridge)
    mkdir -p "$here/target"
    if [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null; then
        echo "bridge already running"
    else
        rm -f "$sock"
        setsid socat "UNIX-LISTEN:$sock,mode=600,fork" "EXEC:$(command -v jot) bridge" >/dev/null 2>&1 &
        echo $! >"$pidfile"
        sleep 0.3
    fi
    $adb reverse tcp:5690 "localfilesystem:$sock"
    echo "bridge: emulator port 5690 -> jot bridge"
    ;;
run)
    $adb shell am start -S -n dev.jot.android/android.app.NativeActivity
    ;;
logs)
    $adb logcat -s jot
    ;;
shot)
    mkdir -p "$here/target"
    $adb exec-out screencap -p >"$here/target/shot.png"
    echo "$here/target/shot.png"
    ;;
go)
    "$0" build && "$0" install && "$0" bridge && "$0" run
    ;;
down)
    [ -f "$pidfile" ] && kill "$(cat "$pidfile")" 2>/dev/null || true
    rm -f "$pidfile" "$sock"
    npx -y crewdroid down
    ;;
*)
    sed -n '2,14p' "$0"
    exit 2
    ;;
esac
