import { expect, test, type Page } from '@playwright/test'

async function setup(page: Page, options: {
  denied?: boolean; delay?: number; pause?: boolean; mac?: boolean; scale?: number; objects?: number[][]
} = {}) {
  await page.goto('/tests/harness.html?overlay')
  await page.waitForFunction(() => window.testApp?.ready)
  await page.evaluate(async ({ denied = false, delay = 0, pause = false, mac = true, scale = 1, objects = [] }) => {
    const api = window.testApp
    const width = innerWidth * scale, height = innerHeight * scale
    const pixels = new Uint8Array(width * height * 4)
    for (let p = 0; p < pixels.length; p += 4) pixels.set([35, 45, 90, 255], p)
    const packet = new Uint8Array(pixels.length + objects.length * 16)
    packet.set(pixels)
    const tail = new DataView(packet.buffer, pixels.length)
    objects.flat().forEach((value, i) => tail.setUint32(4 * i, value, true))
    api.pixels = packet
    api.delay = delay
    api.pauseCapture = pause
    api.rejectCapture = denied
    await api.gesture({ action: 'start', id: 1, mac, width, height, scale,
                        blank: false, prefs: structuredClone(api.state.prefs) })
  }, options)
}

async function drag(page: Page, x: number, y: number, endX: number, endY: number, release = true) {
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(endX, endY, { steps: 16 })
  if (release) await page.mouse.up()
}

async function finish(page: Page, id = 1) {
  await page.evaluate(id => window.testApp.gesture({ action: 'finish', id }), id)
}

async function inspect(page: Page) {
  await page.waitForFunction(() => window.testApp.outputs.length > 0)
  return page.evaluate(async () => {
    const img = new Image()
    img.src = window.testApp.outputs[0]!
    await img.decode()
    const canvas = document.createElement('canvas')
    const w = canvas.width = img.naturalWidth, h = canvas.height = img.naturalHeight
    const c = canvas.getContext('2d')!
    c.drawImage(img, 0, 0)
    const data = c.getImageData(0, 0, w, h).data
    const counts = { red: 0, blue: 0, white: 0, screen: 0, guide: 0, transparent: 0 }
    const box = [w, h, 0, 0]
    for (let k = 0; k < data.length; k += 4) {
      const rgb = (data[k]! << 16) | (data[k+1]! << 8) | data[k+2]!
      if (data[k+3] !== 255) counts.transparent++
      if (rgb === 0xed432d) {
        counts.red++
        const x = (k / 4) % w, y = Math.floor(k / 4 / w)
        box[0] = Math.min(x, box[0]!); box[1] = Math.min(y, box[1]!)
        box[2] = Math.max(x, box[2]!); box[3] = Math.max(y, box[3]!)
      }
      if (rgb === 0x207aff) counts.blue++
      if (rgb === 0xffffff) counts.white++
      if (rgb === 0x232d5a) counts.screen++
      if (rgb === 0x337fea) counts.guide++
    }
    // Anti-aliasing on the perimeter varies by browser. Check the full
    // centerline separately for horizontal strokes, including every gap.
    const middle = c.getImageData(0, Math.floor(h / 2), w, 1).data
    const centerRed = Array.from({length: w}, (_, i) =>
      middle[i*4]! > 205 && middle[i*4+1]! < 110 && middle[i*4+2]! < 85)
    return { w, h, counts, box, centerRed, copies: window.testApp.outputs.length }
  })
}

test('a second press includes the tip of an active drag, one crop and no controls', async ({ page }) => {
  await setup(page)
  await expect(page.locator('.tools')).toBeVisible()
  await drag(page, 160, 210, 350, 210, false)
  const guide = page.locator('#guide')
  await expect(guide).toBeVisible()
  await expect.poll(async () => (await guide.boundingBox())?.width).toBe(242)
  await finish(page)
  await finish(page)
  await page.mouse.up()
  const { w, h, counts, box, copies } = await inspect(page)
  expect([w,h]).toEqual([242, 52])
  expect(box).toEqual([25, 24, 216, 27])
  expect(copies).toBe(1)
  expect(counts.screen).toBeGreaterThan(10000)
  expect(counts.guide + counts.transparent + counts.white).toBe(0)
})

