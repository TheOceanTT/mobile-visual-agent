import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { createServer as createTcpServer } from 'node:net'
import { once } from 'node:events'
import { run } from './cli.mjs'

// 通过真实的 TCP / HTTP 连接送入编码帧，覆盖 FFmpeg 和 Rust 之间的管道。
export async function feed(t, codec, sample, length = true) {
  const raw = codec === 'h264'
  async function encode(color) {
    const { stdout } = await run('ffmpeg', ['-v', 'error', '-f', 'lavfi', '-i', 'color=c=' + color + ':size=64x48',
      '-frames:v', '1', '-threads', '1', ...(raw
        ? ['-c:v', 'libx264', '-tune', 'zerolatency', '-g', '1', '-f', 'h264']
        : ['-c:v', 'mjpeg', '-f', 'image2pipe']), 'pipe:1'], { encoding: 'buffer' })
    return raw ? stdout : Buffer.concat([Buffer.from('--BoundaryString\r\nContent-type: image/jpeg\r\n' +
      (length ? 'Content-Length: ' + stdout.length + '\r\n' : '') + '\r\n'), stdout, Buffer.from('\r\n')])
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
export const streaming = { skip: !hasDecoder && '需要 FFmpeg' }

export function observeReply(content, finding) {
  const { window } = JSON.parse(content[0].text)
  return { finding, fromSeq: window.frames[0], toSeq: window.frames.at(-1) }
}

export async function observeResult(f, exit, ...args) {
  const result = await f.call('observe', '--task', '检查流式输出是否持续居底', '--seconds', '2', ...args)
    .then(out => { assert.equal(exit, 0); return out }, err => {
      assert.equal(err.code, exit, err.stderr || err.stdout)
      return f.track(JSON.parse(err.stdout))
    })
  return result
}

export const streamingGoal = '帮我看看 示例助手 流式输出是否流畅持续居底'
export const watchPlan = { kind: 'observe', seconds: 2, platform: null }
export const located = { state: 'ready', region: { x: 0, y: 0.25, width: 1, height: 0.5 } }
