import test from 'node:test'
import assert from 'node:assert/strict'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { mkdtemp, readdir, rm, writeFile } from 'node:fs/promises'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { crop } from '../src/pixels.mjs'
import { runnerBurst, watchTransition } from '../src/frames.mjs'

const rect = { x: 0.25, y: 0.25, width: 0.5, height: 0.5 }
function screen(color) {
  const png = new PNG({ width: 32, height: 48 })
  png.data.fill(color)
  return PNG.sync.write(png)
}

const old = screen(50)
const selected = screen(230)
async function measure({ revert, omit, delayed, count = 22 } = {}) {
  const report = {}
  const watch = watchTransition(crop(PNG.sync.read(old), rect), rect, report)
  const start = performance.timeOrigin + performance.now() - 3000
  for (let i = 0; i < count; i++) {
    if (!omit?.includes(i)) await watch.receive(i === revert ? old : selected, start + i * 100)
  }
  if (!delayed) for (const frame of report.live) frame.decodedMs = frame.ms + 20
  return watch.finish(crop(PNG.sync.read(selected), rect), 250)
}

test('连续原图通过，保留相同画面的独立采集时间', async () => {
  const result = await measure()
  assert.equal(result.status, 'pass')
  assert.equal(result.samples.length, 21)
  assert.equal(result.largestGap, 100)
})

test('仅一帧恢复旧标签，最终选中也必须失败', async () => {
  const result = await measure({ revert: 9 })
  assert.equal(result.status, 'fail')
  assert.equal(result.firstDifference, 10)
})

test('中间断帧、窗口过短和批次结束后才交付的截图都不能通过', async () => {
  assert.equal((await measure({ omit: [6, 7] })).reason, 'sampling_gap')
  assert.equal((await measure({ count: 20 })).reason, 'short_stream')
  assert.equal((await measure({ delayed: true })).reason, 'delivery_gap')
})

test('批次尚未返回时逐张消费，只使用完整 PNG，清理所有临时文件', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'mobile-burst-'))
  t.after(() => rm(dir, { recursive: true, force: true }))
  let count = 0
  const command = async (_, ...args) => {
    const steps = JSON.parse(args.at(-1))
    assert.deepEqual(steps.shift(), { command: 'press', input: { ref: '@e19' } })
    const [first, ...others] = steps
    await writeFile(first.input.out, selected.subarray(0, -5))
    await wait(20)
    assert.equal(count, 0)
    await writeFile(first.input.out, selected)
    for (let i = 0; i < 50 && !count; i++) await wait(5)
    assert.equal(count, 1)
    for (const { input } of others) await writeFile(input.out, selected)
    return { executed: steps.length + 1, results: Array(steps.length + 1).fill({ ok: true }) }
  }
  await runnerBurst(command, dir, AbortSignal.timeout(1500), bytes => {
    assert.deepEqual(bytes, selected)
    count++
  }, 'e19')
  assert.equal(count, 24)
  assert.deepEqual(await readdir(dir), [])
})

test('中断读帧时等已提交的批次收尾，不遗留整屏截图', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'mobile-stop-'))
  t.after(() => rm(dir, { recursive: true, force: true }))
  const controller = new AbortController()
  const command = async (_, ...args) => {
    const steps = JSON.parse(args.at(-1))
    assert.ok(steps.every(step => step.command === 'screenshot'))
    controller.abort()
    await wait(15)
    await writeFile(steps[0].input.out, selected)
    return { executed: steps.length, results: steps.map(() => ({ ok: true })) }
  }
  await assert.rejects(runnerBurst(command, dir, controller.signal, assert.fail), { name: 'AbortError' })
  assert.deepEqual(await readdir(dir), [])
})
