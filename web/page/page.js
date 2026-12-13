// The page: jot's window in a browser. It draws what jot gives it and
// says what is typed and pointed at; jot itself runs on threads of its own
// (thread.js), and what it asks of the machine goes by link.js. No wasm
// runs here, so a busy jot never holds the page.

const box = document.getElementById('window')
const canvas = box.querySelector('canvas')
const note = document.getElementById('note')
const draw = canvas.getContext('2d', { alpha: false, desynchronized: true })
// As tools/web.sh links the wasm: what it starts with, and may grow to.
const PAGES = { initial: 1024, maximum: 32768 }

const say = (text, over = false) => {
  note.textContent = text
  note.className = over ? 'over' : ''
}

// What is said to jot, as web/winit reads it.
const text = new TextEncoder()
let link
const tell = (...parts) => {
  const b = []
  for (const p of parts) {
    if (typeof p === 'string') {
      const t = text.encode(p)
      b.push(...int(t.length), ...t)
    } else if (Array.isArray(p)) b.push(...p)
    else b.push(p)
  }
  link?.postMessage({ page: new Uint8Array(b) })
}
const int = n => [n & 255, (n >> 8) & 255, (n >> 16) & 255, (n >> 24) & 255]
const mods = e => (e.shiftKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.altKey ? 4 : 0) | (e.metaKey ? 8 : 0)

let dots = [0, 0]
function watchSize() {
  let ratio = 0
  const told = (w, h) => {
    w = Math.max(1, Math.round(w))
    h = Math.max(1, Math.round(h))
    if (w === dots[0] && h === dots[1] && ratio === devicePixelRatio) return
    dots = [w, h]
    ratio = devicePixelRatio
    tell(0, int(w), int(h), int(Math.round(ratio * 1000)))
  }
  new ResizeObserver(([e]) => {
    const d = e.devicePixelContentBoxSize?.[0]
    const [w, h] = [e.contentRect.width * devicePixelRatio, e.contentRect.height * devicePixelRatio]
    // The browser's own count of dots, where it is one: to the dot.
    if (d && Math.abs(d.inlineSize - w) < 2 && Math.abs(d.blockSize - h) < 2) told(d.inlineSize, d.blockSize)
    else told(w, h)
  }).observe(box, { box: 'device-pixel-content-box' })
  // Moved to a screen of another scale, or zoomed, the box as large.
  const rescaled = () => {
    const r = box.getBoundingClientRect()
    told(r.width * devicePixelRatio, r.height * devicePixelRatio)
    matchMedia(`(resolution: dppx)`).addEventListener('change', rescaled, { once: true })
  }
  rescaled()
}

let memory
let asked = false
function frame([at, stride, x, y, w, h, last]) {
  // A whole window's: the canvas made its size now, with its pixels, not
  // before them.
  if (x === 0 && y === 0 && w === stride && (canvas.width !== w || canvas.height !== h)) {
    canvas.width = w
    canvas.height = h
    canvas.style.width = `${w / devicePixelRatio}px`
    canvas.style.height = `${h / devicePixelRatio}px`
  }
  if (stride === canvas.width && w > 0 && h > 0) {
    const part = new ImageData(w, h)
    const to = new Uint32Array(part.data.buffer)
    const from = new Uint32Array(memory.buffer, at, stride * (y + h))
    for (let r = 0; r < h; r++) {
      const a = (y + r) * stride + x
      to.set(from.subarray(a, a + w), r * w)
    }
    draw.putImageData(part, x, y)
  }
  if (last && !asked) {
    asked = true
    requestAnimationFrame(() => {
      asked = false
      tell(8)
    })
  }
}

// What jot asks of the page.
async function wanted(m) {
  if (m.title !== undefined) document.title = m.title
  if (m.cursor) box.style.cursor = m.cursor
  if (m.copy !== undefined) navigator.clipboard.writeText(m.copy).catch(e => console.warn('jot: copy', e))
  if (m.paste) {
    try {
      tell(7, 1, [...text.encode(await navigator.clipboard.readText())])
    } catch {
      tell(7, 0)
    }
  }
  if (m.fullscreen) {
    if (document.fullscreenElement) document.exitFullscreen()
    else {
      await document.documentElement.requestFullscreen().catch(() => {})
      // Then the browser's own keys are jot's too: Ctrl W, Ctrl T, Ctrl N.
      navigator.keyboard?.lock?.().catch(() => {})
    }
  }
}

