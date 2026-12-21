import { execFile, spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdir, readFile, rename, rm } from 'node:fs/promises'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { promisify } from 'node:util'

export const isPhone = d => d.platform === 'ios' && d.kind === 'device'
const wired = d => d.state === 'connected' && d.transportType === 'wired' && !/^iPad/.test(d.model)
const normalize = name => name.replaceAll('’', "'").toLowerCase()
const execute = promisify(execFile)
const assets = fileURLToPath(new URL('../assets/ios-screen-stream/', import.meta.resolve('@swmansion/argent/dist/cli')))
const sourceFile = join(assets, 'ios-screen-stream.swift')
const infoPlist = join(assets, 'Info.plist')

// 0.38 的真机 describe(raw) 是带缩进的文本。限定来源、字段和坐标格式，
// 不把简版中心点、键盘、输入域或不完整快照交给执行器。
const header = 'Source: xcuitest-runner | Mode: nested | Frame: (x,y,w,h) [0,1]'
const row = /^( +)(\w+)(?: (.*?))? \(([\d.]+),([\d.]+),([\d.]+),([\d.]+)\)$/
const unescapeText = s => s?.replace(/\\([nrt\\])/g, (_, c) => ({ n: '\n', r: '\r', t: '\t', '\\': '\\' })[c])

export function phoneTree(data) {
  if (data.source !== 'xcuitest-runner' || !data.bundleId || typeof data.description !== 'string') {
    throw Error('invalid_ios_description')
  }
  if (data.stale || data.partial || data.hint || data.should_restart) throw Error('incomplete_ios_snapshot')
  const [source, root, ...lines] = data.description.split('\n')
  if (source !== header || !/^ROOT \w+ \(0,0,1,1\)$/.test(root)) throw Error('invalid_ios_description')
  const nodes = []
  let hiddenIndent = Infinity
  for (const line of lines) {
    const match = row.exec(line)
    if (!match) throw Error('invalid_ios_description')
    const [, pad, role, details = '', ...coords] = match
    if (pad.length > hiddenIndent) continue
    hiddenIndent = Infinity
    if (role === 'Alert' || role === 'Sheet') throw Error('alert_present')
    const editable = /TextField|TextView|SearchField/.test(role)
    if (/Secure|Keyboard/.test(role) || /\[[^\]]*password[^\]]*\]$/.test(details)) {
      hiddenIndent = pad.length
      continue
    }
    if (editable) hiddenIndent = pad.length
    const flags = /(?:^| )\[([\w,-]+)\]$/.exec(details)
    const attrs = flags ? details.slice(0, flags.index) : details
    const states = flags ? flags[1].split(',') : []
    const fields = {}
    for (const part of attrs ? attrs.split(/(?<=") (?=(?:id|value|hint)=")/) : []) {
      const field = /^(?:(id|value|hint)=)?"(.*)"$/.exec(part)
      if (!field || Object.hasOwn(fields, field[1] ?? 'label')) throw Error('invalid_ios_description')
      fields[field[1] ?? 'label'] = unescapeText(field[2])
    }
    const [x, y, width, height] = coords.map(Number)
    if (![x, y, width, height].every(v => v >= 0 && v <= 1) || x + width > 1.001 || y + height > 1.001) {
      throw Error('invalid_bounds')
    }
    if (!width || !height || x === 1 || y === 1) continue
    if (editable && (!fields.id || /密码|验证码|password|passcode/i.test(details))) continue
    nodes.push({
      ...(editable ? { editable: true, focused: states.includes('focused') } : {}),
      role, kind: role.replace(/^AX/, ''), identifier: fields.id, label: editable ? undefined : fields.label, value: editable ? undefined : fields.value,
      selected: states.includes('selected'), disabled: states.includes('disabled'),
      frame: { x, y, width: Math.min(width, 1 - x), height: Math.min(height, 1 - y) }
    })
  }
  if (!nodes.length) throw Error('incomplete_ios_snapshot')
  return { nodes, app: data.bundleId, source: data.source }
}

