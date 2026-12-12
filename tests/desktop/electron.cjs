// A local contenteditable host for exercising a real Electron draft in CI.
const { app, BrowserWindow } = require('electron')
const { join } = require('node:path')

if (process.env.GITHUB_ACTIONS !== 'true' || process.platform !== 'win32') {
  throw Error('This fixture is for the disposable Windows runner.')
}
app.setPath('userData', join(process.env.RUNNER_TEMP, 'scribl-electron'))
app.commandLine.appendSwitch('force-renderer-accessibility', 'complete')
app.whenReady().then(async () => {
  const window = new BrowserWindow({
    width: 980, height: 720,
    webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false }
  })
  window.setMenu(null)
  await window.loadFile(join(__dirname, 'draft.html'), { query: { native: '1' } })
  window.focus()
})
app.on('window-all-closed', () => app.quit())
