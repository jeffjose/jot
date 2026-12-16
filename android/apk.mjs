#!/usr/bin/env node
// jot's Android app, day to day, for the pnpm scripts in package.json:
//
//   pnpm apk                    build, install, bridge, run: asks which device
//   pnpm apk -s <serial>        on that one (or --serial <serial>)
//   pnpm apk --emu              on the emulator
//   pnpm apk:build | apk:install | apk:bridge | apk:run | apk:logs | apk:shot
//                               one step, the same choice of device
//
// With one device it is that one; with more, a list to pick from (the
// emulator first, phones by their model). JOT_SERIAL picks without asking.

import { spawnSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createInterface } from "node:readline/promises";

const here = dirname(fileURLToPath(import.meta.url));
const sdk = process.env.ANDROID_HOME || join(process.env.HOME, "Android/Sdk");
const adbPath = join(sdk, "platform-tools/adb");
const APP = "dev.jot.android/android.app.NativeActivity";

function fail(msg) {
  console.error(`apk: ${msg}`);
  process.exit(1);
}

function args() {
  const a = process.argv.slice(2);
  const step = a[0] && !a[0].startsWith("-") ? a.shift() : "all";
  let serial = process.env.JOT_SERIAL || null;
  for (let i = 0; i < a.length; i++) {
    if (a[i] === "-s" || a[i] === "--serial") serial = a[++i];
    else if (a[i].startsWith("--serial=")) serial = a[i].slice(9);
    else if (a[i] === "--emu" || a[i] === "-e") serial = "emulator";
    else if (a[i] === "--") continue;
    else fail(`unknown option ${a[i]} (-s SERIAL, --emu)`);
  }
  return { step, serial };
}

/** What adb sees: serial, and a name to show. */
function devices() {
  const out = spawnSync(adbPath, ["devices", "-l"], { encoding: "utf8" });
  if (out.error) fail(`adb not found at ${adbPath}`);
  return out.stdout
    .split("\n")
    .slice(1)
    .map((l) => l.trim())
    .filter((l) => /\sdevice\b/.test(l))
    .map((l) => {
      const serial = l.split(/\s+/)[0];
      const model = (l.match(/model:(\S+)/) || [])[1] || "";
      const emu = serial.startsWith("emulator-");
      return { serial, emu, name: emu ? "Emulator" : model.replace(/_/g, " ") || serial };
    })
    .sort((a, b) => b.emu - a.emu);
}

async function pick(want) {
  const list = devices();
  if (want === "emulator") {
    const e = list.find((d) => d.emu);
    if (!e) fail("no emulator running (pnpm emu, or pnpm emu:gui)");
    return e;
  }
  if (want) {
    const d = list.find((d) => d.serial === want);
    if (!d) fail(`${want} is not connected (adb devices -l)`);
    return d;
  }
  if (list.length === 0) fail("no device: start the emulator (pnpm emu) or plug in a phone with USB debugging on");
  if (list.length === 1) return list[0];
  if (!process.stdin.isTTY) fail(`which device? -s SERIAL or --emu (${list.map((d) => d.serial).join(", ")})`);
  list.forEach((d, i) => console.log(`  ${i + 1}  ${d.name.padEnd(20)} ${d.serial}`));
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = (await rl.question(`Which device? [1] `)).trim();
  rl.close();
  const n = answer === "" ? 1 : Number(answer);
  if (!Number.isInteger(n) || n < 1 || n > list.length) fail(`no device ${answer}`);
  return list[n - 1];
}


/** The machines the device can reach: this one, then those in jot's
 * config ([[machine]] host = ...), each with its port on the device. */
function machines() {
  const os = spawnSync("hostname", [], { encoding: "utf8" }).stdout.trim();
  const jot = spawnSync("sh", ["-c", "command -v jot"], { encoding: "utf8" }).stdout.trim();
  if (!jot) fail("jot is not on the PATH (its `jot bridge` is what the device reaches)");
  const conf = join(process.env.XDG_CONFIG_HOME || join(process.env.HOME, ".config"), "jot/config.toml");
  let hosts = [];
  // Each machine's look as the desktop draws it: its color and icon from
  // its [[machine]] block (none: the phone picks as the desktop does).
  const looks = {};
  try {
    const text = readFileSync(conf, "utf8");
    for (const block of text.split(/^\[\[machine\]\]\s*$/m).slice(1)) {
      const m = block.match(/^\s*host\s*=\s*"([^"]+)"/m);
      if (!m) continue;
      hosts.push(m[1]);
      const color = block.match(/^\s*color\s*=\s*"([^"]*)"/m);
      const icon = block.match(/^\s*icon\s*=\s*"([^"]*)"/m);
      looks[m[1]] = { color: color ? color[1] : "", icon: icon ? icon[1] : "" };
    }
  } catch {}
  return [{ name: os, local: true, jot }, ...hosts.filter((h) => h !== os).map((h) => ({ name: h, local: false }))].map((m, i) => ({ ...m, port: 5690 + i, ...(looks[m.name] || { color: "", icon: "" }) }));
}
function run(cmd, argv, opts = {}) {
  const r = spawnSync(cmd, argv, { stdio: "inherit", ...opts });
  if (r.status !== 0) process.exit(r.status ?? 1);
}

