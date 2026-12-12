import { render } from './scene.mjs'
import { sampleInk } from './ink.mjs'

await render(async ({ browser, url, scene }) => {
  console.log('Chromium', browser.version(), process.platform, process.arch)
  let passed = 0, total = 0
  const samples = []
  for (const scale of [1, 1.25, 2]) {
    const p = await browser.newPage({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: scale })
    for (const theme of ['light', 'plain', 'dark']) {
      for (const gridOnly of [false, true]) {
        const { us, width, height, marks, objects } = await scene(p, theme, gridOnly)
        samples.push(us)
        await p.goto(url + '/tests/harness.html?overlay')
        const failures = await p.evaluate(async ({ width, height, scale, objects, marks }) => {
          const { Crop } = await import('/src/ink.ts')
          const crop = new Crop(width, height, [scale, scale], objects)
          const misses = []
          for (const [i, mark] of marks.entries()) {
            const [x,y,r,b] = mark
            // A dot above the center and an arrow just below the mark's lower edge.
            const mid = (x + r) / (scale * 2)
            const dot = [[mid, (y + (b-y) * 0.4) / scale]]
            const arrow = [[mid, b/scale+32], [mid, b/scale+7], [mid-7, b/scale+16],
                           [mid, b/scale+7], [mid+7, b/scale+16]]
            for (const [name, points] of [['dot', dot], ['arrow', arrow]]) {
              const [l,t,u,v] = crop.bounds([{ color: '#ed432d', size: 4, points }], false)
              const covered = l <= x && t <= y && u >= r && v >= b
              const neighbor = marks.some(([a,d,c,e],j) => i !== j && a < u && c > l && d < v && e > t)
              if (!covered || neighbor) misses.push([i+1, name, !covered ? 'clipped' : 'neighbor'])
            }
          }
          return misses
        }, { width, height, scale, objects, marks })
        passed += 12 - failures.length
        total += 12
        console.log(theme, gridOnly ? 'grid' : 'page', scale, width + 'x' + height, us / 1000 + 'ms', failures)
      }
    }
    await p.close()
  }
  samples.sort((a, b) => a - b)
  console.log('Full mark and no neighboring mark', passed+'/'+total, 'median detector ms', (samples[8]+samples[9])/2000)
  if (passed !== total) throw Error('Reproduce and inspect the affected crop before shipping.')
  await sampleInk(browser, url)
})
