import { createInterface } from 'node:readline'
import { pathToFileURL } from 'node:url'
import { configureArgent } from './argent-server.mjs'
import { argent, panel } from './drivers.mjs'

const encode = bytes => bytes.toString('base64')
const safeError = e => [e?.code, e?.message].find(value =>
  typeof value === 'string' && /^[a-zA-Z0-9_-]{1,80}$/.test(value)) ?? 'driver_error'

export async function serve(input, output, options, finish) {
  const { driver, decide, plan, checkStop } = options
  let prepare = options.prepare
  const controller = new AbortController()
  const signal = options.signal ? AbortSignal.any([controller.signal, options.signal]) : controller.signal
  const send = value => output.write(JSON.stringify(value) + '\n')
  const frame = (bytes, written = Date.now()) => send({ frame: encode(bytes), written: Math.round(written) })
  let pending
  let recording = false
  let previous, revision = 0
  // 保留一个有序快照，按位置比较完整节点，移动、删除和同名项都以新树为准。
  async function tree(args) {
    const current = await driver.tree(signal)
    if (!args || !Array.isArray(current.nodes)) return current
    const { nodes, ...metadata } = current
    const encoded = nodes.map(node => JSON.stringify(node))
    const base = args.base
    const update = previous && previous.app === current.app && base === revision
    const changes = []
    if (update) {
      encoded.forEach((value, i) => {
        if (previous.encoded[i] !== value) changes.push([i, nodes[i]])
      })
    }
    previous = { app: current.app, encoded }
    revision++
    if (!update || changes.length === nodes.length) return { ...metadata, revision, nodes }
    return { ...metadata, revision, patch: { base, len: nodes.length, changes } }
  }
  const commands = {
    candidates: query => driver.candidates(query, signal),
    visualForeground: () => driver.visualForeground(signal),
    foreground: () => driver.foreground(signal),
    probe: () => driver.probe(signal),
    streamUrl: () => driver.streamUrl(signal),
    open: app => driver.open(app, signal),
    tree,
    capture: async () => encode(await driver.capture(signal)),
    perform: ({ frame, ref, operation }) => {
      const deadline = AbortSignal.any([signal, AbortSignal.timeout(8000)])
      if (operation.action === 'tap') return driver.tap(frame, deadline, ref)
      if (!driver.perform) throw Error('unsupported_action')
      return driver.perform(operation, frame, deadline, ref)
    },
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
        if (prepare) {
          await prepare()
          prepare = undefined
        }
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
    await serve(process.stdin, process.stdout, { driver, prepare: binary ? undefined : () => configureArgent(process.env) })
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
