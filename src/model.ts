export const colors = {
  Red: '#ed432d', Orange: '#fc8928', Yellow: '#ffd627', Green: '#19b267',
  Blue: '#207aff', Purple: '#9954ea', Black: '#101114', White: '#ffffff',
} as const

export type Pen = { color: string; size: number }
export type Preferences = Pen & { shortcut: string; paste: boolean; login: boolean }
export type Settings = {
  prefs: Preferences
  mac: boolean
  warning: string | null
  pasteAccess: boolean
}
export type Rect = [number, number, number, number] // left, top, exclusive right, exclusive bottom
export type Start = {
  id: number
  action: 'start'
  prefs: Preferences
  blank: boolean
  draw: boolean
  width: number
  height: number
  scale: number
  mac: boolean
}
export type Gesture = Start
  | { action: 'draw' | 'finish' | 'cancel'; id: number }
  | { action: 'objects'; id: number; bounds: Rect[] }

export const element = <T extends HTMLElement>(selector: string, root: ParentNode = document) => {
  const result = root.querySelector<T>(selector)
  if (!result) throw Error('Missing control ' + selector)
  return result
}

export function swatches(name: string) {
  return Object.entries(colors).map(([label, value]) =>
    `<label title="${label}"><input type="radio" name="${name}" aria-label="${label}"
      style="--swatch:${value}" value="${value}"></label>`
  ).join('')
}

export function keys(shortcut: string, mac: boolean) {
  const symbols: Record<string, string> = mac
    ? { Control: '⌃', Shift: '⇧', Alt: '⌥', Super: '⌘' }
    : { Control: 'Ctrl', Shift: 'Shift', Alt: 'Alt', Super: 'Win' }
  return shortcut.split('+').map(key => symbols[key] ?? key.replace(/^(?:Key|Digit)/, ''))
}

export function record(event: KeyboardEvent) {
  const parts = []
  if (event.ctrlKey) parts.push('Control')
  if (event.altKey) parts.push('Alt')
  if (event.shiftKey) parts.push('Shift')
  if (event.metaKey) parts.push('Super')
  const key = event.code
  if (!parts.length || !/^(Key[A-Z]|Digit[0-9]|Space)$/.test(key)) return null
  return [...parts, key].join('+')
}
