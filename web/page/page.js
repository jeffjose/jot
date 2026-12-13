// The page: jot's window in a browser. It draws what jot gives it and
// says what is typed and pointed at; jot itself runs on threads of its own
// (thread.js), and what it asks of the machine goes by link.js. No wasm
// runs here, so a busy jot never holds the page. A pane popped out has a
// window of its own, with a canvas and nothing else: this page draws in it
// and listens to it as to its own.

const note = document.getElementById('note')
// As build.rs links the wasm: what it starts with, and may grow to.
const PAGES = { initial: 1024, maximum: 32768 }

const say = (text, over = false) => {
  note.textContent = text
  note.className = over ? 'over' : ''
}

// What is said to jot, as web/winit reads it: what it is, which window's,
// and the rest.
const text = new TextEncoder()
let link, memory, layout
const int = n => [n & 255, (n >> 8) & 255, (n >> 16) & 255, (n >> 24) & 255]
const send = b => link?.postMessage({ page: new Uint8Array(b) })
const tell = (what, id, ...parts) => {
  const b = [what, ...int(id)]
  for (const p of parts) {
    if (typeof p === 'string') {
      const t = text.encode(p)
      b.push(...int(t.length), ...t)
    } else if (Array.isArray(p)) b.push(...p)
    else b.push(p)
  }
  send(b)
}
/** The answer to what jot asked and waits for. */
const answer = (ok, t = '') => {
  const bytes = text.encode(t)
  const b = new Uint8Array(2 + bytes.length)
  b.set([7, ok ? 1 : 0])
  b.set(bytes, 2)
  link.postMessage({ page: b })
}
const mods = e => (e.shiftKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.altKey ? 4 : 0) | (e.metaKey ? 8 : 0)

const views = new Map()
/** The window last in front: the browser gives its clipboard to that one. */
let front = window

/** One window: `box`, filling `win`, with the canvas in it. */
function view(id, win, box) {
  const canvas = box.querySelector('canvas')
  const draw = canvas.getContext('2d', { alpha: false, desynchronized: true })
  const ratio = () => win.devicePixelRatio

  // Its size, in the screen's dots.
  let dots = [0, 0, 0]
  const told = (w, h) => {
    const now = [Math.max(1, Math.round(w)), Math.max(1, Math.round(h)), Math.round(ratio() * 1000)]
    if (now.every((n, i) => n === dots[i])) return
    dots = now
    tell(0, id, ...now.map(int))
  }
  new win.ResizeObserver(([e]) => {
    const d = e.devicePixelContentBoxSize?.[0]
    const [w, h] = [e.contentRect.width * ratio(), e.contentRect.height * ratio()]
    // The browser's own count of dots, where it is one: to the dot.
    if (d && Math.abs(d.inlineSize - w) < 2 && Math.abs(d.blockSize - h) < 2) told(d.inlineSize, d.blockSize)
    else told(w, h)
  }).observe(box, { box: 'device-pixel-content-box' })
  // Moved to a screen of another scale, or zoomed, the box as large.
  const rescaled = () => {
    const r = box.getBoundingClientRect()
    told(r.width * ratio(), r.height * ratio())
    win.matchMedia(`(resolution: ${ratio()}dppx)`).addEventListener('change', rescaled, { once: true })
  }
  rescaled()

  let asked = false
  const frame = ([at, stride, height, x, y, w, h, last]) => {
    // The canvas is made its size now, with its pixels, not before them.
    if (canvas.width !== stride || canvas.height !== height) {
      canvas.width = stride
      canvas.height = height
      canvas.style.width = `${stride / ratio()}px`
      canvas.style.height = `${height / ratio()}px`
    }
    if (w > 0 && h > 0) {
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
      win.requestAnimationFrame(() => {
        asked = false
        tell(8, id)
      })
    }
  }

  // Keys left to the browser: its developer tools, and full screen.
  const theirs = e => e.key === 'F12' || e.key === 'F11' || (e.ctrlKey && e.shiftKey && e.code === 'KeyI')
  const key = on => e => {
    if (theirs(e) || e.isComposing) return
    e.preventDefault()
    tell(1, id, mods(e), on, e.repeat ? 1 : 0, e.code, e.key, layout?.get(e.code) ?? (e.key.length === 1 ? e.key.toLowerCase() : e.key))
  }
  win.addEventListener('keydown', key(1))
  win.addEventListener('keyup', key(0))

  const at = e => [...int(Math.floor(e.clientX * ratio())), ...int(Math.floor(e.clientY * ratio()))]
  box.addEventListener('pointermove', e => tell(2, id, mods(e), at(e)))
  const button = on => e => {
    e.preventDefault()
    if (on) box.setPointerCapture(e.pointerId)
    tell(2, id, mods(e), at(e))
    tell(3, id, mods(e), on, e.button)
  }
  box.addEventListener('pointerdown', button(1))
  box.addEventListener('pointerup', button(0))
  box.addEventListener('pointerleave', () => tell(4, id))
  box.addEventListener('contextmenu', e => e.preventDefault())
  // A wheel's notch is told as one; a touchpad's distance as it adds up.
  let left = 0
  box.addEventListener('wheel', e => {
    e.preventDefault()
    const notch = e.deltaMode === 1 || (Math.abs(e.wheelDeltaY) >= 120 && e.wheelDeltaY % 120 === 0)
    if (notch) return tell(5, id, mods(e), 1, int(0), int(e.deltaY < 0 ? 100 : -100))
    left += e.deltaY * ratio()
    const step = 40 * ratio()
    if (Math.abs(left) < step) return
    const go = Math.trunc(left / step) * step
    left -= go
    tell(5, id, mods(e), 0, int(0), int(Math.round(-go * 100)))
  }, { passive: false })
  const focus = on => {
    if (on) front = win
    tell(6, id, on ? 1 : 0)
  }
  win.addEventListener('focus', () => focus(true))
  win.addEventListener('blur', () => focus(false))
  if (win.document.hasFocus()) focus(true)
  views.set(id, { win, box, frame })
}

