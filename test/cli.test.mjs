import test from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { createServer as createTcpServer } from 'node:net'
import { once } from 'node:events'
import { execFile, spawn } from 'node:child_process'
import { promisify } from 'node:util'
import { mkdtemp, writeFile, readFile, rm } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { tmpdir } from 'node:os'
import { randomUUID } from 'node:crypto'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'

const run = promisify(execFile)
const app = 'org.example.rust'

async function fixture(t) {
  const device = randomUUID()
  const dir = await mkdtemp(join(tmpdir(), 'mobile-rust-'))
  const state = { calls: [], prompts: [], taps: 0 }
  const frame = { x: 0.1, y: 0.1, width: 0.5, height: 0.5 }
  const server = createServer(async (req, res) => {
    if (req.url === '/tools') return res.end(JSON.stringify({ tools: [] }))
    if (req.url === '/preview/simulator-server/' + device) {
      return res.end(JSON.stringify({ udid: state.streamDevice ?? device, streamUrl: state.streamUrl }))
    }
    if (req.url === '/artifacts/screen') {
      const img = new PNG({ width: 48, height: 32 })
      img.data.fill(state.taps ? 230 : 50)
      return res.end(PNG.sync.write(img))
    }
    let body = ''
    for await (const chunk of req) body += chunk
    if (req.url === '/vision') {
      const { messages } = JSON.parse(body)
      state.prompts.push(messages)
      if (state.onModel) await state.onModel()
      const content = messages.length === 1 ? 'tap' : JSON.stringify({ action: state.taps ? 'done' : 'tap', ref: 1 })
      return res.end(JSON.stringify({ choices: [{ message: { content } }] }))
    }
    const method = req.url.split('/').at(-1)
    state.calls.push(method)
    if (method === 'gesture-tap') {
      state.taps++
      if (state.onTap) await state.onTap()
    }
    const root = { identifier: 'go', label: state.taps ? '已打开' : '打开', type: 'button', frame, children: [] }
    const data = {
      'list-devices': { devices: [{ udid: device, kind: 'simulator', platform: 'ios' }] },
      'ui-tree': { schemaVersion: 1, foregroundApp: app, roots: state.roots ? state.roots().map(n => ({ type: 'button', frame, children: [], ...n })) : [root] },
      screenshot: { image: { __argentArtifact: true, id: 'screen', filename: 'screen.png', mimeType: 'image/png' } },
      'gesture-tap': { tapped: true }
    }
    res.end(JSON.stringify({ data: data[method] }))
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const url = 'http://127.0.0.1:' + server.address().port
  const env = { ...process.env, ARGENT_TOOLS_URL: url, ARGENT_AUTH_TOKEN: '',
    VISION_URL: url + '/vision', VISION_MODEL: 'test', VISION_TOKEN: '' }
  const files = new Set()
  t.after(async () => {
    server.close()
    await rm(dir, { recursive: true, force: true })
    for (const id of files) await rm(new URL('../.runs/' + id, import.meta.url), { recursive: true, force: true })
  })
  function track(result) { if (result.id) files.add(result.id); return result }
  async function call(...args) {
    const { stdout } = await run(binary, args, { env, timeout: 15000 })
    return track(JSON.parse(stdout.trim().split('\n').at(-1)))
  }
  const path = join(dir, 'case.json')
  await writeFile(path, JSON.stringify({ version: 1, name: 'watch', app,
    steps: [{ tap: { id: 'go' }, watch: true, expect: [{ label: '已打开' }] }] }))
  return { device, state, call, track, env, path }
}

test('Rust CLI 使用真实 SDK 回环和模型接口，未授权时只发送控件', async t => {
  const { call, device, state } = await fixture(t)
  const result = await call('run', '--device', device, '--app', app, '--task', '打开页面',
    '--planner', 'model', '--allow-ui', '--expect', '已打开')
  assert.equal(result.status, 'pass')
  assert.equal(state.taps, 1)
  assert.deepEqual(state.prompts.map(m => m[1].content.length), [1, 1])
  assert.equal(JSON.parse(state.prompts[1][1].content[0].text).history[0].label, '打开')
})

test('Rust CLI 视觉审批、采样报告和证据来自同一次动作', async t => {
  const { call, device, path, state } = await fixture(t)
  const result = await call('run', '--device', device, '--case', path, '--mode', 'agent', '--allow-crops', '--evidence')
  const report = JSON.parse(await readFile(result.file))
  assert.equal(state.taps, 1)
  assert.equal(report.released, true)
  assert.equal(report.steps[0].process.status, 'pass')
  const image = state.prompts[0][0].content[1].image_url.url.split(',')[1]
  assert.equal(PNG.sync.read(Buffer.from(image, 'base64')).width, 25)
  assert.equal(PNG.sync.read(await readFile(join(dirname(result.file), '1-after.png'))).width, 25)
})

test('Rust CLI 宿主回复必须对应本轮，不接受上一轮编号', async t => {
  const { env, device, track, state } = await fixture(t)
  const child = spawn(binary, ['run', '--device', device, '--app', app, '--task', '打开页面',
    '--planner', 'host', '--allow-ui'], { env, timeout: 10000 })
  const exited = once(child, 'close')
  const replies = []
  for await (const line of createInterface({ input: child.stdout })) {
    const msg = track(JSON.parse(line))
    replies.push(msg)
    if (msg.turn) child.stdin.end('{"turn":0,"action":"tap","ref":1}\n')
  }
  assert.equal((await exited)[0], 3)
  assert.equal(replies[0].turn, 1)
  assert.equal(replies[1].reason, 'wrong_turn')
  assert.equal(state.taps, 0)
})

test('后台任务持有设备锁，停止后释放锁且不会重发点击', async t => {
  const { call, device, path, state, track } = await fixture(t)
  const { id } = await call('submit', '--device', device, '--case', path)
  let progress
  for (let i = 0; i < 100; i++) {
    progress = await call('status', id)
    if (progress.steps[0]?.live?.length) break
    await wait(30)
  }
  assert.equal(progress.status, 'running')
  assert.ok(progress.steps[0].live.length > 0)
  assert.equal(state.taps, 1)
  await assert.rejects(call('run', '--device', device, '--mode', 'probe'), e =>
    track(JSON.parse(e.stdout)).reason === 'device_busy')
  await call('stop', id)
  let report
  for (let i = 0; i < 100; i++) {
    report = await call('status', id)
    if (report.finished) break
    await wait(30)
  }
  assert.equal(report.status, 'stopped')
  assert.equal(report.released, true)
  assert.equal(state.taps, 1)
})

// 通过真实的 TCP / HTTP 连接送入编码帧，覆盖 FFmpeg 和 Rust 之间的管道。
async function feed(t, codec, sample) {
  const raw = codec === 'h264'
  async function encode(color) {
    const { stdout } = await run('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'color=c=' + color + ':size=64x48',
      '-frames:v', '1', '-threads', '1', ...(raw
        ? ['-c:v', 'libx264', '-tune', 'zerolatency', '-g', '1', '-f', 'h264']
        : ['-c:v', 'mjpeg', '-f', 'image2pipe']), 'pipe:1'], { encoding: 'buffer' })
    return raw ? stdout : Buffer.concat([Buffer.from('--BoundaryString\r\nContent-type: image/jpeg\r\nContent-Length: ' +
      stdout.length + '\r\n\r\n'), stdout, Buffer.from('\r\n')])
  }
  const frames = await Promise.all(['black', 'white'].map(encode))
  let connections = 0
  function send(out) {
    connections++
    out.on('error', err => { if (err.code !== 'ECONNRESET' && err.code !== 'EPIPE') throw err })
    const timer = setInterval(() => {
      const i = sample()
      if (i === null) {
        clearInterval(timer)
        out.end()
      } else if (i !== undefined) out.write(frames[i])
    }, 55)
    out.once('close', () => clearInterval(timer))
  }
  const server = raw ? createTcpServer(send) : createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': 'multipart/x-mixed-replace; boundary=--BoundaryString' })
    send(res)
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  t.after(() => {
    server.close()
    assert.equal(connections, 1)
  })
  return (raw ? 'tcp' : 'http') + '://127.0.0.1:' + server.address().port
}

const hasDecoder = await run('ffmpeg', ['-version']).then(() => true, () => false)
const streaming = { skip: !hasDecoder && '需要 FFmpeg' }

test('H.264 流在点击回执等待期间持续采集，保留关键帧和局部证据', streaming, async t => {
  const { call, state, device, path } = await fixture(t)
  state.onTap = () => wait(900)
  const url = await feed(t, 'h264', () => Number(state.taps > 0))
  const result = await call('run', '--device', device, '--case', path, '--stream-url', url, '--evidence')
  const { stream, steps: [step] } = JSON.parse(await readFile(result.file))
  assert.equal(state.calls.includes('screenshot'), false)
  assert.equal(state.taps, 1)
  assert.equal(step.source, 'video-stream')
  assert.equal(step.receipt, 'acknowledged')
  assert.equal(step.process.status, 'pass')
  assert.equal(stream.source, 'h264')
  assert.equal(stream.keyframes, 2)
  assert.equal(stream.buffered, 8)
  assert.ok(step.live.length > 30)
  const transition = step.live.find(f => f.keyframe)
  assert.equal(transition.sourceSeq, stream.latestKeyframe)
  assert.ok(transition.sourceSeq < step.ackSourceSeq)
  assert.equal(stream.recentKeyframes.length, 2)
  const crop = PNG.sync.read(await readFile(join(dirname(result.file), transition.evidence)))
  assert.ok(crop.data[0] > 220 && crop.width < 64)
  assert.ok(step.live.every((f, i) => f.sourceSeq === step.live[0].sourceSeq + i))
  t.diagnostic(JSON.stringify({ stream, samples: step.live.length, transition }))
})

for (const fault of ['stale_target', 'stream_disconnected', 'stream_stalled']) {
  test('MJPEG 推理中遇到 ' + fault + ' 时不点击、不改用截图', streaming, async t => {
    const { call, state, device, track } = await fixture(t)
    let tick = 0
    state.onModel = () => wait(fault === 'stale_target' ? 1000 : 1800)
    const url = await feed(t, 'mpjpeg', () => {
      if (!state.prompts.length) return 0
      if (fault === 'stream_disconnected') return null
      if (fault === 'stream_stalled') return undefined
      return Number(++tick === 2)
    })
    const result = await call('run', '--device', device, '--app', app, '--task', '打开页面',
      '--planner', 'model', '--allow-ui', '--stream-url', url).then(() => assert.fail('意外成功'),
      err => track(JSON.parse(err.stdout)))
    const report = JSON.parse(await readFile(result.file))
    assert.equal(result.reason, fault)
    assert.equal(report.released, true)
    assert.equal(state.calls.includes('screenshot'), false)
    assert.equal(state.prompts.length, 1)
    assert.equal(state.taps, 0)
    if (fault === 'stale_target') {
      assert.equal(report.stream.keyframes, 3)
      assert.ok(report.steps[0].monitored > report.stream.capacity)
    }
  })
}

test('MJPEG 捕捉点击回执前的一帧回退，最终控件正确仍失败', streaming, async t => {
  const { call, state, device, path, track } = await fixture(t)
  let index = 0
  state.onTap = () => wait(900)
  state.onModel = () => wait(400)
  state.streamUrl = await feed(t, 'mpjpeg', () => state.taps ? Number(++index !== 6) : 0)
  const result = await call('run', '--device', device, '--case', path, '--mode', 'agent',
    '--allow-crops', '--live').then(() => assert.fail('漏检回退'), err => track(JSON.parse(err.stdout)))
  const { steps: [step], stream } = JSON.parse(await readFile(result.file))
  assert.equal(result.status, 'fail')
  assert.equal(step.process.reason, 'visual_reverted')
  assert.equal(step.receipt, 'acknowledged')
  assert.equal(stream.keyframes, 4)
  assert.ok(stream.latestKeyframe < step.ackSourceSeq)
  assert.ok(step.monitored > 0)
  assert.equal(state.calls.includes('screenshot'), false)
  assert.equal(state.taps, 1)
  assert.equal(state.prompts.length, 1)
  const crop = state.prompts[0][0].content[1].image_url.url.split(',')[1]
  assert.equal(PNG.sync.read(Buffer.from(crop, 'base64')).width, 33)
  t.diagnostic(JSON.stringify({ stream, monitored: step.monitored, verdict: step.process.reason }))
})

test('Argent 预览设备不匹配时不连接视频、不操作设备', async t => {
  const { call, state, device, path, track } = await fixture(t)
  state.streamDevice = randomUUID()
  const reply = await call('run', '--device', device, '--case', path, '--live')
    .then(() => assert.fail('设备不匹配'), err => track(JSON.parse(err.stdout)))
  assert.equal(reply.reason, 'wrong_stream_device')
  assert.deepEqual(state.calls, ['list-devices'])
})

async function nonzero(f, code, ...args) {
  return f.call('test', ...args).then(() => assert.fail('意外成功'), err => {
    assert.equal(err.code, code, err.stderr || err.stdout)
    return f.track(JSON.parse(err.stdout))
  })
}

test('三份模板都能离线导入，整表校验在连接设备之前完成', async t => {
  const f = await fixture(t)
  for (const type of ['xlsx', 'csv', 'md']) {
    assert.deepEqual(await f.call('test', 'examples/suite.' + type, '--check'), { valid: true, cases: 3 })
  }
  const file = f.path + '.csv'
  for (const [row, expected] of [
    ['A,打开详情,详情,无', 'duplicate_id_case_2'],
    ['B,随意操作,详情,无', 'invalid_task_case_2'],
    ['B,点击详情,详情,未知', 'unknown_visual_case_2']
  ]) {
    await writeFile(file, '\uFEFFid,task,expect,visual\nA,"点击打开,确认详情",详情,无\n' + row)
    const result = await nonzero(f, 3, file, '--device', f.device, '--app', app)
    assert.equal(result.reason, expected)
  }
  assert.deepEqual(f.state.calls, [])
})

test('Excel 模板共用设备，视觉检查后自动返回，显式恢复两次再执行末行', async t => {
  const { call, state, device } = await fixture(t)
  const home = [{ identifier: 'general', label: '通用' }]
  const back = { identifier: 'BackButton', label: '返回' }
  const general = [back, { identifier: 'About', label: '关于本机' }]
  const about = [back, { identifier: 'version', label: 'iOS版本：26.5', type: 'text' }]
  state.roots = () => [home, general, home, general, about, general, home][state.taps]
  const out = await call('test', 'examples/suite.xlsx', '--device', device, '--app', app)
  assert.equal(out.summary.pass, 3)
  assert.equal(state.taps, 6)
  assert.equal(state.calls.filter(m => m === 'list-devices').length, 1)
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].steps[0].process.status, 'pass')
  assert.ok(data.cases.every(row => row.recovery.status === 'pass'))
  assert.equal(data.released, true)
  assert.ok(!(await readFile(out.html, 'utf8')).includes('26.5'))
})

