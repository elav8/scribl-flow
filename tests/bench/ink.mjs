// Exercise the real foreground canvas at four input samples per animation frame.
// These are browser timings with mocked IPC. They exclude native capture and clipboard time.
export async function sampleInk(browser, url) {
  for (const scale of [1, 2]) {
    const page = await browser.newPage({ viewport: { width: 1920, height: 1080 }, deviceScaleFactor: scale })
    page.setDefaultTimeout(20000)
    await page.goto(url + '/tests/harness.html?overlay')
    await page.waitForFunction(() => window.testApp?.ready)
    const setup = await page.evaluate(async scale => {
      const api = window.testApp
      const width = innerWidth * scale, height = innerHeight * scale
      api.pixels = new Uint8Array(width * height * 4)
      api.pixels.fill(255)
      const before = performance.now()
      await api.gesture({ action: 'start', id: 1, mac: true, width, height, scale,
        blank: false, prefs: structuredClone(api.state.prefs) })
      return performance.now() - before
    }, scale)
    await page.waitForFunction(() => !document.querySelector('#screen').hidden)
    // Sample the same composited window at rest. Hosted runners can be
    // display-rate limited even when the app is doing no work.
    const baseline = await page.evaluate(async () => {
      const first = await new Promise(requestAnimationFrame)
      let last = first
      for (let i = 0; i < 60; i++) last = await new Promise(requestAnimationFrame)
      return 60000 / (last - first)
    })
    await page.mouse.move(620, 500)
    await page.mouse.down()
    const timings = await page.evaluate(async () => {
      const ink = document.querySelector('#ink')
      const frames = []
      for (let i = 0; i <= 120; i++) {
        frames.push(await new Promise(requestAnimationFrame))
        for (let j = 0; j < 4; j++) {
          const step = i * 4 + j
          ink.dispatchEvent(new PointerEvent('pointermove', { isPrimary: true, pointerId: 1,
            pointerType: 'mouse', buttons: 1, clientX: 620 + step * 1.4,
            clientY: 500 + Math.sin(step * 0.08) * 115 }))
        }
      }
      const start = performance.now()
      await window.testApp.gesture({action: 'finish', id: 1})
      while (!window.testApp.outputs.length) {
        if (performance.now() - start > 5000) throw Error('Copy timed out')
        await new Promise(resolve => setTimeout(resolve, 1))
      }
      const encode = performance.now() - start
      const image = new Image()
      image.src = window.testApp.outputs[0]
      await image.decode()
      if (image.naturalWidth < 700 * devicePixelRatio) throw Error('Incomplete stress stroke')
      const delta = frames.slice(1).map((t,i) => t - frames[i]).sort((a,b) => a-b)
      return { fps: 120000 / (frames.at(-1) - frames[0]), p95: delta[113], encode }
    })
    await page.mouse.up()
    await page.close()
    const round = value => value.toFixed(2)
    console.log('Browser only', scale+'x', 'dispatch ms', round(setup), 'idle FPS', round(baseline), 'drawing FPS', round(timings.fps),
      'p95 frame ms', round(timings.p95), 'PNG to test sink ms', round(timings.encode))
  }
}
