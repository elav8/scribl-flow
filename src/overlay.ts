import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { context, Crop, Paper } from './ink'
import { element, swatches, type Gesture, type Rect, type Start } from './model'
import './overlay.css'

const icon = (path: string) =>
  `<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor"
  stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${path}"/></svg>`

type Sheet = Start & {
  done: boolean
  loaded: boolean
  failed: boolean
  frame: Promise<void>
  crop: Crop
}

function png(canvas: HTMLCanvasElement) {
  return new Promise<Blob>((resolve, reject) => {
    canvas.toBlob(result => result ? resolve(result) : reject(Error('Image too large')), 'image/png')
  })
}

export async function overlay(root: HTMLElement) {
  root.innerHTML = `
    <canvas id="screen" aria-hidden="true"></canvas>
    <canvas id="ink" aria-label="Draw on the screen. B changes the canvas. Escape cancels."></canvas>
    <div id="guide" hidden><i></i><i></i><i></i><i></i></div>
    <div id="point" hidden></div>
    <section class="tools" aria-label="Drawing tools" hidden>
      <button id="grip" aria-label="Move toolbar" title="Move toolbar">
        ${icon('M9 6h.01M15 6h.01M9 12h.01M15 12h.01M9 18h.01M15 18h.01')}
      </button>
      <div class="modes">
        <button id="use-screen" aria-pressed="true" title="Draw over the screen (B)">Screen</button>
        <button id="use-blank" aria-pressed="false" title="Draw on white (B)">Blank</button>
      </div>
      <button id="pen" aria-expanded="false" title="Color and size" aria-label="Color and size"><span></span></button>
      <button id="undo" aria-label="Undo" title="Undo last stroke">${icon('M9 5 4 10l5 5M5 10h10a5 5 0 0 1 0 10h-4')}</button>
      <button id="erase" aria-label="Clear" title="Clear all strokes">${icon('M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7M14 10v7')}</button>
      <span class="divider"></span>
      <button id="discard" aria-label="Cancel" title="Cancel (Esc)">${icon('m6 6 12 12M6 18 18 6')}</button>
      <button id="copy" title="Finish and copy">Copy</button>
      <div class="palette" hidden>
        <div class="swatches" role="radiogroup" aria-label="Color">${swatches('marker')}</div>
        <label class="switch-line">Size
          <input type="range" min="1" max="16" step="1" aria-label="Marker size">
          <span class="tip" aria-hidden="true"></span><output></output>
        </label>
      </div>
    </section>
    <div class="notice" role="status" hidden><span></span><button id="grant" hidden>Allow screen access</button></div>`

  const screen = element<HTMLCanvasElement>('#screen')
  const ink = element<HTMLCanvasElement>('#ink')
  const guide = element('#guide')
  const point = element('#point')
  const tools = element('.tools')
  const notice = element('.notice')
  const grant = element('#grant')
  const palette = element('.palette')
  const pen = element('#pen')
  const undo = element<HTMLButtonElement>('#undo')
  const clear = element<HTMLButtonElement>('#erase')
  const copy = element<HTMLButtonElement>('#copy')
  const useScreen = element<HTMLButtonElement>('#use-screen')
  const useBlank = element<HTMLButtonElement>('#use-blank')
  const size = element<HTMLInputElement>('input[type=range]')
  const colors = [...root.querySelectorAll<HTMLInputElement>('[name=marker]')]
  let sheet: Sheet | undefined
  const paper = new Paper(ink, () => sheet!.prefs, updateGuide, () => showPen(false))
  paper.enabled = false

  function updateGuide() {
    const bounds = sheet?.crop?.bounds(paper.strokes, sheet.blank)
    guide.hidden = !bounds
    undo.disabled = clear.disabled = copy.disabled = !bounds || !!sheet?.done
    if (!bounds) return
    const [x, y, r, b] = bounds
    const [sx, sy] = paper.scale
    Object.assign(guide.style, {
      left: x / sx + 'px', top: y / sy + 'px', width: (r - x) / sx + 'px', height: (b - y) / sy + 'px',
    })
  }

  function message(text: string, allow = false) {
    notice.hidden = !text
    element('span', notice).textContent = text
    grant.hidden = !allow
  }

  function showPen(show: boolean) {
    palette.hidden = !show
    pen.setAttribute('aria-expanded', String(show))
    palette.classList.toggle('above', tools.getBoundingClientRect().top > innerHeight / 2)
  }

  function setPen() {
    if (!sheet) return
    const { prefs } = sheet
    root.style.setProperty('--ink', prefs.color)
    root.style.setProperty('--weight', prefs.size + 'px')
    size.value = String(prefs.size)
    element<HTMLOutputElement>('output').value = prefs.size + ' px'
    for (const input of colors) input.checked = input.value === prefs.color
  }

  function choose(blank: boolean) {
    if (!sheet) return
    sheet.blank = blank || sheet.failed
    root.classList.toggle('blank', sheet.blank)
    screen.hidden = sheet.blank || !sheet.loaded
    useScreen.disabled = sheet.failed
    useScreen.setAttribute('aria-pressed', String(!sheet.blank))
    useBlank.setAttribute('aria-pressed', String(sheet.blank))
    updateGuide()
  }

  function reset() {
    sheet = undefined
    paper.enabled = false
    paper.clear()
    ink.width = ink.height = screen.width = screen.height = 0
    tools.hidden = guide.hidden = notice.hidden = point.hidden = true
    root.classList.remove('blank')
    showPen(false)
  }

  async function capture(s: Sheet) {
    try {
      const buffer = await invoke<ArrayBuffer>('snapshot', { id: s.id })
      if (s !== sheet) return
      // A frame is exactly RGBA followed by 0–32 little-endian rectangles.
      const bytes = s.width * s.height * 4
      const extra = buffer.byteLength - bytes
      if (extra < 0 || extra > 512 || extra % 16) throw Error('size')
      const data = new DataView(buffer, bytes)
      const u32 = (i: number) => data.getUint32(i, true)
      const objects: Rect[] = []
      for (let i = 0; i < extra; i += 16) {
        const l = u32(i), t = u32(i + 4), r = u32(i + 8), b = u32(i + 12)
        // A malformed suggestion must never expand what the user copies.
        if (l < r && t < b && r <= s.width && b <= s.height) objects.push([l, t, r, b])
      }
      s.crop = new Crop(s.width, s.height, paper.scale, objects)
      screen.width = s.width
      screen.height = s.height
      context(screen).putImageData(new ImageData(new Uint8ClampedArray(buffer, 0, bytes), s.width, s.height), 0, 0)
      s.loaded = true
    } catch (error) {
      if (s !== sheet) return
      s.failed = true
      const denied = s.mac && String(error) === 'denied'
      const warning = denied ? 'Drawing on blank.' : 'Screen unavailable. Drawing on blank.'
      message(s.done && !s.blank ? 'Screen unavailable. Copy again to keep your ink on white.' : warning, denied)
    }
    choose(s.blank)
  }

  function start(event: Start) {
    reset()
    const { width, height, scale } = event
    const s: Sheet = { ...event, done: false, loaded: false, failed: false,
      frame: Promise.resolve(), crop: new Crop(width, height, [scale, scale], []) }
    tools.style.left = tools.style.top = ''
    root.style.width = width / scale + 'px'
    root.style.height = height / scale + 'px'
    paper.mac = s.mac
    paper.resize(width, height)
    s.crop = new Crop(width, height, paper.scale, [])
    sheet = s
    paper.arm()
    tools.hidden = false
    setPen()
    choose(s.blank)
    void invoke('present', { id: s.id }).catch(() => { if (s === sheet) cancel() })
    s.frame = capture(s)
  }

  function cancel() {
    if (!sheet) return
    const { id } = sheet
    reset()
    void invoke('cancel_session', { id })
  }

  async function resumeDrawing(s: Sheet, error?: string) {
    // Retire this export's native timeout before enabling another attempt.
    try { await invoke('retry_export', { id: s.id }) }
    catch { if (s === sheet) cancel(); return }
    if (s !== sheet) return
    if (error) message(error)
    s.done = false
    paper.enabled = true
    tools.hidden = false
    updateGuide()
  }

  async function finish(s: Sheet) {
    if (s.done) return
    s.done = true
    paper.enabled = false
    paper.seal()
    if (!paper.strokes.length) return cancel()
    if (!s.blank && !s.loaded && !s.failed) {
      await s.frame
      if (s !== sheet) return
      // Copy was requested on Screen. If capture failed while we waited,
      // let the user inspect the fallback and choose whether to copy it.
      if (s.failed) return resumeDrawing(s)
      // A slow capture may have just grown the guide. Let it reach the display.
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))
    }
    if (s !== sheet) return
    const bounds = s.crop.bounds(paper.strokes, s.blank)
    if (!bounds) return cancel()
    const [x, y, r, b] = bounds
    const out = document.createElement('canvas')
    out.width = r - x
    out.height = b - y
    try {
      const ctx = context(out)
      if (s.blank) {
        ctx.fillStyle = '#ffffff'
        ctx.fillRect(0, 0, out.width, out.height)
      } else {
        ctx.drawImage(screen, -x, -y)
      }
      ctx.drawImage(ink, -x, -y)
      const data = new Uint8Array(await (await png(out)).arrayBuffer())
      if (s !== sheet) return
      await invoke('complete', data, { headers: { 'x-scribl-session': String(s.id) } })
      if (s === sheet) reset()
    } catch {
      if (s !== sheet) return
      await resumeDrawing(s, 'Could not copy. Try again or press Esc to cancel.')
    } finally { out.width = out.height = 0 }
  }

  function gesture(event: Gesture) {
    if (event.action === 'start') return start(event)
    if (!sheet || event.id !== sheet.id) return
    switch (event.action) {
      case 'finish': void finish(sheet); break
      case 'cancel': reset(); break
    }
  }

  function savePen() {
    if (!sheet || sheet.done) return
    const { color, size } = sheet.prefs
    void invoke('configure', { patch: { color, size } }).catch(() => message('Using this marker for this sketch only.'))
  }

  for (const input of colors) input.onchange = () => {
    if (!sheet || sheet.done) return
    sheet.prefs.color = input.value
    setPen()
    savePen()
  }
  size.oninput = () => {
    if (!sheet || sheet.done) return
    sheet.prefs.size = size.valueAsNumber
    setPen()
  }
  size.onchange = savePen
  pen.onclick = () => showPen(Boolean(palette.hidden))
  useScreen.onclick = () => { if (!sheet?.done) choose(false) }
  useBlank.onclick = () => { if (!sheet?.done) choose(true) }
  undo.onclick = () => { if (!sheet?.done) paper.undo() }
  clear.onclick = () => { if (!sheet?.done) paper.clear() }
  copy.onclick = () => {
    if (sheet && !sheet.done) void invoke('request_finish', { id: sheet.id })
  }
  element('#discard').onclick = cancel
  grant.onclick = () => {
    cancel()
    void invoke('request_capture_access')
  }
  document.addEventListener('contextmenu', e => e.preventDefault())
  document.addEventListener('keydown', e => {
    if (!sheet || e.repeat) return
    if (e.key === 'Escape') { e.preventDefault(); cancel(); return }
    if (sheet.done || e.isComposing || e.key === 'Dead' || e.key === 'Process') return
    // Prefer the typed character on Latin layouts, including remapped keys.
    // Use physical keys for non-Latin letters, combining marks and control codes.
    const printable = e.key.length === 1 && e.key.charCodeAt(0) >= 32
    const nonLatin = /^[\p{Letter}\p{Mark}]$/u.test(e.key) && !/\p{Script=Latin}/u.test(e.key)
    const code = printable && !nonLatin ? 'Key' + e.key.toUpperCase() : e.code
    if (code === 'KeyB' && !e.altKey && !e.metaKey) {
      e.preventDefault()
      choose(!sheet.blank)
    }
    const undoModifier = sheet.mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey
    if (code === 'KeyZ' && undoModifier && !e.shiftKey && !e.altKey) {
      e.preventDefault()
      paper.undo()
    }
  })

  ink.onpointermove = e => {
    point.hidden = !sheet || sheet.done
    point.style.transform = `translate3d(${e.clientX}px, ${e.clientY}px, 0) translate(-50%, -50%)`
  }
  ink.onpointerleave = () => { point.hidden = true }
  const grip = element('#grip')
  let offset: [number, number] | undefined
  grip.onpointerdown = e => {
    grip.setPointerCapture(e.pointerId)
    showPen(false)
    offset = [e.clientX - tools.offsetLeft, e.clientY - tools.offsetTop]
  }
  grip.onpointermove = e => {
    if (!offset) return
    tools.style.left = Math.max(4, Math.min(innerWidth - tools.offsetWidth - 4, e.clientX - offset[0])) + 'px'
    tools.style.top = Math.max(4, Math.min(innerHeight - tools.offsetHeight - 4, e.clientY - offset[1])) + 'px'
  }
  grip.onlostpointercapture = () => { offset = undefined }
  await listen<Gesture>('gesture', ({ payload }) => gesture(payload))
  await invoke('overlay_ready')
}
