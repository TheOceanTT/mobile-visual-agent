import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { unlink } from 'node:fs/promises'
import { assess } from './pixels.mjs'

const execute = promisify(execFile)
const size = 64 * 32 * 3

function distance(a, b) {
  let total = 0
  for (let i = 0; i < a.length; i++) total += Math.abs(a[i] - b[i])
  return total / a.length
}

export function assessClip(frames, maxGapMs) {
  const before = frames.at(0)?.pixels
  const after = frames.at(-1)?.pixels
  if (!before || distance(before, after) < 4) return { status: 'review', reason: 'no_visual_transition' }
  const separation = distance(before, after)
  const samples = []
  let start
  for (const { pts, pixels } of frames) {
    const delta = distance(before, pixels) / separation
    const selected = distance(after, pixels) / separation < 0.3
    if (selected) start ??= pts
    if (start == null) continue
    if (pts - start > 2000) break
    samples.push({ seq: pts, ms: pts - start, delta,
      state: selected ? 'after' : delta < 0.25 ? 'before' : 'unknown' })
  }
  const result = assess(samples, 2000, maxGapMs)
  if (result.status === 'pass' && frames.at(-1).pts - start < 2000) {
    result.status = 'review'
    result.reason = 'short_recording'
  }
  return { ...result, startPts: start, decoded: frames.length }
}

export async function readClip({ path, warning, remove }, rect, signal, maxGapMs) {
  try {
    if (warning) return { status: 'review', reason: 'recording_warning' }
    // 使用原始展示时间戳，不能用固定帧率补帧来填平采样空档。
    const filter = 'crop=iw*' + rect.width + ':ih*' + rect.height + ':iw*' + rect.x +
      ':ih*' + rect.y + ',scale=64:32,format=rgb24,showinfo'
    const { stdout, stderr } = await execute('ffmpeg', [
      '-nostdin', '-hide_banner', '-i', path, '-an', '-vf', filter,
      '-fps_mode', 'passthrough', '-f', 'rawvideo', 'pipe:1'
    ], { encoding: 'buffer', signal, maxBuffer: 32 * 1024 * 1024 })
    const times = [...stderr.toString().matchAll(/pts_time:\s*([-.\de+]+)/g)]
    if (!times.length || times.length * size !== stdout.length) throw Error('invalid_video_timeline')
    const frames = times.map((m, i) => ({
      pts: Math.round(Number(m[1]) * 1000), pixels: stdout.subarray(i * size, (i + 1) * size)
    }))
    return assessClip(frames, maxGapMs)
  } finally {
    if (remove) await unlink(path)
  }
}
