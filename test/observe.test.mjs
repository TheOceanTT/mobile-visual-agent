import test from 'node:test'
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { spawn } from 'node:child_process'
import { readFile } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { binary } from '../cli.mjs'
import { run, fixture } from './support/cli.mjs'
import { feed, streaming, observeResult, observeReply } from './support/stream.mjs'

test('observe 未授权、无视频源或区域无效时不连接设备或模型', async t => {
  const f = await fixture(t)
  assert.equal((await observeResult(f, 3, '--device', f.device, '--live')).reason, 'screen_permission_required')
  assert.equal((await observeResult(f, 3, '--allow-screen')).reason, 'stream_required')
  assert.equal((await observeResult(f, 3, '--region', '0,0,2,1', '--allow-screen')).reason, 'invalid_command')
  assert.deepEqual(f.state.calls, [])
  assert.deepEqual(f.state.prompts, [])
})

test('observe 等待模型时保留一帧闪烁，采集结束后提交尾窗且只上传选区', streaming, async t => {
  const f = await fixture(t)
  const { state } = f
  let during = 0
  let firstDone = false
  let overlap = false
  const url = await feed(t, 'mpjpeg', () => state.prompts.length ? Number(++during === 3) : 0)
  state.onModel = async () => {
    if (state.prompts.length === 1) {
      await wait(1300)
      firstDone = true
    } else if (!firstDone) overlap = true
  }
  state.observe = content => {
    return observeReply(content, state.prompts.length === 1 ? 'idle' : 'flicker')
  }
  const out = await observeResult(f, 1, '--allow-screen', '--stream-url', url,
    '--region', '0.25,0,0.5,0.5', '--evidence')
  const report = JSON.parse(await readFile(out.file))
  assert.deepEqual(state.calls, [])
  assert.equal(overlap, false)
  assert.equal(out.summary.findings[0].finding, 'flicker')
  assert.equal(report.released, true)
  assert.equal(report.status, 'fail')
  assert.equal(out.summary.requests, 2)
  assert.equal(out.summary.anomalies, 1)
  assert.equal(out.summary.changedFrames, 2)
  assert.ok(report.samples.every((s, i) => s.seq === i + 1))
  const content = state.prompts[1][1].content
  const { task, previous, window } = JSON.parse(content[0].text)
  assert.equal(task, '检查流式输出是否持续居底')
  assert.equal(previous.finding, 'idle')
  assert.equal(window.frames[0], report.windows[0].frames.at(-1))
  assert.ok(window.frames.length <= 6)
  const values = []
  for (const [i, seq] of window.frames.entries()) {
    const sample = JSON.parse(content[1 + i * 2].text)
    assert.deepEqual(sample, report.samples[seq - 1])
    const bytes = Buffer.from(content[2 + i * 2].image_url.url.split(',')[1], 'base64')
    assert.deepEqual(bytes, await readFile(join(dirname(out.file), 'frame-' + seq + '.png')))
    const image = PNG.sync.read(bytes)
    assert.deepEqual([image.width, image.height], [32, 24])
    values.push(image.data[0] > 200)
  }
  const flash = window.frames[values.indexOf(true)]
  assert.equal(report.samples[flash].reverted, true)
  assert.ok(report.samples.at(-1).seq - flash > report.stream.capacity)
  assert.equal(values[0], false)
  assert.equal(values.at(-1), false)
  assert.ok(!JSON.stringify(report).includes(task))
  const html = await readFile(out.html, 'utf8')
  assert.ok(html.includes('id="frame-' + flash + '"'))
  assert.ok(!html.includes('data:video/mp4;base64,'))
  assert.ok(!html.includes(task))
  t.diagnostic(JSON.stringify({ summary: out.summary, frames: window.frames, flash }))
})

test('observe 静止画面即使模型说正常也需复核，自动发现只探测设备', streaming, async t => {
  const f = await fixture(t)
  f.state.streamUrl = await feed(t, 'mpjpeg', () => 0)
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 2, '--allow-screen', '--live', '--device', f.device)
  assert.equal(out.reason, 'no_observed_activity')
  const html = await readFile(out.html, 'utf8')
  assert.ok(!html.includes('base64,'))
  assert.ok(html.includes('no_observed_activity'))
  assert.equal(out.summary.requests, 1)
  assert.deepEqual(f.state.calls, ['list-devices'])
})

