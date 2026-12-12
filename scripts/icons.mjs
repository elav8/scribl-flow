import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const cli = fileURLToPath(import.meta.resolve('@tauri-apps/cli/tauri.js'))

const dir = mkdtempSync(join(tmpdir(), 'scribl-icons-'))
const mark = readFileSync('assets/mark.svg', 'utf8').match(/\bd="([^"]+)"/)[1]
const wrapper = content => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  ${content}
</svg>`
const path = (color, width, transform) => `<path d="${mark}" fill="none" stroke="${color}" stroke-width="${width}" stroke-linecap="round" stroke-linejoin="round" transform="${transform}"/>`
const app = wrapper(`<defs>
  <linearGradient id="ink" x1="0%" x2="25%" y1="0%" y2="100%">
    <stop stop-color="#ff6448"/><stop offset="1" stop-color="#e53620"/>
  </linearGradient>
</defs>
<rect x="64" y="64" width="896" height="896" rx="207" fill="url(#ink)" />
${path('white', 13.5, 'translate(512 513) rotate(-7) scale(3.8) translate(-103 -62)')}`)
// Preserve the loops at menu-bar size. macOS tints this template automatically.
const tray = wrapper(path('black', 15, 'translate(512 512) scale(4.9) translate(-103 -62)'))
try {
  for (const [name, svg, args] of [['app',app,[]], ['tray',tray,['--png','44']]]) {
    const input = join(dir, name + '.svg')
    writeFileSync(input, svg)
    execFileSync(process.execPath, [cli, 'icon', input, '-o', join(dir,name), ...args])
  }
  const files = ['32x32.png','128x128.png','128x128@2x.png','icon.png','icon.icns','icon.ico']
  for (const file of files) copyFileSync(join(dir,'app',file), join('src-tauri/icons',file))
  copyFileSync(join(dir,'tray','44x44.png'), 'src-tauri/icons/tray.png')
} finally {
  rmSync(dir, { recursive: true, force: true })
}
