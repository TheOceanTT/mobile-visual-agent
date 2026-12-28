import { androidWindow } from './window.mjs'
import { isPhone, phoneAvailability, phoneTree, startPhoneStream } from './iphone.mjs'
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
  let needsRelease = false
  let phone, stream, availability, platformName
  async function describePhone(signal) {
    if (availability.automationError) throw Error(availability.automationError)
    return phoneTree(await tool('describe', signal, { raw: true }))
  }
  async function tool(name, signal, args = {}) {
    signal.throwIfAborted()
    // 请求取消或失败时，服务端可能已经取得设备锁。
    needsRelease = true
    const result = await client.callTool(name, { udid: device, ...args }, { signal })
    if (result.failure || result.data == null) throw Error('argent_' + name + '_failed')
    return result.data
  }
  async function devices(signal) {
    const { data, failure } = await client.callTool('list-devices', {}, { signal })
    if (failure || !Array.isArray(data?.devices)) throw Error('device_list_failed')
    return data.devices
  }
  async function candidates({ platform, live, automation }, signal) {
    const listed = await devices(signal)
    const ready = []
    let reason
    for (const d of listed) {
      const phone = isPhone(d)
      const simulator = d.platform === 'ios' && d.kind === 'simulator' && d.state === 'Booted'
      const android = d.platform === 'android' && d.state === 'device'
      if (!phone && !simulator && !android) continue
      const targets = [d.platform]
      if (phone) targets.push('iphone', 'physical')
      if (simulator) targets.push('ios-simulator')
      if (android && d.kind === 'device') targets.push('physical')
      if (platform && !targets.includes(platform)) continue
      if (d.claim === 'another session') {
        reason ??= 'DEVICE_IN_USE'
        continue
      }
      if (phone) {
        const { unavailable, streamError, automationError } = phoneAvailability(d, listed)
        const blocked = unavailable || (live && streamError) || (automation && automationError)
        if (blocked) {
          reason ??= blocked
          continue
        }
      }
      const id = d.udid ?? d.serial ?? d.id
      if (typeof id !== 'string' || !id.trim()) throw Error('device_list_failed')
      const type = phone ? 'iPhone 真机' : simulator ? 'iOS 模拟器'
        : d.kind === 'emulator' ? 'Android 模拟器' : 'Android 设备'
      const name = d.name || d.avdName || d.model
      const label = [type, name, id.slice(-6)].filter(Boolean).join(' · ').replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, '')
      ready.push({ id, label })
    }
    if (!ready.length) throw Error(reason ?? 'device_unavailable')
    return ready
  }
  return {
    async release(signal) {
      if (stream) {
        await stream.close()
        stream = undefined
      }
      if (!needsRelease) return 'not_used'
      const { data, failure } = await client.callTool('release-device', { udid: device }, { signal })
      if (failure || !Array.isArray(data?.released)) throw Error('argent_release_failed')
      needsRelease = false
      return data.released.length ? 'released' : 'not_held'
    },
    candidates,
    async discover(platform, signal) {
      const ready = await candidates({ platform, automation: true }, signal)
      if (ready.length > 1) throw Error('ambiguous_device')
      return ready[0].id
    },
    async visualForeground(signal) {
      if (platformName === 'android') return androidWindow(device, signal)
      if (platformName !== 'ios' || phone) throw Error('visual_foreground_unsupported')
      return tool('foreground-app', signal)
    },
    async foreground(signal) {
      if (phone) return { bundleId: (await describePhone(signal)).app }
      return tool('foreground-app', signal)
    },
    async probe(signal) {
      const listed = await devices(signal)
      const matches = listed.filter(d => [d.udid, d.serial, d.id].includes(device))
      if (matches.length !== 1) throw Error('device_unavailable')
      const [target] = matches
      const { platform, kind, state } = target
      platformName = platform
      phone = isPhone(target) ? target : undefined
      if (phone) {
        availability = phoneAvailability(phone, listed)
        const { streamError, automationError } = availability
        return { platform, kind, state, transport: target.transportType,
          automation: !automationError, automationError, live: !streamError }
      }
      return { platform, kind, state, automation: platform === 'android' || (platform === 'ios' && kind === 'simulator') }
    },
    async streamUrl(signal) {
      if (phone) {
        if (availability.streamError) throw Error(availability.streamError)
        stream ??= await startPhoneStream(phone, signal)
        return stream.url
      }
      return previewUrl(device, AbortSignal.any([signal, AbortSignal.timeout(15000)]))
    },
    async open(app, signal) {
      if (phone) {
        if (availability.automationError) throw Error(availability.automationError)
        if (!/^[a-zA-Z0-9_][a-zA-Z0-9._-]+$/.test(app)) throw Error('invalid_app')
      }
      const result = await tool('launch-app', signal, { bundleId: app })
      if (phone && (!result.launched || result.bundleId !== app)) throw Error('ios_app_not_registered')
      return result
    },
    async replay(file, signal) {
      const spec = { project_root: process.cwd(), e2e_test_path: resolve(file) }
      const check = await client.callTool('e2e-check', spec, { signal })
      if (check.failure || check.data.problems.length) throw Error('invalid_replay')
      signal.throwIfAborted()
      needsRelease = true
      const run = await client.callTool('e2e-execute', { ...spec, device }, { signal })
      if (typeof run.data?.ok !== 'boolean') throw Error('invalid_replay_result')
      return { ok: run.data.ok && !run.failure && !run.data.shutdownFailed,
        shutdownFailed: !!run.data.shutdownFailed, steps: run.data.steps?.length }
    },
    async tree(signal) {
      if (phone) return describePhone(signal)
      const tree = await tool('ui-tree', signal)
      if (tree.schemaVersion !== 1 || !Array.isArray(tree.roots)) throw Error('unsupported_tree')
      const nodes = []
      function visit(n) {
        if (n.hidden || n.covered || n.password) return
        const kind = n.type ?? n.role
        if (n.editable || kind?.endsWith('EditText')) {
          nodes.push({ kind, role: n.role, identifier: n.identifier, frame: n.frame, disabled: n.disabled,
            editable: true, focused: !!n.focused })
          return
        }
        nodes.push({ ...n, kind })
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
    async perform({ action, direction, text }, { x, y, width, height }, signal) {
      if (action === 'type') {
        const result = await tool('keyboard', signal, { text })
        if (result.typed !== text || result.reactivated) throw Error('input_unconfirmed')
        return
      }
      const cx = x + width / 2, cy = y + height / 2
      if (action === 'longPress') {
        const result = await tool('gesture-custom', signal, { events: [
          { type: 'Down', x: cx, y: cy, delayMs: 0 }, { type: 'Up', x: cx, y: cy, delayMs: 800 }
        ] })
        if (result.events !== 2 || result.held || result.reactivated) throw Error('long_press_unconfirmed')
        return
      }
      if (action !== 'swipe' && action !== 'scroll') throw Error('unsupported_action')
      const [dx, dy] = { up: [0, -1], down: [0, 1], left: [-1, 0], right: [1, 0] }[direction]
      const result = await tool('gesture-swipe', signal, {
        fromX: cx - dx * width * 0.3, fromY: cy - dy * height * 0.3,
        toX: cx + dx * width * 0.3, toY: cy + dy * height * 0.3,
        durationMs: 350, momentum: action === 'swipe'
      })
      if (!result.swiped || result.reactivated) throw Error('swipe_unconfirmed')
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