function listen() {
  let layout
  navigator.keyboard?.getLayoutMap?.().then(m => (layout = m)).catch(() => {})
  // Keys left to the browser: its developer tools, and full screen.
  const theirs = e => e.key === 'F12' || e.key === 'F11' || (e.ctrlKey && e.shiftKey && e.code === 'KeyI')
  const key = on => e => {
    if (theirs(e) || e.isComposing) return
    e.preventDefault()
    tell(1, mods(e), on, e.repeat ? 1 : 0, e.code, e.key, layout?.get(e.code) ?? (e.key.length === 1 ? e.key.toLowerCase() : e.key))
  }
  addEventListener('keydown', key(1))
  addEventListener('keyup', key(0))

  const at = e => [...int(Math.floor(e.clientX * devicePixelRatio)), ...int(Math.floor(e.clientY * devicePixelRatio))]
  box.addEventListener('pointermove', e => tell(2, mods(e), at(e)))
  const button = on => e => {
    e.preventDefault()
    if (on) box.setPointerCapture(e.pointerId)
    tell(2, mods(e), at(e))
    tell(3, mods(e), on, e.button)
  }
  box.addEventListener('pointerdown', button(1))
  box.addEventListener('pointerup', button(0))
  box.addEventListener('pointerleave', () => tell(4))
  box.addEventListener('contextmenu', e => e.preventDefault())
  // A wheel's notch is told as one; a touchpad's distance as it adds up.
  let left = 0
  box.addEventListener('wheel', e => {
    e.preventDefault()
    const notch = e.deltaMode === 1 || (Math.abs(e.wheelDeltaY) >= 120 && e.wheelDeltaY % 120 === 0)
    if (notch) return tell(5, mods(e), 1, int(0), int(e.deltaY < 0 ? 100 : -100))
    left += e.deltaY * devicePixelRatio
    const step = 40 * devicePixelRatio
    if (Math.abs(left) < step) return
    const go = Math.trunc(left / step) * step
    left -= go
    tell(5, mods(e), 0, int(0), int(Math.round(-go * 100)))
  }, { passive: false })
  addEventListener('focus', () => tell(6, 1))
  addEventListener('blur', () => tell(6, 0))
}

/** The session's server went, or was swapped for a newer one: back when it is. */
let over = false
async function lost() {
  if (over) return
  over = true
  say('Reconnecting…', true)
  for (;;) {
    await new Promise(r => setTimeout(r, 500))
    if (await fetch('/boot.json').then(r => r.ok, () => false)) return location.reload()
  }
}

async function start() {
  if (!crossOriginIsolated) return say('This browser does not share memory among threads here, which jot needs.')
  say('Starting jot…')
  const [boot, got] = await Promise.all([fetch('/boot.json').then(r => r.json()), fetch('/jot.wasm')])
  if (!got.ok) return say(await got.text())
  const module = await WebAssembly.compileStreaming(got)
  memory = new WebAssembly.Memory({ ...PAGES, shared: true })
  const ids = new Int32Array(new SharedArrayBuffer(4))

  link = new Worker('/link.js')
  link.postMessage({ memory, url: `ws://${location.host}/link` })
  link.onmessage = ({ data }) => data.closed && lost()

  const idle = []
  const run = job => {
    let w = idle.pop()
    if (!w) {
      w = new Worker('/thread.js')
      const { port1, port2 } = new MessageChannel()
      link.postMessage({ port: port2 }, [port2])
      w.postMessage({ module, memory, ids, env: boot.env, port: port1 }, [port1])
      w.onmessage = ({ data }) => {
        if (data.frame) frame(data.frame)
        else if (data.page) wanted(JSON.parse(data.page))
        else if (data.thread) run({ thread: data.thread })
        else if (data.idle) idle.push(w)
        else if (data.ended !== undefined) {
          over = true
          link.terminate()
          say(data.ended === 0 ? 'jot is closed; its terminals run on.\nReload to open it again.' : 'jot stopped. Reload to start it again.\nThe browser’s console says why.', true)
        }
      }
      w.onerror = e => console.error('jot: thread', e.message)
    }
    w.postMessage(job)
  }
  watchSize()
  listen()
  tell(6, document.hasFocus() ? 1 : 0)
  run({ main: true })
  say('')
}

start().catch(e => {
  console.error(e)
  say(`jot did not start: ${e.message}`)
})