test('screen and blank switch reversibly while preserving marks and crop context', async ({ page }) => {
  await setup(page, { objects: [[150,150,330,330],[500,150,680,330]] })
  await drag(page, 190, 240, 210, 265)
  const guide = page.locator('#guide')
  const size = async () => (await guide.boundingBox())!.width
  expect(await size()).toBe(226)
  await page.keyboard.press('b')
  expect(await size()).toBe(72)
  await page.locator('#use-screen').click()
  expect(await size()).toBe(226)
  await page.locator('#pen').click()
  await page.getByRole('radio', { name: 'Blue' }).check()
  await page.getByRole('slider').press('End')
  await drag(page, 275, 235, 496, 255)
  expect(await size()).toBe(576)
  await page.locator('#use-blank').click()
  const last = await size()
  await finish(page)
  const { w, counts } = await inspect(page)
  expect(w).toEqual(last)
  expect(counts.screen + counts.transparent + counts.guide).toBe(0)
  expect(counts.red).toBeGreaterThan(20)
  expect(counts.blue).toBeGreaterThan(2500)
  expect(counts.white).toBeGreaterThan(9000)
})

test('a captured Mac drag with a zero button mask keeps its full path until pointerup', async ({page}) => {
  await setup(page)
  // A macOS WebKit drag can report a zero buttons mask from down through
  // release. Keep the native pointer lifecycle and reproduce just that mask.
  await page.locator('#ink').evaluate(canvas => {
    for (const name of ['pointerdown', 'pointermove']) {
      canvas.addEventListener(name, event => {
        Object.defineProperty(event, 'buttons', { value: 0 })
      }, {capture:true})
    }
  })
  await drag(page, 140, 210, 320, 210)
  await page.mouse.move(550, 290)
  await finish(page)
  const {w,h,centerRed} = await inspect(page)
  expect([w,h]).toEqual([232,52])
  expect(centerRed.slice(26,206)).toEqual(Array(180).fill(true))
})

test('Mac Control-click drawing keeps the path when AppKit reports a secondary button', async ({page}) => {
  await setup(page)
  await page.locator('#ink').evaluate(canvas => {
    for (const name of ['pointerdown', 'pointermove', 'pointerup']) {
      canvas.addEventListener(name, event => {
        const pointer = event as PointerEvent
        if (!pointer.buttons && name !== 'pointerup') return
        Object.defineProperties(pointer, {
          ctrlKey: {value: true}, button: {value: name === 'pointermove' ? -1 : 2},
          buttons: {value: name === 'pointerup' ? 0 : 2},
        })
      }, {capture: true})
    }
  })
  await drag(page, 200, 260, 420, 260)
  await finish(page)
  const {w, h, centerRed} = await inspect(page)
  expect([w, h]).toEqual([272, 52])
  expect(centerRed.slice(26, 246)).toEqual(Array(220).fill(true))
})

test('a drag that began just before activation draws from the first observed point', async ({ page }) => {
  await page.goto('/tests/harness.html?overlay')
  await page.waitForFunction(() => window.testApp?.ready)
  await page.mouse.move(60, 155)
  await page.mouse.down()
  await page.evaluate(async () => {
    const api = window.testApp
    api.rejectCapture = true
    await api.gesture({action:'start', id:1, mac:true, width:innerWidth,
      height:innerHeight, scale:1, blank:true, prefs:api.state.prefs})
  })
  await page.mouse.move(200, 155)
  await page.mouse.move(360, 155, { steps: 8 })
  await finish(page)
  await page.mouse.up()
  expect((await inspect(page)).w).toBe(212)
})

test('failed pointer capture seals a recovered stroke on button up without a stray tail', async ({ page }) => {
  await setup(page)
  await page.locator('#ink').evaluate(canvas => {
    const move = (x: number, down: boolean) => canvas.dispatchEvent(new PointerEvent('pointermove', {
      pointerId: 871, pointerType: 'mouse', isPrimary: true, clientX: x, clientY: 170, buttons: down ? 1 : 0,
    }))
    move(120, true)
    move(162, true)
    move(520, false)
    move(590, false)
  })
  await page.mouse.click(240, 170)
  await finish(page)
  const {w,h,counts} = await inspect(page)
  expect([w,h]).toEqual([172,52])
  expect(counts.red).toBeGreaterThan(150)
})

test('finishing before the screen arrives still uses the same contextual frame', async ({ page }) => {
  await setup(page, { delay: 350, objects: [[90,120,280,300]] })
  await page.mouse.click(170, 221)
  await finish(page)
  const { w, h, counts, copies } = await inspect(page)
  expect([w,h]).toEqual([236,226])
  expect(counts.screen).toBeGreaterThan(50000)
  expect(counts.red).toBeGreaterThan(1)
  expect(copies).toBe(1)
})

