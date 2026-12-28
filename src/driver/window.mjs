import { execFile } from 'node:child_process'
import { promisify } from 'node:util'

const run = promisify(execFile)

// Argent 0.38 的 Android foreground-app 仍会读取 hierarchy。这里只核对本地窗口管理器。
export function focusedWindow(dump) {
  const windows = [...dump.matchAll(/mCurrentFocus=Window\{[^\n}]*?\bu\d+\s+([\w.]+)\//g)]
  const apps = [...dump.matchAll(/mFocusedApp=ActivityRecord\{[^\n}]*?\bu\d+\s+([\w.]+)\//g)]
  if (windows.length !== 1 || apps.length !== 1 || apps[0][1] !== windows[0][1]) {
    throw Error('foreground_unknown')
  }
  return { bundleId: windows[0][1] }
}

export async function androidWindow(serial, signal) {
  const { stdout } = await run('adb', ['-s', serial, 'shell', 'dumpsys', 'window', 'displays'],
    { signal, timeout: 2500, maxBuffer: 4 * 1024 * 1024 })
  return focusedWindow(stdout)
}
