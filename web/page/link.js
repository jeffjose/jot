// The link: the one WebSocket to the session's machine. Every thread's
// messages go out by it; what comes, and what the page says, goes in a
// ring in jot's memory, which a thread there reads (web/std/src/link.rs).

let memory, ring, socket
const out = []
// ?lag=80 on the page's address: as over a link that slow, each way.
let lag = 0
const later = f => (lag ? setTimeout(f, lag) : f())
const early = []

function put(id, kind, body) {
  if (!ring) return early.push([id, kind, body])
  const head = new Uint8Array(id === null ? 4 : 9)
  const v = new DataView(head.buffer)
  v.setUint32(0, body.length + (id === null ? 0 : 5), true)
  if (id !== null) {
    v.setUint32(4, id, true)
    head[8] = kind
  }
  write(head)
  write(body)
}

function write(b) {
  const { words, bytes, cap } = ring
  for (let i = 0; i < b.length; ) {
    const head = Atomics.load(words, 0)
    const tail = Atomics.load(words, 16)
    const room = cap - ((head - tail) >>> 0)
    if (room === 0) {
      Atomics.wait(words, 16, tail)
      continue
    }
    const at = (head >>> 0) % cap
    const n = Math.min(room, b.length - i, cap - at)
    bytes.set(b.subarray(i, i + n), at)
    i += n
    Atomics.store(words, 0, (head + n) | 0)
    Atomics.notify(words, 0)
  }
}

function heard({ data }) {
  if (data.ring) {
    const [at, cap] = data.ring
    ring = { cap, words: new Int32Array(memory.buffer, at, 32), bytes: new Uint8Array(memory.buffer, at + 128, cap) }
    for (const e of early.splice(0)) put(...e)
  } else if (socket.readyState === 1) later(() => socket.send(data))
  else if (socket.readyState === 0) out.push(data)
}

onmessage = ({ data }) => {
  if (data.page) put(0, 4, data.page)
  else if (data.port) data.port.onmessage = heard
  else {
    memory = data.memory
    lag = data.lag
    socket = new WebSocket(data.url)
    socket.binaryType = 'arraybuffer'
    socket.onopen = () => out.splice(0).forEach(m => socket.send(m))
    socket.onmessage = e => later(() => put(null, 0, new Uint8Array(e.data)))
    socket.onclose = () => postMessage({ closed: true })
  }
}
