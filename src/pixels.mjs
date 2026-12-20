import { PNG } from 'pngjs'
import { createHash } from 'node:crypto'

export function crop(image, frame) {
  const x = Math.floor(image.width * frame.x)
  const y = Math.floor(image.height * frame.y)
  const width = Math.ceil((frame.x + frame.width) * image.width) - x
  const height = Math.ceil((frame.y + frame.height) * image.height) - y
  const patch = new PNG({ width, height })
  PNG.bitblt(image, patch, x, y, width, height, 0, 0)
  return patch
}

export function fingerprint(patch) {
  return createHash('sha256').update(patch.data).digest('hex')
}

// 同一按钮有多少像素产生了明显变化，忽略轻微颜色误差。
export function difference(a, b) {
  if (a.width !== b.width || a.height !== b.height) throw Error('geometry_changed')
  let changed = 0
  for (let i = 0; i < a.data.length; i += 4) {
    for (let c = i; c < i + 3; c++) {
      if (Math.abs(a.data[c] - b.data[c]) >= 24) {
        changed++
        break
      }
    }
  }
  return changed / (a.width * a.height)
}

export function assess(samples, windowMs, maxGapMs) {
  let last
  let largestGap = 0
  let firstDifference
  let uncertain = false
  for (const { ms, state, delta, seq } of samples) {
    if (!Number.isFinite(ms) || ms < 0 || (last != null && ms <= last) || ms > windowMs) throw Error('invalid_time')
    largestGap = Math.max(largestGap, ms - (last ?? 0))
    last = ms
    if (state === 'before') firstDifference ??= seq
    if (state !== 'after' || !(delta >= 0.02)) uncertain = true
  }
  largestGap = Math.max(largestGap, windowMs - (last ?? 0))
  const reason = firstDifference != null ? 'visual_reverted'
    : uncertain ? 'visual_unconfirmed'
    : !samples.length || largestGap > maxGapMs ? 'sampling_gap' : undefined
  return { status: firstDifference != null ? 'fail' : reason ? 'review' : 'pass',
    reason, firstDifference, largestGap, windowMs, maxGapMs, samples }
}