test('CSV 断言失败后恢复，继续执行下一行，报告转义文本', async t => {
  const f = await fixture(t)
  f.state.roots = () => f.state.taps % 2 ? [{ label: '返回' }] : [{ label: '打开', selected: true }]
  const path = f.path + '.csv'
  await writeFile(path, 'id,task,expect\n<script>,点击打开,不存在\nB,确认打开,打开处于选中状态\n')
  const out = await nonzero(f, 1, path, '--device', f.device, '--app', app)
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].reason, 'expected_result_missing')
  assert.equal(data.cases[1].status, 'pass')
  assert.equal(f.state.taps, 2)
  assert.equal(out.summary.fail, 1)
  const html = await readFile(out.html, 'utf8')
  assert.ok(html.includes('&lt;script&gt;') && !html.includes('<script>'))
})

test('Markdown 模型模式无法恢复初始页时终止且标出未运行行', async t => {
  const f = await fixture(t)
  const path = f.path + '.md'
  await writeFile(path, '# 测试\n| 用例编号 | 测试目标 | 预期结果 |\n|---|---|---|\n| A | 帮我去详情页 | 已打开 |\n| B | 回首页 | 打开 |\n')
  const out = await nonzero(f, 3, path, '--device', f.device, '--app', app, '--planner', 'model', '--allow-ui')
  assert.equal(out.reason, 'recovery_failed')
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].recovery.reason, 'target_not_found')
  assert.equal(data.cases[0].testStatus, 'pass')
  assert.equal(out.summary.error, 1)
  assert.equal(data.cases[1].status, 'skipped')
  assert.equal(f.state.taps, 1)
  assert.equal(f.state.prompts.length, 2)
})

