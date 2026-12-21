import test from 'node:test'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { PNG } from 'pngjs'
import { argent } from '../src/driver/drivers.mjs'
import { vision } from '../src/task/model.mjs'

test('真实 Argent Client 通过本地协议服务枚举、读树、下载截图和下发动作', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'mobile-agent-test-'))
  const env = { ARGENT_TOOLS_URL: '', ARGENT_AUTH_TOKEN: '', ARGENT_ARTIFACTS_DIR: dir }
  const original = { ...process.env }
  const calls = []
  const image = PNG.sync.write(new PNG({ width: 8, height: 4 }))
  const data = {
    'list-devices': { devices: [{ platform: 'ios', kind: 'simulator', udid: 'fixture' }] },
    'ui-tree': { schemaVersion: 1, foregroundApp: 'org.example.demo', roots: [] },
    screenshot: { image: { __argentArtifact: true, filename: 'screen.png', id: 'local', mimeType: 'image/png' } },
    'gesture-tap': { tapped: true }
  }
  const server = createServer(async (req, res) => {
    if (req.url === '/tools') return res.end(JSON.stringify({ tools: Object.keys(data).map(name => ({ name, inputSchema: { properties: {} } })) }))
    if (req.url === '/artifacts/local') return res.end(image)
    let body = ''
    for await (const chunk of req) body += chunk
    calls.push([req.url, JSON.parse(body)])
    if (req.url === '/vision') return res.end(JSON.stringify({ choices: [{ message: { content: 'tap' } }] }))
    res.end(JSON.stringify({ data: data[req.url.split('/').at(-1)] }))
  })
  t.after(async () => {
    server.close()
    for (const key of Object.keys(env)) {
      if (original[key] == null) delete process.env[key]
      else process.env[key] = original[key]
    }
    await rm(dir, { recursive: true, force: true })
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  env.ARGENT_TOOLS_URL = 'http://127.0.0.1:' + server.address().port
  Object.assign(process.env, env)
  const driver = argent('fixture')
  const signal = AbortSignal.timeout(5000)
  assert.equal((await driver.probe(signal)).automation, true)
  await driver.tree(signal)
  assert.deepEqual(await driver.capture(signal), image)
  await driver.tap({ x: 0, y: 0, width: 0.5, height: 1 }, signal)
  assert.deepEqual(calls.at(-1), ['/tools/gesture-tap', { udid: 'fixture', x: 0.25, y: 0.5 }])
  const decide = vision({ endpoint: env.ARGENT_TOOLS_URL + '/vision', model: 'fixture' })
  assert.equal(await decide('Open panel', PNG.sync.read(image), signal), 'tap')
  const payload = calls.at(-1)[1].messages[0].content[1].image_url.url
  assert.equal(payload, 'data:image/png;base64,' + image.toString('base64'))
})

test('CI 矩阵以独立进程探测多设备，拒绝重复分配', async t => {
  const { execFile } = await import('node:child_process')
  const { promisify } = await import('node:util')
  const { writeFile } = await import('node:fs/promises')
  const { fileURLToPath } = await import('node:url')
  const dir = await mkdtemp(join(tmpdir(), 'matrix-test-'))
  const server = createServer((req, res) => {
    if (req.url === '/tools') return res.end(JSON.stringify({ tools: [] }))
    res.end(JSON.stringify({ data: { devices: [
      { udid: 'sim-a', platform: 'ios', kind: 'simulator' },
      { id: 'harmony-b', platform: 'harmony', kind: 'device' }
    ] } }))
  })
  const ids = []
  t.after(async () => {
    server.close()
    await rm(dir, { recursive: true, force: true })
    for (const id of ids) await rm(new URL('../.runs/' + id, import.meta.url), { recursive: true, force: true })
  })
  server.listen(0, '127.0.0.1')
  await once(server, 'listening')
  const path = join(dir, 'matrix.json')
  const run = () => promisify(execFile)(process.execPath, [fileURLToPath(new URL('../matrix.mjs', import.meta.url)), path],
    { env: { ...process.env, ARGENT_TOOLS_URL: 'http://127.0.0.1:' + server.address().port, ARGENT_AUTH_TOKEN: '' } })
  const rows = ['sim-a', 'harmony-b'].map(device => ({ device, mode: 'probe' }))
  await writeFile(path, JSON.stringify(rows))
  const { stdout } = await run()
  const reports = stdout.trim().split('\n').map(line => JSON.parse(line))
  ids.push(...reports.map(r => r.id))
  assert.deepEqual(reports.map(r => r.status), ['pass', 'pass'])
  await writeFile(path, JSON.stringify([rows[0], rows[0]]))
  await assert.rejects(run(), /duplicate_device/)
})
