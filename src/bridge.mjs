import { createInterface } from 'node:readline'
import { pathToFileURL } from 'node:url'
import { argent, panel } from './drivers.mjs'

const encode = bytes => bytes.toString('base64')
const safeError = e => [e?.code, e?.message].find(value =>
  typeof value === 'string' && /^[a-zA-Z0-9_-]{1,80}$/.test(value)) ?? 'driver_error'

export async function serve(input, output, options, finish) {
  const { driver, decide, plan, checkStop } = options
  const controller = new AbortController()
  const signal = options.signal ? AbortSignal.any([controller.signal, options.signal]) : controller.signal
  const send = value => output.write(JSON.stringify(value) + '\n')
  const frame = (bytes, written = Date.now()) => send({ frame: encode(bytes), written: Math.round(written) })
  let pending
  let recording = false
  const commands = {
    candidates: query => driver.candidates(query, signal),
    foreground: () => driver.foreground(signal),
    probe: () => driver.probe(signal),
    streamUrl: () => driver.streamUrl(signal),
    open: app => driver.open(app, signal),
    tree: () => driver.tree(signal),
    capture: async () => encode(await driver.capture(signal)),
    tap: args => driver.tap(args.frame, AbortSignal.any([signal, AbortSignal.timeout(8000)]), args.ref),
    tapAndCapture: args => driver.tapAndCapture(args.ref, AbortSignal.any([signal, AbortSignal.timeout(8000)]), frame),
    monitor: () => driver.monitor(signal, frame),
    start: async () => { await driver.start(signal); recording = true },
    stop: async () => { recording = false; return driver.stop(AbortSignal.timeout(30000)) },
    replay: file => driver.replay(file, signal),
    checkStop: () => { checkStop?.(); signal.throwIfAborted() },
    propose: async args => {
      const bytes = args.png && Buffer.from(args.png, 'base64')
      const reply = args.instruction !== undefined
        ? decide(args.instruction, (await import('pngjs')).PNG.sync.read(bytes), signal)
        : plan(args.input, signal, bytes || undefined)
      pending = Promise.resolve(reply).then(result => ({ result }), e => ({ error: safeError(e) }))
    },
    poll: async ms => {
      let timer
      try {
        return await Promise.race([pending, new Promise(resolve => { timer = setTimeout(() => resolve(null), ms) })])
      } finally { clearTimeout(timer) }
    }
  }
  const lines = createInterface({ input, terminal: false })
  input.once('end', () => controller.abort())
  try {
    for await (const line of lines) {
      const request = JSON.parse(line)
      if (request.op === 'finish') return finish(request)
      try {
        signal.throwIfAborted()
        const value = await commands[request.op](request.args)
        send({ value: value ?? null })
      } catch (e) {
        send({ error: signal.aborted ? 'stop_requested' : safeError(e) })
      }
    }
  } finally {
    controller.abort()
    lines.close()
    if (recording) await commands.stop()
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const [, , device, binary, dir] = process.argv
  const driver = binary ? panel(binary, dir, device) : argent(device)
  try {
    await serve(process.stdin, process.stdout, { driver })
  } finally {
    if (!binary) {
      // 先停止录制，再用原会话释放设备。任务的 signal 此时已取消。
      let cleanup
      try {
        cleanup = { argentRelease: await driver.release(AbortSignal.timeout(5000)) }
      } catch (e) {
        cleanup = { argentRelease: 'failed', cleanupError: safeError(e) }
      }
      process.stdout.write(JSON.stringify(cleanup) + '\n')
    }
  }
}