for (const [visual, reason] of [['无回退', 'visual_reverted'], ['无白屏', 'white_screen']]) {
  test('实时测试集保存失败帧并恢复，检查' + visual, streaming, async t => {
    const f = await fixture(t)
    const path = f.path + '.csv'
    await writeFile(path, 'id,task,expect,visual\nA,点击打开,返回,' + visual + '\nB,确认打开,打开,无\n')
    f.state.roots = () => f.state.taps % 2 ? [{ label: '返回' }] : [{ label: '打开' }]
    let index = 0
    f.state.streamUrl = await feed(t, 'mpjpeg', () => f.state.taps === 1 ? Number(++index !== 5) : 0)
    const out = await nonzero(f, 1, path, '--device', f.device, '--app', app, '--live', '--evidence')
    const report = JSON.parse(await readFile(out.file))
    assert.equal(report.cases[0].reason, reason)
    assert.equal(report.cases[1].status, 'pass')
    assert.equal(f.state.calls.includes('screenshot'), false)
    const image = PNG.sync.read(await readFile(join(dirname(out.file), 'case-1', report.cases[0].steps[0].evidence)))
    assert.equal(image.width, 33)
    assert.equal(image.data[0] > 220, visual === '无白屏')
  })
}

test('没有采样的视觉用例需要复核，选中断言独立判断', async t => {
  const f = await fixture(t)
  const path = f.path + '.csv'
  await writeFile(path, 'id,task,expect,visual\nA,确认打开,打开,无回退\n')
  const result = await nonzero(f, 2, path, '--device', f.device, '--app', app)
  assert.equal(result.summary.review, 1)
  await writeFile(path, 'id,task,expect\nB,确认打开,打开处于选中状态\n')
  const failed = await nonzero(f, 1, path, '--device', f.device, '--app', app)
  assert.equal(failed.summary.fail, 1)
  assert.equal(f.state.taps, 0)
})