test('observe 拒绝不属于本窗口的结论，断开视频并释放锁', streaming, async t => {
  const f = await fixture(t)
  const url = await feed(t, 'h264', () => 0)
  f.state.observe = () => ({ finding: 'normal', fromSeq: 1, toSeq: 999 })
  const out = await observeResult(f, 3, '--allow-screen', '--stream-url', url)
  assert.equal(out.reason, 'invalid_observation_range')
  assert.equal(JSON.parse(await readFile(out.file)).released, true)
  assert.equal(f.state.prompts.length, 1)
})

test('observe 真实 H.264 变化提交跨窗口轨迹，正常结论不保存图片', streaming, async t => {
  const f = await fixture(t)
  let index = 0
  const url = await feed(t, 'h264', () => Number(++index > 6))
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 0, '--stream-url', url, '--allow-screen')
  assert.equal(out.status, 'pass')
  const report = JSON.parse(await readFile(out.file))
  assert.ok(report.windows.every(w => !w.evidence))
  const first = JSON.parse(f.state.prompts[0][1].content[0].text)
  assert.ok(first.trajectory.length <= 16)
  assert.equal(first.trajectory.reduce((n, x) => n + x.changes, 0), 1)
  assert.equal(out.summary.changedFrames, 1)
  assert.equal(report.stream.source, 'h264')
  await assert.rejects(readFile(join(dirname(out.file), 'frame-1.png')), { code: 'ENOENT' })
})

test('observe 采样空洞覆盖模型的正常判断', streaming, async t => {
  const f = await fixture(t)
  let index = 0
  const url = await feed(t, 'mpjpeg', () => {
    index++
    if (index > 8 && index < 16) return undefined
    return Number(index > 6)
  })
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 2, '--stream-url', url, '--allow-screen')
  assert.equal(out.reason, 'sampling_gap')
  assert.ok(out.summary.maxGapMs > 250)
})

test('observe 在模型等待期间断流，不能补截图或输出成功', streaming, async t => {
  const f = await fixture(t)
  const url = await feed(t, 'mpjpeg', () => f.state.prompts.length ? null : 0)
  f.state.onModel = async () => wait(700)
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 3, '--stream-url', url, '--allow-screen')
  assert.equal(out.reason, 'stream_disconnected')
  assert.equal(f.state.prompts.length, 1)
  assert.deepEqual(f.state.calls, [])
})

test('observe 连续观察时上一轮异常不会被后续正常结果覆盖', streaming, async t => {
  const f = await fixture(t)
  let i = 0
  const url = await feed(t, 'mpjpeg', () => Number(++i >= 6 && i < 26))
  f.state.observe = content => observeReply(content, f.state.prompts.length === 1 ? 'jump' : 'normal')
  const out = await f.call('observe', '--task', '检查跳动', '--seconds', '4', '--allow-screen',
    '--stream-url', url).then(() => assert.fail('覆盖前轮异常'), err => f.track(JSON.parse(err.stdout)))
  assert.equal(out.status, 'fail')
  assert.equal(out.summary.anomalies, 1)
  const report = JSON.parse(await readFile(out.file))
  assert.ok(report.windows.length >= 2)
  assert.equal(report.windows[0].result.finding, 'jump')
  assert.equal(report.windows.at(-1).result.finding, 'normal')
  assert.equal(report.windows[1].frames[0], report.windows[0].frames.at(-1))
  assert.ok(report.windows[1].endMs < 3000)
  assert.equal(out.summary.resumptions, 1)
})

