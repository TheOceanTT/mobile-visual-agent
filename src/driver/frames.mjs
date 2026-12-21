import { mkdtemp, readFile, rm, stat } from 'node:fs/promises'
import { join } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'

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
