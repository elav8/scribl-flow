// Record the shipped renderer over the local design fixture. The OS-specific
// shortcut, screenshot and clipboard transports are simulated by the test harness.
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { render } from '../tests/bench/scene.mjs'

mkdirSync('docs', { recursive: true })
await render(async ({ browser, url, scene }) => {
  const frames = mkdtempSync(join(tmpdir(), 'scribl-demo-'))
  try {
    const browserOptions = { colorScheme: 'light', viewport: { width: 1060, height: 680 } }
    const board = await browser.newPage(browserOptions)
    const draw = await browser.newPage(browserOptions)
    const { shot, marks, objects, width, height } = await scene(board,'light')
    await draw.goto(url + '/tests/harness.html?overlay')
    await draw.waitForFunction(() => window.testApp?.ready)
    await draw.evaluate(async ({img, width, height, objects}) => {
      const image = await createImageBitmap(new Blob([Uint8Array.fromBase64(img)], { type:'image/png' }))
      const c = new OffscreenCanvas(width, height).getContext('2d')
      c.drawImage(image, 0, 0)
      const api = window.testApp
      const pixels = c.getImageData(0,0,width,height).data
      api.pixels = new Uint8Array(pixels.length+objects.length*16)
      api.pixels.set(pixels)
      const tail = new DataView(api.pixels.buffer, pixels.length)
      objects.flat().forEach((n,i) => tail.setUint32(i*4,n,true))
      await api.gesture({action:'start', id:1, blank:false, width,height,scale:1,mac:true,prefs:api.state.prefs})
    }, { img: shot.toString('base64'), objects, width, height })
    await draw.waitForFunction(() => !document.querySelector('#screen').hidden)
    let i = 0
    const path = n => join(frames, String(n).padStart(4,'0')+'.png')
    async function record(page, copies = 1) {
      const file = path(i++)
      await page.screenshot({path:file})
      for(let n=1; n<copies; n++) copyFileSync(file, path(i++))
    }
    async function caption(page, text) {
      await page.evaluate(text => {
        let label = document.getElementById('legend')
        if (!label) {
          label = document.createElement('div')
          label.id = 'legend'
          label.style.cssText = 'position:fixed;left:50%;bottom:19px;transform:translateX(-50%);border-radius:999px;color:#fff;background:#18383b;padding:10px 21px;font:500 16px/1.3 -apple-system, system-ui;box-shadow:0 4px 10px #18383b15;pointer-events:none;z-index:999'
          document.body.append(label)
        }
        label.textContent = text
      }, text)
    }
    await caption(draw, 'Press the shortcut and draw')
    const [left,top,right,bottom] = marks[1]
    const x = left + (right-left) * 0.745, y = top + (bottom-top) * 0.165
    const radius = (right-left)*0.158
    await draw.mouse.move(x+radius, y)
    await record(draw, 12)
    async function line(points) {
      await draw.mouse.move(...points[0])
      await draw.mouse.down()
      for (const [x,y] of points.slice(1)) {
        await draw.mouse.move(x,y,{steps:2})
        await record(draw)
      }
      await draw.mouse.up()
    }
    const around = Array.from({length:23}, (_,n) => {
      const t = (n/21)*2*Math.PI - 0.55
      return [x+radius*Math.cos(t)+Math.sin(3*t), y+radius*Math.sin(t)*0.95 - n*0.09]
    })
    await line(around)
    await line([[x-30,y+1],[x-39,y-3],[x-49,y-9],[x-63,y-10],[x-72,y-8],[x-86,y-3],
                [x-98,y+6],[x-106,y+16],[x-109,y+24]])
    await line([[x-111,y+8],[x-111,y+19],[x-110,y+26],[x-102,y+22],[x-95,y+18]])
    await caption(draw, 'Press again to copy the outlined area')
    await record(draw, 19)
    await draw.evaluate(() => window.testApp.gesture({action:'finish',id:1}))
    await draw.waitForFunction(() => window.testApp.outputs.length === 1)
    const result = await draw.evaluate(() => window.testApp.outputs[0])
    await board.locator('#first').focus()
    await caption(board, 'Paste into a draft')
    await board.evaluate(data => {
      const clipboardData = new DataTransfer()
      const bytes = Uint8Array.fromBase64(data.split(',')[1])
      clipboardData.items.add(new File([bytes],'sketch.png',{type:'image/png'}))
      document.querySelector('#first').dispatchEvent(new ClipboardEvent('paste',{bubbles:true,cancelable:true,clipboardData}))
    }, result)
    await board.waitForFunction(() => document.querySelector('#status').textContent.includes('Image 1'))
    await record(board, 39)
    if (process.env.SCRIBL_DEMO_PROOF) {
      for (const step of [0, 49, i-1]) copyFileSync(path(step), join(process.env.SCRIBL_DEMO_PROOF,'step-'+step+'.png'))
    }
    execFileSync('ffmpeg', ['-loglevel','error','-y','-framerate','15','-i',join(frames,'%04d.png'),
      '-filter_complex','split[a][b];[a]palettegen=stats_mode=full[pal];[b][pal]paletteuse=dither=bayer:bayer_scale=4',
      '-loop','0','docs/demo.gif'])
    for (const colorScheme of ['light','dark']) {
      const settings = await browser.newPage({viewport:{width:360,height:418},colorScheme,deviceScaleFactor:2})
      await settings.goto(url+'/tests/harness.html?settings')
      await settings.waitForSelector('kbd')
      await settings.screenshot({path:'docs/settings-'+colorScheme+'.png',omitBackground:true})
      await settings.close()
    }
  } finally {
    rmSync(frames, {recursive:true,force:true})
  }
})