test('observe 停止时取消等待中的模型请求并释放锁', streaming, async t => {
  const f = await fixture(t)
  const url = await feed(t, 'mpjpeg', () => 0)
  let release
  const blocked = new Promise(resolve => { release = resolve })
  f.state.onModel = () => blocked
  f.state.observe = content => observeReply(content, 'normal')
  const proc = spawn(binary, ['observe', '--task', '检查滚动', '--allow-screen', '--stream-url', url],
    { env: f.env, timeout: 10000 })
  const exited = once(proc, 'close')
  const output = []
  proc.stdout.on('data', chunk => output.push(chunk))
  try {
    const [line] = await once(createInterface({ input: proc.stderr }), 'line')
    const id = line.split(' ').at(-1)
    f.track({ id })
    for (let i = 0; i < 100 && !f.state.prompts.length; i++) await wait(30)
    assert.equal(f.state.prompts.length, 1)
    assert.equal((await f.call('stop', id)).stopRequested, true)
    assert.equal((await exited)[0], 4)
    const report = JSON.parse(await readFile(JSON.parse(Buffer.concat(output)).file))
    assert.equal(report.status, 'stopped')
    assert.equal(report.released, true)
    assert.equal(f.state.prompts.length, 1)
  } finally {
    release()
  }
})

test('观察报告内嵌无声选区录像，按真实时间回放，保留独立 JSON', streaming, async t => {
  const f = await fixture(t)
  let i = 0
  const url = await feed(t, 'mpjpeg', () => Number(++i > 10))
  f.state.observe = content => observeReply(content, 'normal')
  const out = await observeResult(f, 0, '--stream-url', url, '--allow-screen',
    '--region', '0,0.25,0.5,0.5', '--video')
  const report = JSON.parse(await readFile(out.file))
  const html = await readFile(out.html, 'utf8')
  assert.equal(report.video, 'observation.mp4')
  assert.ok(!html.includes('data:image/png;base64,'))
  const b64 = html.match(/data:video\/mp4;base64,([^<]+)/)[1]
  const path = join(dirname(out.file), report.video)
  assert.deepEqual(Buffer.from(b64, 'base64'), await readFile(path))
  const { stdout } = await run('ffprobe', ['-v', 'error', '-show_streams', '-of', 'json', path])
  const { streams } = JSON.parse(stdout)
  assert.equal(streams.length, 1)
  const [video] = streams
  assert.deepEqual([video.width, video.height, video.codec_name], [32, 24, 'h264'])
  assert.equal(Number(video.duration), 2)
  const { stdout: pixels } = await run('ffmpeg', ['-loglevel', 'error', '-i', path, '-vf', 'scale=1:1',
    '-pix_fmt', 'gray', '-f', 'rawvideo', '-'], { encoding: 'buffer' })
  const transition = report.samples.find(s => s.changedPpm > 0)
  assert.ok(Math.abs(pixels.findIndex(v => v > 128) * 1000 / 30 - transition.ms) <= 34)
  const data = JSON.parse(html.match(/<script id="data"[^>]*>([^<]*)<\/script>/)[1])
  assert.deepEqual(data.samples, report.samples)
  assert.equal(data.status, 'pass')
})

test('单帧闪回在首秒基线之前立即送检', streaming, async t => {
  const f=await fixture(t)
  let n=0
  const url=await feed(t,'mpjpeg',()=>Number(++n===5))
  f.state.observe=content=>observeReply(content,'flicker')
  const out=await observeResult(f,1,'--allow-screen','--stream-url',url)
  const report=JSON.parse(await readFile(out.file))
  const w=report.windows[0]
  assert.equal(w.trigger,'event')
  assert.ok(w.endMs<1000)
  assert.equal(w.frames.at(-1),w.eventFrames[0])
  assert.ok(w.frames.includes(w.eventFrames[0]-1))
})

test('连续闪回触发限频后，停帧期间仍会提交下一组异常', streaming, async t => {
  const f=await fixture(t)
  let index=0
  const sent=[]
  const url=await feed(t,'mpjpeg',()=>{
    index++
    if(index>9 && index<19)return undefined
    return Number(index===5 || index===7)
  })
  f.state.observe=content=>{
    sent.push(index)
    return observeReply(content,'flicker')
  }
  const out=await observeResult(f,1,'--allow-screen','--stream-url',url)
  const report=JSON.parse(await readFile(out.file))
  assert.equal(report.windows[1].trigger,'event')
  assert.ok(sent[1]>9 && sent[1]<19,JSON.stringify(sent))
  assert.equal(out.reason,'visual_anomaly')
})