test('a late screen denial keeps the ink editable until the user confirms Blank', async ({page}) => {
  await setup(page, {denied: true, pause: true})
  await page.mouse.click(190, 240)
  await finish(page)
  await page.evaluate(() => window.testApp.resumeCapture!())
  await page.waitForFunction(() => window.testApp.commands.some(c => c === 'complete' || c === 'retry_export'))
  expect(await page.evaluate(() => window.testApp.outputs.length)).toBe(0)
  await expect(page.locator('#grant')).toBeVisible()
  await expect(page.locator('.notice')).toContainText('Copy again')
  await expect(page.locator('#copy')).toBeEnabled()
  await expect(page.locator('#use-blank')).toHaveAttribute('aria-pressed', 'true')
  await page.mouse.click(290, 240)
  await finish(page)
  const { w, h, counts, copies } = await inspect(page)
  expect([w, h, copies]).toEqual([152, 52, 1])
  expect(counts.screen + counts.guide).toBe(0)
  expect(counts.white).toBeGreaterThan(7000)
})

test('explicit Blank copies even if screen access is still pending', async ({page}) => {
  await setup(page, {denied: true, pause: true})
  await page.keyboard.press('b')
  await page.mouse.click(180, 175)
  await finish(page)
  const { copies, counts } = await inspect(page)
  await page.evaluate(() => window.testApp.resumeCapture!())
  expect(copies).toBe(1)
  expect(counts.screen).toBe(0)
  await expect(page.locator('.tools')).toBeHidden()
  await expect(page.locator('#grant')).toBeHidden()
})

test('invalid object bounds cannot extend a crop outside the intended area', async ({page}) => {
  await setup(page, {objects: [[0, 0, 4000, 5000], [200, 200, 100, 80]]})
  await page.mouse.click(180, 175)
  await finish(page)
  const { w, h, counts } = await inspect(page)
  expect([w, h]).toEqual([52, 52])
  expect(counts.screen).toBeGreaterThan(2600)
})

for (const failure of ['encode', 'clipboard']) {
  test(`a failed ${failure} keeps the sketch and allows another attempt`, async ({ page }) => {
    await setup(page)
    await page.mouse.click(190, 240)
    await page.evaluate(mode => {
      if (mode === 'clipboard') window.testApp.rejectCopy = true
      else {
        const encode = HTMLCanvasElement.prototype.toBlob
        HTMLCanvasElement.prototype.toBlob = cb => {
          HTMLCanvasElement.prototype.toBlob = encode
          cb(null)
        }
      }
    }, failure)
    await finish(page)
    await expect(page.locator('.notice')).toContainText('Could not copy')
    await expect(page.locator('#copy')).toBeEnabled()
    const commands = await page.evaluate(() => {
      window.testApp.rejectCopy = false
      return window.testApp.commands
    })
    expect(commands).toContain('retry_export')
    await page.mouse.click(290, 240)
    await page.locator('#copy').click()
    await expect.poll(() => page.evaluate(() => window.testApp.commands.at(-1))).toBe('request_finish')
    await finish(page)
    const { w,h,copies,counts } = await inspect(page)
    expect([w,h,copies]).toEqual([152,52,1])
    expect(counts.red).toBeGreaterThan(5)
  })
}

test('B switches the canvas even with the shortcut modifiers still down', async ({ page }) => {
  await setup(page, { objects: [[100,120,310,330]] })
  await page.keyboard.press('Control+Shift+b')
  await page.mouse.click(170, 221)
  await finish(page)
  const { w, h, counts } = await inspect(page)
  expect([w,h]).toEqual([52,52])
  expect(counts.screen).toBe(0)
})

test('keyboard actions work when a device sends the character without a scan code', async ({ page }) => {
  await setup(page)
  await page.evaluate(() => document.dispatchEvent(new KeyboardEvent('keydown', {key:'B'})))
  await expect(page.locator('#use-blank')).toHaveAttribute('aria-pressed', 'true')
  await page.mouse.click(301, 133)
  await page.evaluate(() => document.dispatchEvent(new KeyboardEvent('keydown', {key:'z', metaKey:true})))
  await expect(page.locator('#guide')).toBeHidden()
  await page.mouse.click(360, 180)
  await finish(page)
  expect((await inspect(page)).counts.screen).toBe(0)
})

for (const mac of [true, false]) {
  test(`redo and remapped keys leave ink intact on ${mac ? 'Mac' : 'Windows'}`, async ({page}) => {
    await setup(page, {mac, objects: [[100,100,270,290],[440,100,610,290]]})
    await page.mouse.click(170, 220)
    await page.mouse.click(495, 220)
    const guide = page.locator('#guide')
    await expect.poll(async () => (await guide.boundingBox())?.width).toBe(556)
    await page.keyboard.press(mac ? 'Meta+Shift+z' : 'Control+Shift+z')
    expect((await guide.boundingBox())?.width).toBe(556)
    await page.evaluate(mac => {
      const mod = mac ? {metaKey:true} : {ctrlKey:true}
      for (const event of [
        {key:'z', code:'KeyZ', altKey:true, ...mod},
        {key:'y', code:'KeyZ', ...mod},
        {key:'w', code:'KeyZ', ...mod},
        {key:';', code:'KeyZ', ...mod},
        {key:'ä', code:'KeyZ', ...mod},
        {key:'x', code:'KeyB'},
      ]) document.dispatchEvent(new KeyboardEvent('keydown', event))
    }, mac)
    await expect(page.locator('#use-screen')).toHaveAttribute('aria-pressed', 'true')
    expect((await guide.boundingBox())?.width).toBe(556)
    await page.evaluate(mac => document.dispatchEvent(new KeyboardEvent('keydown',
      {key:'z', code:'KeyY', metaKey:mac, ctrlKey:!mac})), mac)
    await finish(page)
    const {w,h,counts} = await inspect(page)
    expect([w,h]).toEqual([216,236])
    expect(counts.red).toBeGreaterThan(1)
  })
}

