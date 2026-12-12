import { mockIPC } from '@tauri-apps/api/mocks'
import { emit } from '@tauri-apps/api/event'
import type { Settings, Gesture } from '../src/model'

const state: Settings = {
  mac: !location.hash.includes('windows'),
  prefs: { color: '#ed432d', size: 4, shortcut: 'Control+Shift+KeyD', paste: true, login: false },
  warning: null,
  pasteAccess: false,
}
if (!state.mac) state.prefs.shortcut = 'Control+Shift+Space'

const harness = {
  state,
  outputs: [] as string[],
  commands: [] as string[],
  gesture: (payload: Gesture) => emit('gesture', payload),
  ready: false,
  pixels: new Uint8Array(0),
  rejectCapture: false,
  pauseCapture: false,
  resumeCapture: undefined as (() => void) | undefined,
  rejectCopy: false,
  delay: 0,
}

declare global {
  interface Window { testApp: typeof harness }
}

window.testApp = harness

mockIPC(async (cmd, args) => {
  harness.commands.push(cmd)
  if (cmd === 'get_settings') return structuredClone(state)
  if (cmd === 'configure') {
    const patch = (args as { patch: Partial<Settings['prefs']> }).patch
    if (patch.shortcut === 'Control+KeyX') throw 'Shortcut in use. Choose another.'
    Object.assign(state.prefs, patch)
    return structuredClone(state)
  }
  if (cmd === 'overlay_ready') harness.ready = true
  if (cmd === 'snapshot') {
    const frame = harness.pixels.slice()
    if (harness.pauseCapture) await new Promise<void>(resolve => { harness.resumeCapture = resolve })
    if (harness.delay) await new Promise(r => setTimeout(r, harness.delay))
    if (harness.rejectCapture) throw 'denied'
    return frame.buffer
  }
  if (cmd === 'complete') {
    if (harness.rejectCopy) throw 'clipboard busy'
    const bytes = new Uint8Array(args as ArrayBuffer)
    let binary = ''
    for (const n of bytes) binary += String.fromCharCode(n)
    harness.outputs.push('data:image/png;base64,' + btoa(binary))
  }
}, { shouldMockEvents: true })
void import('../src/main')
