import { runnerBurst } from './frames.mjs'
import { execFile } from 'node:child_process'
import { readFile, unlink } from 'node:fs/promises'
import { join, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'
import { createArgentClient } from '@swmansion/argent/client'

const execute = promisify(execFile)
function ownArtifact(path) {
  const root = process.env.ARGENT_ARTIFACTS_DIR
  return !!root && resolve(path).startsWith(resolve(root) + sep)
}

async function takePng(path, remove) {
  if (typeof path !== 'string') throw Error('missing_screenshot')
  try {
    return await readFile(path)
  } finally {
    if (remove) await unlink(path)
  }
}

// Argent 0.38 的公开客户端不返回预览地址。只查询已完成设备探测的本地服务。
async function previewUrl(device, signal) {
  let base = process.env.ARGENT_TOOLS_URL
  if (!base) {
    const cli = fileURLToPath(import.meta.resolve('@swmansion/argent/dist/cli'))
    const { stdout } = await execute(process.execPath, [cli, 'server', 'status', '--json'], { signal })
    const status = JSON.parse(stdout)
    if (!status.running || !Number.isInteger(status.port)) throw Error('argent_server_unavailable')
    base = 'http://127.0.0.1:' + status.port
  }
  const url = new URL(base)
  if (url.protocol !== 'http:' || !['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname) ||
    url.username || url.password || url.search || url.hash) throw Error('local_argent_required')
  url.pathname = url.pathname.replace(/\/+$/, '') + '/preview/simulator-server/' + encodeURIComponent(device)
  const res = await fetch(url, { signal, redirect: 'error', headers: process.env.ARGENT_AUTH_TOKEN
    ? { Authorization: 'Bearer ' + process.env.ARGENT_AUTH_TOKEN } : {} })
  if (!res.ok) throw Error('argent_preview_unavailable')
  const data = await res.json()
  if (data.udid !== device) throw Error('wrong_stream_device')
  if (data.panel?.panelSource === 'unknown' || !data.streamUrl) throw Error('argent_preview_unavailable')
  return data.streamUrl
}

export function argent(device, client = createArgentClient()) {
  async function tool(name, signal, args = {}) {
    signal.throwIfAborted()
    const result = await client.callTool(name, { udid: device, ...args }, { signal })
    if (result.failure || result.data == null) throw Error('argent_' + name + '_failed')
    return result.data
  }
  async function devices(signal) {
    const { data, failure } = await client.callTool('list-devices', {}, { signal })
    if (failure || !Array.isArray(data?.devices)) throw Error('device_list_failed')
    return data.devices
  }
  return {
    async discover(platform, signal) {
      const ready = (await devices(signal)).filter(d =>
        (!platform || d.platform === platform) && d.claim !== 'another session' &&
        ((d.platform === 'ios' && d.kind === 'simulator' && d.state === 'Booted') ||
          (d.platform === 'android' && d.state === 'device')))
      if (!ready.length) throw Error('device_unavailable')
      if (ready.length > 1) throw Error('ambiguous_device')
      return ready[0].udid ?? ready[0].serial ?? ready[0].id
    },
    foreground(signal) {
      return tool('foreground-app', signal)
    },
    async probe(signal) {
      const matches = (await devices(signal)).filter(d => [d.udid, d.serial, d.id].includes(device))
      if (matches.length !== 1) throw Error('device_unavailable')
      const { platform, kind, state } = matches[0]
      return { platform, kind, state, automation: platform === 'android' || (platform === 'ios' && kind === 'simulator') }
    },
    streamUrl(signal) {
      return previewUrl(device, AbortSignal.any([signal, AbortSignal.timeout(15000)]))
    },
    open(app, signal) {
      return tool('launch-app', signal, { bundleId: app })
    },
    async replay(file, signal) {
      const spec = { project_root: process.cwd(), e2e_test_path: resolve(file) }
      const check = await client.callTool('e2e-check', spec, { signal })
      if (check.failure || check.data.problems.length) throw Error('invalid_replay')
      signal.throwIfAborted()
      const run = await client.callTool('e2e-execute', { ...spec, device }, { signal })
      if (typeof run.data?.ok !== 'boolean') throw Error('invalid_replay_result')
      return { ok: run.data.ok && !run.failure && !run.data.shutdownFailed,
        shutdownFailed: !!run.data.shutdownFailed, steps: run.data.steps?.length }
    },
    async tree(signal) {
      const tree = await tool('ui-tree', signal)
      if (tree.schemaVersion !== 1 || !Array.isArray(tree.roots)) throw Error('unsupported_tree')
      const nodes = []
      function visit(n) {
        if (n.hidden || n.covered || n.password) return
        nodes.push({ ...n, kind: n.type ?? n.role })
        n.children.forEach(visit)
      }
      tree.roots.forEach(visit)
      return { nodes, truncated: tree.truncated, source: tree.source, app: tree.foregroundApp, alert: tree.alertVisible }
    },
    async capture(signal) {
      const { image } = await tool('screenshot', signal, { scale: 0.5 })
      return takePng(image, typeof image === 'string' && ownArtifact(image))
    },
    start(signal) {
      return tool('screen-recording-start', signal, { trimStatic: false, showTouches: false, timeLimitSeconds: 60 })
    },
    async stop(signal) {
      const result = await tool('screen-recording-stop', signal)
      return { path: result.video, remove: ownArtifact(result.video), warning: !!result.warning || !!result.trimmedMs }
    },
    async tap({ x, y, width, height }, signal) {
      const result = await tool('gesture-tap', signal, { x: x + width / 2, y: y + height / 2 })
      if (!result.tapped || result.reactivated) throw Error('tap_unconfirmed')
    }
  }
}

// 仅使用 Device 面板为指定设备绑定的入口，不在这里选择或启动设备。
export function panel(binary, dir, device) {
  async function command(signal, ...args) {
    const { stdout } = await execute(binary, [...args, '--json'], {
      cwd: dir, signal, timeout: 30000, maxBuffer: 8 * 1024 * 1024
    })
    const result = JSON.parse(stdout)
    if (!result.success) throw Error('panel_' + args[0] + '_failed')
    return result.data
  }
  return {
    open(app, signal) {
      return command(signal, 'open', app)
    },
    monitor(signal, onFrame) {
      return runnerBurst(command, dir, signal, onFrame)
    },
    async probe(signal) {
      const d = await command(signal, 'appstate')
      if (d.device_udid !== device) throw Error('wrong_device')
      if (d.state !== 'runningForeground') throw Error('not_foreground')
      return { platform: d.platform, state: d.state, automation: d.platform === 'ios' }
    },
    async tree(signal) {
      const d = await command(signal, 'snapshot')
      const { width, height } = d.viewport
      if (!(width > 0 && height > 0)) throw Error('invalid_viewport')
      const nodes = d.nodes.filter(n => !n.password && n.rect).map(n => ({
        ...n, disabled: !n.enabled || n.hittable === false,
        frame: {
          x: n.rect.x / width, y: n.rect.y / height,
          width: n.rect.width / width, height: n.rect.height / height
        }
      }))
      return { nodes, truncated: d.truncated, source: 'panel', app: d.appBundleId,
        alert: d.nodes.some(n => n.kind === 'alert') }
    },
    async capture(signal) {
      const path = join(dir, 'current.png')
      signal.throwIfAborted()
      // 已经下发的截图要等面板写完再删除，取消子进程无法阻止远端稍后写文件。
      await command(AbortSignal.timeout(15000), 'screenshot', '--out', path, '--capture-backend', 'runner')
      return takePng(path, true)
    },
    start(signal) {
      signal.throwIfAborted()
      return command(AbortSignal.timeout(15000), 'record', 'start', join(dir, 'window.mp4'), '--hide-touches')
    },
    async stop(signal) {
      const result = await command(signal, 'record', 'stop', '--hide-touches')
      if (result.telemetryPath) await unlink(result.telemetryPath)
      return { path: result.outPath, remove: true, warning: result.recorder !== 'confirmed' }
    },
    tapAndCapture(ref, signal, onFrame) {
      if (!/^e[0-9]+$/.test(ref)) throw Error('invalid_ref')
      return runnerBurst(command, dir, signal, onFrame, ref)
    },
    tap(_, signal, ref) {
      if (!/^e[0-9]+$/.test(ref)) throw Error('invalid_ref')
      return command(signal, 'press', '@' + ref)
    }
  }
}