test('non-Latin letters and vowel signs can undo and switch paper outside composition', async ({ page }) => {
  await setup(page, {mac: false})
  await page.mouse.click(150, 200)
  const guide = page.locator('#guide')
  await expect(guide).toBeVisible()
  await page.evaluate(() => {
    for (const event of [
      {key: 'я', code: 'KeyZ', ctrlKey: true, isComposing: true},
      {key: 'я', code: 'KeyZ', ctrlKey: true, shiftKey: true},
      {key: 'и', code: 'KeyB', isComposing: true},
      {key: 'Dead', code: 'KeyZ', ctrlKey: true},
      {key: 'Process', code: 'KeyB'},
    ]) document.dispatchEvent(new KeyboardEvent('keydown', event))
  })
  await expect(guide).toBeVisible()
  await expect(page.locator('#use-screen')).toHaveAttribute('aria-pressed', 'true')
  // First Cyrillic letters, then combining marks from Indic and Thai layouts.
  const layouts = [['я', 'и', '#use-blank'], ['\u0902', '\u0e34', '#use-screen']] as const
  for (const [z, b, tool] of layouts) {
    await page.evaluate(key => document.dispatchEvent(new KeyboardEvent('keydown',
      {key, code: 'KeyZ', ctrlKey: true})), z)
    await expect(guide).toBeHidden()
    await page.evaluate(key => document.dispatchEvent(new KeyboardEvent('keydown',
      {key, code: 'KeyB'})), b)
    await expect(page.locator(tool)).toHaveAttribute('aria-pressed', 'true')
    await page.mouse.click(330, 145)
  }
  await finish(page)
  expect((await inspect(page)).counts.screen).toBeGreaterThan(0)
})

test('empty and canceled sessions leave delivery alone even after a slow frame', async ({ page }) => {
  await setup(page, { delay: 300 })
  await page.mouse.click(200, 183)
  await finish(page)
  await page.keyboard.press('Escape')
  await page.evaluate(() => window.testApp.gesture({ action: 'start', id: 2, blank: false,
    prefs: window.testApp.state.prefs, width: innerWidth, height: innerHeight, scale: 1, mac: true }))
  await finish(page, 1)
  await page.waitForTimeout(350)
  await expect(page.locator('.tools')).toBeVisible()
  await finish(page, 2)
  await expect.poll(() => page.evaluate(() => window.testApp.commands.filter(x => x === 'cancel_session').length)).toBe(2)
  expect(await page.evaluate(() => window.testApp.outputs.length)).toBe(0)
})

test('denied screen access leaves a white canvas with working undo and clear', async ({ page }) => {
  await setup(page, { denied: true })
  await expect(page.locator('#grant')).toBeVisible()
  await expect(page.locator('#use-screen')).toBeDisabled()
  await page.mouse.click(291, 206)
  await page.keyboard.press('Meta+z')
  await expect(page.locator('#guide')).toBeHidden()
  await page.mouse.click(210, 180)
  await page.locator('#erase').click()
  await expect(page.locator('#guide')).toBeHidden()
  await page.mouse.click(160, 210)
  await finish(page)
  const { w, h, counts } = await inspect(page)
  expect([w,h]).toEqual([52,52])
  expect(counts.red).toBeGreaterThan(1)
  expect(counts.screen).toBe(0)
  expect(counts.white).toBeGreaterThan(2600)
})

for (const scale of [1, 1.25, 1.5, 2]) {
  test(`clips strokes to all four edges at ${scale}× without shrinking pixels`, async ({ page }) => {
    await setup(page, { scale })
    await drag(page, 0, 0, 959, 639)
    await drag(page, 959, 0, 0, 639)
    await finish(page)
    const { w, h, counts } = await inspect(page)
    expect([w,h]).toEqual([960 * scale,640 * scale])
    expect(counts.transparent + counts.guide).toBe(0)
    expect(counts.red).toBeGreaterThan(4000 * scale)
  })
}
