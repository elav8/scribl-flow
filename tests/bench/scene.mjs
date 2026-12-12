import { chromium } from '@playwright/test'
import { createServer } from 'vite'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

// The browser supplies pixels. Rust runs the production detector on those same pixels.
export async function render(run) {
  const tmp = mkdtempSync(join(tmpdir(), 'scribl-bench-'))
  const binary = join(tmp, process.platform === 'win32' ? 'detect.exe' : 'detect')
  let server, browser
  try {
    execFileSync('rustc', ['--edition', '2021', '-C', 'opt-level=s', 'tests/bench/detect.rs', '-o', binary])
    server = await createServer({ logLevel: 'error', server: { host: '127.0.0.1', port: 0, strictPort: false } })
    await server.listen()
    const url = 'http://127.0.0.1:' + server.httpServer.address().port
    browser = await chromium.launch()
    async function scene(page, format, gridOnly = false) {
      page.setDefaultTimeout(20000)
      await page.goto(url + '/tests/desktop/draft.html')
      const dark = format === 'dark'
      await page.evaluate(([dark, lines]) => {
        window.drawBoard(dark ? '#202325' : '#fffefa', dark ? '#cde7e4' : '#18383b', lines)
      }, [dark, format !== 'plain'])
      const grid = page.locator('canvas')
      const box = await grid.boundingBox()
      const shot = await (gridOnly ? grid : page).screenshot()
      const width = shot.readUInt32BE(16), height = shot.readUInt32BE(20)
      const decoded = await page.evaluateHandle(async ({ img, box, dark, gridOnly }) => {
        const bitmap = await createImageBitmap(new Blob([Uint8Array.fromBase64(img)], { type: 'image/png' }))
        const w = bitmap.width, h = bitmap.height
        const canvas = document.createElement('canvas')
        canvas.width = w
        canvas.height = h
        const ctx = canvas.getContext('2d')
        ctx.drawImage(bitmap, 0, 0)
        const pixels = ctx.getImageData(0, 0, w, h).data
        const scale = devicePixelRatio
        const {x, y, width, height} = gridOnly ? {x: 0, y: 0, width: w/scale, height: h/scale} : box
        // Establish ground truth from the actual painted foreground of each design.
        const marks = Array.from({length: 6}, () => [w, h, 0, 0])
        for (let iy = Math.ceil(y * scale) + 2; iy < (y + height) * scale - 2; iy++) {
          for (let ix = Math.ceil(x * scale) + 2; ix < (x + width) * scale - 2; ix++) {
            const c = (iy * w + ix) * 4
            const target = dark ? [205, 231, 228] : [24, 56, 59]
            if (Math.abs(pixels[c] - target[0]) + Math.abs(pixels[c+1] - target[1]) +
                Math.abs(pixels[c+2] - target[2]) > 18) continue
            const row = Math.floor((iy / scale - y) * 2 / height)
            const col = Math.floor((ix / scale - x) * 3 / width)
            const mark = marks[row * 3 + col]
            mark[0] = Math.min(mark[0], ix)
            mark[1] = Math.min(mark[1], iy)
            mark[2] = Math.max(mark[2], ix + 1)
            mark[3] = Math.max(mark[3], iy + 1)
          }
        }
        const bytes = new Uint8Array(pixels.buffer)
        return { marks, bytes }
      }, { img: shot.toString('base64'), box, dark, gridOnly })
      // A single base64 response for a 4K display can stall constrained runners.
      // Keep the transfer bounded without downsampling or changing any pixels.
      const marks = await decoded.evaluate(frame => frame.marks)
      if (marks.some(([l,t,r,b]) => l >= r || t >= b)) throw Error('Fixture did not render six marks')
      const length = width * height * 4
      const input = Buffer.alloc(8 + length)
      input.writeUInt32LE(width)
      input.writeUInt32LE(height, 4)
      const chunk = 1024 * 1024
      for (let offset = 0; offset < length; offset += chunk) {
        const encoded = await decoded.evaluate(({bytes}, [a,b]) => bytes.subarray(a,b).toBase64(),
          [offset, offset + chunk])
        const written = input.write(encoded, 8 + offset, 'base64')
        if (written !== Math.min(chunk, length - offset)) throw Error('Incomplete frame')
      }
      await decoded.dispose()
      const detection = JSON.parse(execFileSync(binary, [], { input, encoding: 'utf8', timeout: 15000 }))
      return { ...detection, marks, width, height, shot }
    }
    await run({ browser, url, scene })
  } finally {
    await browser?.close()
    await server?.close()
    rmSync(tmp, { force: true, recursive: true })
  }
}
