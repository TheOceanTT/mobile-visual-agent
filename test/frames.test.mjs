import test from 'node:test'
import assert from 'node:assert/strict'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { mkdtemp, readdir, rm, writeFile } from 'node:fs/promises'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { runnerBurst } from '../src/driver/frames.mjs'

function screen(color) {
  const png = new PNG({ width: 32, height: 48 })
  png.data.fill(color)
  return PNG.sync.write(png)
}

const selected = screen(230)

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