/** A window for a pane popped out; false when the browser opens none. */
function open({ open: id, title, w, h }) {
  const win = window.open('', '', `popup,width=${w},height=${h}`)
  if (!win) return false
  const d = win.document
  d.title = title
  d.body.style.cssText = 'margin:0;height:100vh;overflow:hidden;background:#181818'
  const box = d.createElement('div')
  box.style.cssText = 'position:fixed;inset:0'
  const canvas = d.createElement('canvas')
  canvas.style.display = 'block'
  box.append(canvas)
  d.body.append(box)
  view(id, win, box)
  // Closed by hand: its pane goes back in the layout.
  win.addEventListener('pagehide', () => {
    views.delete(id)
    if (front === win) front = window
    tell(9, id)
  })
  return true
}
// They are this page's: gone with it.
addEventListener('pagehide', () => views.forEach((v, id) => id !== 1 && v.win.close()))

// What jot asks of the page.
async function wanted(m) {
  const v = views.get(m.window)
  if (m.open) answer(open(m))
  if (m.close && m.window !== 1 && v) v.win.close()
  if (m.title !== undefined && v) v.win.document.title = m.title
  if (m.cursor && v) v.box.style.cursor = m.cursor
  if (m.copy !== undefined) front.navigator.clipboard.writeText(m.copy).catch(e => console.warn('jot: copy', e))
  if (m.paste) front.navigator.clipboard.readText().then(t => answer(true, t), () => answer(false))
  if (m.tab) window.open(m.tab, '_blank', 'noopener')
  if (m.reload) lost()
  // Off, or at another port, in Settings: this one is on its way out.
  if (m.moved === 0) {
    over = true
    say('jot in the browser is off.\nSettings › Machines, in jot on the machine, turns it on again.', true)
  } else if (m.moved) {
    over = true
    say(`Going to port ${m.moved}…`, true)
    setTimeout(() => location.assign(`http://${location.hostname}:${m.moved}/`), 2500)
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
  // Opened to show one terminal (Open in new window).
  const show = new URLSearchParams(location.search).get('show')
  const args = /^\d+$/.test(show ?? '') ? ['jot', '--show', show] : ['jot']
  const ids = new Int32Array(new SharedArrayBuffer(4))

  link = new Worker('/link.js')
  const lag = Number(new URLSearchParams(location.search).get('lag')) || 0
  link.postMessage({ memory, lag, url: `ws://${location.host}/link` })
  link.onmessage = ({ data }) => data.closed && lost()

  const idle = []
  const run = job => {
    let w = idle.pop()
    if (!w) {
      w = new Worker('/thread.js')
      const { port1, port2 } = new MessageChannel()
      link.postMessage({ port: port2 }, [port2])
      w.postMessage({ module, memory, ids, args, env: boot.env, port: port1 }, [port1])
      w.onmessage = ({ data }) => {
        if (data.frame) views.get(data.window)?.frame(data.frame)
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
  navigator.keyboard?.getLayoutMap?.().then(m => (layout = m)).catch(() => {})
  view(1, window, document.getElementById('window'))
  run({ main: true })
  say('')
}

start().catch(e => {
  console.error(e)
  say(`jot did not start: ${e.message}`)
})
