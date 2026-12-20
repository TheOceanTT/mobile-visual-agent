import { mkdtemp, readFile, rm, stat } from 'node:fs/promises'
import { join } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import { PNG } from 'pngjs'
import { crop, difference, fingerprint, assess } from './pixels.mjs'

const windowMs = 2000
const pngEnd = Buffer.from('0000000049454e44ae426082', 'hex')

// 本地面板逐张写入原图。只消费带完整 IEND 的文件，PNG 解码还会校验 CRC。
async function readFrame(path) {
  try {
    const bytes = await readFile(path)
    if (!bytes.subarray(-12).equals(pngEnd)) return
    return { bytes, written: (await stat(path)).mtimeMs }
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
  }
}

export async function runnerBurst(command, dir, signal, onFrame, ref) {
  const folder = await mkdtemp(join(dir, 'burst-'))
  const paths = Array.from({ length: ref ? 24 : 6 }, (_, i) => join(folder, i + '.png'))
  const steps = paths.map(out => ({ command: 'screenshot', input: { captureBackend: 'runner', out } }))
  if (ref) steps.unshift({ command: 'press', input: { ref: '@' + ref } })
  let ended = false
  let failure
  let batch
  try {
    signal.throwIfAborted()
    // 已提交的批次只有第一步能改动界面。停止后等剩余只读截图结束再清理。
    batch = command(AbortSignal.timeout(15000), 'batch', '--on-error', 'stop',
      '--max-steps', String(steps.length), '--steps', JSON.stringify(steps))
      .then(result => {
        if (result.executed !== steps.length || result.results.length !== steps.length ||
            result.results.some(step => !step.ok)) throw Error('incomplete_capture_batch')
      })
      .catch(error => { failure = error })
      .finally(() => { ended = true })
    for (const path of paths) {
      for (;;) {
        signal.throwIfAborted()
        if (failure) throw failure
        const finished = ended
        const frame = await readFrame(path)
        if (frame) {
          await onFrame(frame.bytes, frame.written)
          break
        }
        if (finished) throw Error('missing_runner_frame')
        await wait(5, null, { signal })
      }
    }
    await batch
    if (failure) throw failure
  } finally {
    await batch
    await rm(folder, { recursive: true, force: true })
  }
}

// SDK 路径在观察窗口内只取图，控件树的读操作放在窗口两端。
export async function sampleScreens(driver, signal, onFrame) {
  const start = performance.now()
  do {
    const bytes = await driver.capture(signal)
    signal.throwIfAborted()
    await onFrame(bytes, performance.timeOrigin + performance.now())
    await wait(30, null, { signal })
  } while (performance.now() - start < windowMs + 600)
}

export function watchTransition(before, rect, step, keepPatch) {
  const patches = []
  const frames = step.live = []
  let origin
  async function receive(bytes, written) {
    const patch = crop(PNG.sync.read(bytes), rect)
    const hash = fingerprint(patch)
    const decoded = performance.timeOrigin + performance.now()
    origin ??= written
    const frame = { seq: frames.length + 1, ms: Math.round(written - origin),
      decodedMs: Math.round(decoded - origin), delta: difference(before, patch), hash }
    if (keepPatch && frames.at(-1)?.hash !== hash) {
      frame.evidence = step.index + '-live-' + frame.seq + '.png'
      await keepPatch(frame.evidence, PNG.sync.write(patch))
    }
    patches.push(patch)
    frames.push(frame)
  }

  function finish(after, maxGapMs) {
    const separation = difference(before, after)
    if (separation < 0.02) return { status: 'review', reason: 'visual_unconfirmed' }
    // 用末帧确认已选样式，避免把触摸高亮当作选中。保留中间的所有采样点。
    const samples = []
    let start
    let lastDecoded
    let largestDeliveryGap = 0
    let maxLagMs = 0
    let covered = false
    for (const [i, frame] of frames.entries()) {
      const { ms, decodedMs, delta, seq } = frame
      if (!Number.isFinite(ms) || decodedMs < ms - 1 || (i && ms <= frames[i - 1].ms)) {
        return { status: 'review', reason: 'invalid_frame_clock' }
      }
      const selected = difference(after, patches[i]) <= separation * 0.3
      if (selected) start ??= ms
      if (start == null) continue
      if (lastDecoded != null) largestDeliveryGap = Math.max(largestDeliveryGap, decodedMs - lastDecoded)
      maxLagMs = Math.max(maxLagMs, decodedMs - ms)
      lastDecoded = decodedMs
      if (ms - start <= windowMs) {
        const state = selected ? 'after' : delta <= separation * 0.25 ? 'before' : 'unknown'
        samples.push({ seq, ms: ms - start, delta, state })
      }
      if (ms - start >= windowMs) {
        covered = true
        break
      }
    }
    const result = assess(samples, windowMs, maxGapMs)
    if (start == null) return { ...result, reason: 'visual_unconfirmed' }
    if (result.status === 'pass' && !covered) return { ...result, status: 'review', reason: 'short_stream' }
    if (result.status === 'pass' && Math.max(largestDeliveryGap, maxLagMs) > maxGapMs) {
      result.status = 'review'
      result.reason = 'delivery_gap'
    }
    return { ...result, start, largestDeliveryGap, maxLagMs }
  }
  return { receive, finish }
}
