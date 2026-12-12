import { expect, test } from '@playwright/test'

test.use({ viewport: { width: 360, height: 418 }, deviceScaleFactor: 2 })

test('practice strokes keep their own color and width until cleared', async ({ page }) => {
  await page.goto('/tests/harness.html?settings')
  const pad = page.locator('canvas')
  await expect(page.locator('output')).toHaveText('4 px')
  await expect(page.getByRole('radio')).toHaveCount(8)
  await expect(page.getByRole('radio', { name: 'Red' })).toBeChecked()
  const box = (await pad.boundingBox())!
  const pixel = (x: number, y: number) => pad.evaluate((c: HTMLCanvasElement, [x, y]: [number, number]) =>
    [...c.getContext('2d')!.getImageData(x * 2, y * 2, 1, 1).data], [x, y] as [number, number])
  await page.mouse.move(box.x + 30, box.y + 20)
  await page.mouse.down()
  await page.mouse.move(box.x + 190, box.y + 20, { steps: 8 })
  await expect.poll(() => pixel(60, 20)).toEqual([237, 67, 45, 255])
  await page.mouse.up()
  await page.getByRole('radio', { name: 'Blue' }).check()
  await page.getByRole('slider').press('End')
  await expect(page.locator('output')).toHaveText('16 px')
  await page.mouse.click(box.x + 110, box.y + 55)
  expect(await pixel(60, 20)).toEqual([237, 67, 45, 255])
  expect(await pixel(110, 60)).toEqual([32, 122, 255, 255])
  expect(await pixel(60, 25)).toEqual([0, 0, 0, 0])
  await page.getByText('Clear').click()
  expect(await pixel(60, 20)).toEqual([0, 0, 0, 0])
  await expect(page.getByText('Clear')).toBeDisabled()
})

test('shortcut recorder handles conflict, cancel, successful rebind and preference switches', async ({ page }) => {
  await page.goto('/tests/harness.html?settings#windows')
  const keys = page.locator('#keys')
  await expect(keys).toHaveText('CtrlShiftSpace')
  await keys.click()
  await page.keyboard.press('Control+x')
  await expect(page.locator('#hint')).toContainText('in use')
  await expect(keys).toHaveText('CtrlShiftSpace')
  await keys.click()
  await page.keyboard.press('Escape')
  await expect(keys).toHaveText('CtrlShiftSpace')
  await keys.click()
  await page.keyboard.press('Control+Alt+f')
  await expect(keys).toHaveText('CtrlAltF')
  await page.getByRole('switch', { name: 'Auto-paste' }).click()
  await page.getByRole('switch', { name: 'Start with Windows' }).click()
  await expect.poll(() => page.evaluate(() => window.testApp.state.prefs)).toMatchObject({
    paste: false, login: true, shortcut: 'Control+Alt+KeyF',
  })
})
