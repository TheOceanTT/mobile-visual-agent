import { spawn, spawnSync } from 'node:child_process'
import { mkdtemp, readdir, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { once } from 'node:events'
import { binary } from './cli.mjs'
import { serve } from './src/driver/bridge.mjs'

export { argent, panel } from './src/driver/drivers.mjs'
export { modelPlanner, vision } from './src/task/model.mjs'

export function validateScenario(input) {
  const result = spawnSync(binary, ['check-input'], { input: JSON.stringify(input), encoding: 'utf8' })
  if (result.error) throw result.error
  if (result.status !== 0) throw Error(JSON.parse(result.stdout).reason)
  return input
}

async function execute(payload, options) {
  const { driver, signal, report = {} } = options
  signal?.throwIfAborted()
  const child = spawn(binary, ['library'], { stdio: ['pipe', 'pipe', 'inherit'] })
  const exited = once(child, 'close')
  const cancel = () => child.kill()
  signal?.addEventListener('abort', cancel, { once: true })
  let result
  try {
    child.stdin.write(JSON.stringify({ ...payload, batch: !!driver.tapAndCapture, monitor: !!driver.monitor }) + '\n')
    await Promise.all([
      serve(child.stdout, child.stdin, options, reply => { result = reply }),
      exited
    ])
  } finally {
    signal?.removeEventListener('abort', cancel)
    if (child.exitCode == null) child.kill()
  }
  signal?.throwIfAborted()
  if (!result) throw Error('runtime_disconnected')
  Object.assign(report, result.report)
  if (result.error) throw Error(result.error)
  return { report, readings: result.readings }
}

export async function runScenario(input, options) {
  const evidenceDir = options.keepPatch ? await mkdtemp(join(tmpdir(), 'mobile-patches-')) : undefined
  try {
    const { report } = await execute({ case: input, callback: !!options.decide, video: options.video, evidenceDir }, options)
    if (evidenceDir) {
      for (const name of await readdir(evidenceDir)) {
        await options.keepPatch(name, await readFile(join(evidenceDir, name)))
      }
    }
    return report
  } finally {
    if (evidenceDir) await rm(evidenceDir, { recursive: true, force: true })
  }
}

export function runTask(input, options) {
  return execute({ input, callback: !!options.plan, sendScreen: options.sendScreen, open: options.open }, options)
}
