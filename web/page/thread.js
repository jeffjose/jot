// One of jot's threads: the wasm, on the memory all of them share, and
// what it calls out for. The calls for files go back into jot, to
// web/std/src/wasi.rs, which asks the session's machine; the clock, the
// environment and waiting are answered here.

let module, memory, ids, args, env, port, jot
let view = new DataView(new ArrayBuffer(0))
let words = new Int32Array(0)
const utf8 = new TextEncoder()
const words8 = new TextDecoder()
const nap = new Int32Array(new SharedArrayBuffer(4))

// Views of the memory, made again when it has grown.
const v = () => (view.byteLength === memory.buffer.byteLength ? view : (view = new DataView(memory.buffer)))
const w = () => (words.byteLength === memory.buffer.byteLength ? words : (words = new Int32Array(memory.buffer)))
const copy = (at, n) => new Uint8Array(memory.buffer, at, n).slice()
const now = () => performance.timeOrigin + performance.now()

const list = all => [
  (heads, at) => {
    for (const s of all()) {
      v().setUint32(heads, at, true)
      heads += 4
      new Uint8Array(memory.buffer).set(utf8.encode(s + '\0'), at)
      at += utf8.encode(s).length + 1
    }
    return 0
  },
  (count, size) => {
    v().setUint32(count, all().length, true)
    v().setUint32(size, all().reduce((n, s) => n + utf8.encode(s).length + 1, 0), true)
    return 0
  },
]
const [environ_get, environ_sizes_get] = list(() => env)
const [args_get, args_sizes_get] = list(() => args)

class Ended extends Error {}
const lines = {}

const wasi = {
  environ_get, environ_sizes_get, args_get, args_sizes_get,
  clock_time_get(_, __, out) {
    v().setBigUint64(out, BigInt(Math.round(now() * 1e6)), true)
    return 0
  },
  clock_res_get(_, out) {
    v().setBigUint64(out, 5000n, true)
    return 0
  },
  random_get(at, n) {
    for (let i = 0; i < n; i += 65536) {
      const b = crypto.getRandomValues(new Uint8Array(Math.min(65536, n - i)))
      new Uint8Array(memory.buffer).set(b, at + i)
    }
    return 0
  },
  // "/", handed over open, as 3.
  fd_prestat_get(fd, out) {
    if (fd !== 3) return 8
    v().setUint32(out, 0, true)
    v().setUint32(out + 4, 1, true)
    return 0
  },
  fd_prestat_dir_name(fd, at) {
    if (fd !== 3) return 8
    v().setUint8(at, 47)
    return 0
  },
  sched_yield: () => 0,
  proc_exit(code) {
    postMessage({ ended: code })
    throw new Ended()
  },
  // Sleeping is all it is for here.
  poll_oneoff(subs, events, n, out) {
    let least = Infinity
    let first = 0
    for (let i = 0; i < n; i++) {
      const s = subs + i * 48
      if (v().getUint8(s + 8) !== 0) continue
      let ms = Number(v().getBigUint64(s + 24, true)) / 1e6
      if (v().getUint16(s + 40, true) & 1) ms -= now()
      if (ms < least) [least, first] = [ms, s]
    }
    if (least === Infinity) return 28
    if (least > 0) Atomics.wait(nap, 0, 0, least)
    v().setBigUint64(events, v().getBigUint64(first, true), true)
    v().setUint16(events + 8, 0, true)
    v().setUint8(events + 10, 0)
    v().setUint32(out, 1, true)
    return 0
  },
  fd_write(fd, vecs, n, out) {
    if (fd > 2) return jot.jot_fd_write(fd, vecs, n, out)
    let sum = 0
    for (let i = 0; i < n; i++) {
      const size = v().getUint32(vecs + i * 8 + 4, true)
      lines[fd] = (lines[fd] ?? '') + words8.decode(copy(v().getUint32(vecs + i * 8, true), size))
      sum += size
    }
    const whole = lines[fd].split('\n')
    lines[fd] = whole.pop()
    for (const l of whole) console[fd === 2 ? 'warn' : 'log'](l)
    v().setUint32(out, sum, true)
    return 0
  },
  fd_fdstat_get(fd, out) {
    if (fd > 2) return jot.jot_fd_fdstat_get(fd, out)
    new Uint8Array(memory.buffer).fill(0, out, out + 24)
    v().setUint8(out, 2)
    v().setBigUint64(out + 8, 64n, true)
    return 0
  },
  fd_close: fd => (fd > 3 ? jot.jot_fd_close(fd) : 0),
}

const host = {
  host_send: (at, n) => {
    const b = copy(at, n).buffer
    port.postMessage(b, [b])
  },
  host_ring: (at, cap) => port.postMessage({ ring: [at, cap] }),
  host_wait: (at, is) => void Atomics.wait(w(), at >> 2, is),
  host_notify: at => void Atomics.notify(w(), at >> 2),
  host_page: (at, n) => postMessage({ page: words8.decode(copy(at, n)) }),
  host_frame: (id, at, ...rest) => postMessage({ window: id, frame: [at >>> 0, ...rest] }),
  host_zone: s => -new Date(s * 1000).getTimezoneOffset() * 60,
}

const imports = () => {
  const all = { env: { memory }, jot: host, wasi_snapshot_preview1: {}, wasi: { 'thread-spawn': arg => {
    const id = Atomics.add(ids, 0, 1) + 1
    postMessage({ thread: [id, arg] })
    return id
  } } }
  // The rest of wasi's are jot's own, by their names.
  for (const { module: m, name } of WebAssembly.Module.imports(module)) {
    if (m === 'wasi_snapshot_preview1') all[m][name] = wasi[name] ?? ((...a) => (jot[`jot_${name}`] ? jot[`jot_${name}`](...a) : (console.warn(`jot: no ${name}`), 52)))
  }
  return all
}

onmessage = ({ data }) => {
  if (data.module) {
    ;({ module, memory, ids, args, env, port } = data)
    return
  }
  try {
    // Anew for each thread: what is a thread's own is the instance's.
    jot = new WebAssembly.Instance(module, imports()).exports
    if (data.main) {
      jot._start()
      postMessage({ ended: 0 })
    } else {
      jot.wasi_thread_start(...data.thread)
      postMessage({ idle: true })
    }
  } catch (e) {
    if (e instanceof Ended) return
    console.error(e)
    postMessage({ ended: 1 })
  }
}