function adb(d, ...argv) {
  return run(adbPath, ["-s", d.serial, ...argv]);
}

const steps = {
  build(d) {
    const abi = process.env.JOT_ABI || spawnSync(adbPath, ["-s", d.serial, "shell", "getprop", "ro.product.cpu.abi"], { encoding: "utf8" }).stdout.trim() || "x86_64";
    run(join(here, "build-apk.sh"), [abi]);
  },
  install(d) {
    const apk = join(here, "target/apk/jot.apk");
    const r = spawnSync(adbPath, ["-s", d.serial, "install", "-r", apk], { encoding: "utf8" });
    process.stdout.write(r.stdout || "");
    // Signed with another key (a build from elsewhere): Android takes no
    // update over it, so it goes first (its settings with it).
    if (/INSTALL_FAILED_UPDATE_INCOMPATIBLE|signatures do not match/.test((r.stdout || "") + (r.stderr || ""))) {
      console.log("apk: the installed jot was signed with another key; uninstalling it first (its settings go with it)");
      adb(d, "uninstall", "dev.jot.android");
      adb(d, "install", apk);
    } else if (r.status !== 0) {
      process.stderr.write(r.stderr || "");
      process.exit(r.status ?? 1);
    }
  },
  // Each machine's `jot bridge` behind a socket only you can open, given to
  // the device at a port of its own: this machine's at 5690, the others'
  // (its jot config's [[machine]]s, reached by ssh, only when the device
  // connects) after it.
  bridge(d) {
    const uid = process.getuid();
    const ms = machines();
    for (const m of ms) {
      const sock = `/run/user/${uid}/jot-bridge-${m.name}.sock`;
      if (spawnSync("pgrep", ["-f", `UNIX-LISTEN:${sock}`]).status !== 0) {
        rmSync(sock, { force: true });
        const script = join(here, "target", `bridge-${m.name}.sh`);
        mkdirSync(dirname(script), { recursive: true });
        writeFileSync(script, m.local ? `#!/bin/sh\nexec ${m.jot} bridge\n` : `#!/bin/sh\nexec ssh -T -o BatchMode=yes -o ConnectTimeout=10 ${m.name} 'exec env PATH="$HOME/.local/bin:$HOME/.local/share/mise/shims:$HOME/.cargo/bin:$PATH" jot bridge'\n`, { mode: 0o755 });
        spawn("socat", [`UNIX-LISTEN:${sock},mode=600,fork`, `EXEC:${script}`], { detached: true, stdio: "ignore" }).unref();
      }
      adb(d, "reverse", `tcp:${m.port}`, `localfilesystem:${sock}`);
    }
    spawnSync("sleep", ["0.3"]);
    console.log(`bridge: ${d.name} -> ${ms.map((m) => `${m.name} (${m.port})`).join(", ")}`);
  },
  run(d) {
    // name=port:color:icon, the first this computer.
    const list = machines().map((m) => `${m.name}=${m.port}:${m.color}:${m.icon}`).join(",");
    adb(d, "shell", "am", "start", "-S", "-n", APP, "--es", "jot.machines", list);
  },
  logs(d) {
    adb(d, "logcat", "-s", "jot");
  },
  shot(d) {
    const file = join(here, "target/shot.png");
    mkdirSync(dirname(file), { recursive: true });
    const r = spawnSync(adbPath, ["-s", d.serial, "exec-out", "screencap", "-p"], { maxBuffer: 64 << 20 });
    writeFileSync(file, r.stdout);
    console.log(file);
  },
};

const { step, serial } = args();
const order = step === "all" ? ["build", "install", "bridge", "run"] : [step];
for (const s of order) if (!steps[s]) fail(`no step ${s} (${Object.keys(steps).join(", ")})`);
const d = await pick(serial);
console.log(`apk: ${d.name} (${d.serial})`);
for (const s of order) steps[s](d);
if (order.includes("build") && !existsSync(join(here, "target/apk/jot.apk"))) fail("no APK made");