// 直接使用锁定版本提供的 AVFoundation 采集程序，与 Argent 按相同的源码摘要查找缓存。
export async function helperPath(home = process.env.ARGENT_HOME_DIR || join(homedir(), '.argent')) {
  const digest = createHash('sha256').update(await readFile(sourceFile)).update(await readFile(infoPlist))
    .digest('hex').slice(0, 16)
  return join(home, 'ios-screen-stream', digest, 'ios-screen-stream')
}

async function helper(signal) {
  const binary = await helperPath()
  if (existsSync(binary)) return binary
  if (process.platform !== 'darwin') throw Error('ios_macos_required')
  await mkdir(dirname(binary), { recursive: true })
  const staging = binary + '.' + process.pid
  try {
    await execute('xcrun', ['swiftc', '-O', sourceFile, '-o', staging,
      '-Xlinker', '-sectcreate', '-Xlinker', '__TEXT', '-Xlinker', '__info_plist', '-Xlinker', infoPlist],
    { signal, timeout: 180000 })
    await execute('codesign', ['-s', '-', '-f', '-i', 'com.swmansion.argent.ios-screen-stream', staging],
      { signal, timeout: 30000 })
    await rename(staging, binary)
    return binary
  } catch {
    throw Error('ios_capture_build_failed')
  } finally {
    await rm(staging, { force: true })
  }
}

export function phoneAvailability(phone, devices) {
  const unavailable = /^iPad/.test(phone.model) ? 'ios_iphone_required'
    : !wired(phone) ? 'ios_usb_required'
    : phone.claim === 'another session' ? 'DEVICE_IN_USE' : undefined
  const ambiguous = !phone.name || devices.some(d => d !== phone && isPhone(d) && wired(d) && d.name &&
    normalize(d.name) === normalize(phone.name))
  return {
    unavailable,
    streamError: unavailable ?? (ambiguous ? 'ambiguous_ios_screen' : undefined),
    automationError: unavailable ?? (phone.developerModeEnabled === false ? 'ios_developer_mode_required' : undefined)
  }
}

export async function startPhoneStream(phone, signal) {
  const binary = await helper(signal)
  signal.throwIfAborted()
  const child = spawn(binary, ['--name', phone.name], { stdio: ['pipe', 'pipe', 'ignore'] })
  const exited = new Promise(resolve => child.once('close', resolve))
  const lines = createInterface({ input: child.stdout })
  child.once('error', () => lines.close())
  const close = async () => {
    child.stdin.end()
    child.kill('SIGTERM')
    const timer = setTimeout(() => child.kill('SIGKILL'), 2000)
    try { await exited } finally { clearTimeout(timer) }
  }
  const startup = AbortSignal.any([signal, AbortSignal.timeout(145000)])
  const cancel = () => lines.close()
  startup.addEventListener('abort', cancel, { once: true })
  try {
    for await (const line of lines) {
      const event = JSON.parse(line)
      if (event.event === 'awaiting_permission') continue
      if (event.event === 'error') throw Error('ios_' + event.code)
      if (event.event !== 'ready' || !Number.isInteger(event.port) || event.port < 1 || event.port > 65535) {
        throw Error('ios_capture_start_failed')
      }
      // 上游在名称不匹配时可能返回唯一的另一台手机。核对后才能读取首帧。
      if (typeof event.device !== 'string' || normalize(event.device) !== normalize(phone.name)) {
        throw Error('wrong_stream_device')
      }
      return { url: 'http://127.0.0.1:' + event.port + '/', close }
    }
    throw Error(startup.aborted ? 'ios_capture_timeout' : 'ios_capture_start_failed')
  } catch (error) {
    await close()
    throw error
  } finally {
    startup.removeEventListener('abort', cancel)
    lines.close()
  }
}
