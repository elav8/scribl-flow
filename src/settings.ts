import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { Paper } from './ink'
import { element, keys, record, swatches, type Preferences, type Settings } from './model'
import markSource from '../assets/mark.svg?raw'

const svg = new DOMParser().parseFromString(markSource, 'image/svg+xml')
const mark = new Path2D(svg.querySelector('path')!.getAttribute('d')!)

export async function settings(root: HTMLElement) {
  root.innerHTML = `
    <section class="popover" aria-label="scribl-flow settings">
      <div class="practice">
        <div class="practice-header">
          <span>
            <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor"
              stroke-linecap="round" stroke-linejoin="round" stroke-width="2" aria-hidden="true">
              <path d="m4 14-1 5 5-1L21 5l-4-4L4 14Zm10-10 4 4M10 21h11"/>
            </svg>Try drawing here
          </span>
          <button id="clear">Clear</button>
        </div>
        <canvas role="img" aria-label="Practice pad. Drag to try your marker."></canvas>
      </div>
      <div class="options">
        <div class="row colors" role="radiogroup" aria-label="Color">
          <span>Color</span>
          <div class="swatches">${swatches('color')}</div>
        </div>
        <label class="row size">
          <span>Size</span>
          <input id="weight" type="range" min="1" max="16" step="1" aria-label="Marker size">
          <span class="tip" aria-hidden="true"></span>
          <output for="weight"></output>
        </label>
        <div class="row shortcut">
          <span id="label">Shortcut</span>
          <button id="keys" aria-describedby="hint"><span id="chord"></span></button>
        </div>
        <div id="hint" role="status"></div>
        <div class="row paste">
          <label for="autopaste">Auto-paste</label>
          <button id="allow-paste" title="Allow Accessibility for auto-paste" hidden>Allow access…</button>
          <input type="checkbox" id="autopaste" role="switch" name="paste">
        </div>
        <label class="row">
          <span id="start-label">Start at login</span>
          <input type="checkbox" role="switch" name="login">
        </label>
      </div>
    </section>`

  const clear = element<HTMLButtonElement>('#clear')
  const size = element<HTMLInputElement>('#weight')
  const pad = element<HTMLCanvasElement>('canvas')
  const paste = element<HTMLInputElement>('[name=paste]')
  const allowPaste = element<HTMLButtonElement>('#allow-paste')
  const draw = document.createElement('button')
  draw.textContent = 'Draw Mode'
  draw.title = 'Start drawing now'
  draw.onclick = () => void invoke('draw_now')
  allowPaste.onclick = () => void invoke('request_paste_access')
  const login = element<HTMLInputElement>('[name=login]')
  const shortcut = element<HTMLButtonElement>('#keys')
  const chord = element('#chord')
  const hint = element('#hint')
  const colors = [...document.querySelectorAll<HTMLInputElement>('[name=color]')]
  let state: Settings = await invoke('get_settings')
  let playing = false
  let recording = false
  let pending = 0
  const saveErrors = new Map<string, string>()
  let queued = Promise.resolve()
  const pen = () => ({
    color: colors.find(r => r.checked)?.value ?? state.prefs.color,
    size: size.valueAsNumber,
  })
  const paper = new Paper(pad, pen, () => {
    clear.disabled = playing && !paper.strokes.length
  }, () => {
    if (!playing) {
      playing = true
      paper.clear()
    }
    if (recording) shortcut.blur()
  })
  paper.mac = state.mac

  function renderSample() {
    if (playing) return
    const ctx = paper.ctx
    const scale = Math.min(pad.clientWidth / 240, (pad.clientHeight - 20) / 112)
    const marker = pen()
    const dark = matchMedia('(prefers-color-scheme: dark)').matches
    const [r, g, b] = marker.color.slice(1).match(/../g)!.map(s => parseInt(s, 16))
    const brightness = 0.213 * r! + 0.715 * g! + 0.072 * b!
    ctx.clearRect(0, 0, pad.clientWidth, pad.clientHeight)
    ctx.save()
    ctx.translate(pad.clientWidth / 2, pad.clientHeight / 2)
    ctx.scale(scale, scale)
    ctx.translate(-103, -62)
    ctx.lineCap = ctx.lineJoin = 'round'
    if (dark ? brightness < 78 : brightness > 174) {
      ctx.strokeStyle = dark ? '#ebeff7b3' : '#1c202885'
      ctx.lineWidth = (marker.size + 1.8) / scale
      ctx.stroke(mark)
    }
    ctx.strokeStyle = marker.color
    ctx.lineWidth = marker.size / scale
    ctx.stroke(mark)
    ctx.restore()
    clear.disabled = false
  }

  function preview() {
    root.style.setProperty('--ink', pen().color)
    root.style.setProperty('--weight', size.value + 'px')
    element<HTMLOutputElement>('output').value = size.value + ' px'
    size.setAttribute('aria-valuetext', size.value + (size.value === '1' ? ' pixel' : ' pixels'))
    renderSample()
  }

  function showShortcut(message?: string) {
    chord.replaceChildren()
    if (recording) chord.textContent = 'Press keys…'
    else for (const part of keys(state.prefs.shortcut, state.mac)) {
      const cap = document.createElement('kbd')
      cap.textContent = part
      chord.append(cap)
    }
    const spoken = state.prefs.shortcut.split('+').map(key => {
      if (key === 'Super') return state.mac ? 'Command' : 'Windows'
      if (key === 'Alt' && state.mac) return 'Option'
      return key.replace(/^(?:Key|Digit)/, '')
    })
    shortcut.setAttribute('aria-label', recording ? 'Shortcut. Press keys…' : 'Shortcut ' + spoken.join(' + '))
    const explanation = message || (recording ? 'Use a modifier and a key. Esc cancels.' : state.warning)
    if (explanation) hint.textContent = explanation
    else hint.replaceChildren('Press for ', draw, '. Press again to copy.')
    hint.classList.toggle('warning', Boolean(message || (!recording && state.warning)))
    allowPaste.hidden = !state.mac || !paste.checked || state.pasteAccess
    paste.title = allowPaste.hidden ? '' : 'Clipboard only until you allow Accessibility.'
  }

  function sync() {
    const prefs = state.prefs
    for (const input of colors) input.checked = input.value === prefs.color
    size.value = String(prefs.size)
    paste.checked = prefs.paste
    login.checked = prefs.login
    element('#start-label').textContent = state.mac ? 'Start at login' : 'Start with Windows'
    showShortcut()
    preview()
  }

  function change(patch: Partial<Preferences>) {
    pending++
    queued = queued.then(async () => {
      try {
        state = await invoke<Settings>('configure', { patch })
        for (const field of Object.keys(patch)) saveErrors.delete(field)
      } catch (e) {
        for (const field of Object.keys(patch)) saveErrors.set(field, String(e))
      }
      if (!--pending) {
        sync()
        if (saveErrors.size) showShortcut(saveErrors.values().next().value)
        saveErrors.clear()
      }
    })
  }

  function edit(enabled: boolean) {
    if (recording === enabled) return
    recording = enabled
    showShortcut()
    void invoke('recording', { enabled })
  }

  shortcut.onclick = () => {
    shortcut.focus()
    edit(!recording)
  }
  shortcut.onblur = () => edit(false)
  window.addEventListener('blur', () => edit(false))
  window.addEventListener('keydown', e => {
    if (e.key === 'Escape') {
      e.preventDefault()
      if (recording) edit(false)
      else void invoke('hide_settings')
      return
    }
    if (!recording || e.key === 'Tab') return
    e.preventDefault()
    if (e.repeat || ['Control', 'Alt', 'Shift', 'Meta'].includes(e.key)) return
    const value = record(e)
    if (!value) return showShortcut('Add a modifier to a letter, number or Space.')
    edit(false)
    change({ shortcut: value })
  })
  clear.onclick = () => {
    playing = true
    paper.clear()
  }
  for (const input of colors) input.onchange = () => {
    preview()
    change({ color: input.value })
  }
  size.oninput = preview
  size.onchange = () => change({ size: size.valueAsNumber })
  paste.onchange = () => change({ paste: paste.checked })
  login.onchange = () => change({ login: login.checked })
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', renderSample)
  new ResizeObserver(() => {
    if (!pad.clientWidth || !pad.clientHeight) return
    paper.resize(Math.round(pad.clientWidth * devicePixelRatio), Math.round(pad.clientHeight * devicePixelRatio))
    renderSample()
  }).observe(pad)

  await listen<Settings>('settings-changed', ({ payload }) => {
    if (!pending) { state = payload; sync() }
  })
  await listen('same-shortcut', () => edit(false))
  sync()
}
