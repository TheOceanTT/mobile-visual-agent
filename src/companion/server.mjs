import { createServer } from 'node:http'
import { randomBytes } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { createInterface } from 'node:readline'

// 启动时拼成单页，客户端只需请求页面和带会话密钥的控制接口。
const asset = path => readFile(new URL(path, import.meta.url), 'utf8')
const [template, base, styles, mark, script] = await Promise.all([
  'index.html', '../ui/base.css', 'companion.css', '../ui/mark.svg', 'companion.mjs'
].map(asset))
const html = template.replace('<!--STYLE-->', () => base + styles)
  .replace('<!--MARK-->', () => mark)
  .replace('<!--SCRIPT-->', () => script)
const token = randomBytes(32).toString('hex')
const clients = new Map()
let seq = 0
const server = createServer(async (req, res) => {
  const host = '127.0.0.1:' + server.address().port
  res.setHeader('Cache-Control', 'no-store')
  res.setHeader('Referrer-Policy', 'no-referrer')
  res.setHeader('X-Content-Type-Options', 'nosniff')
  res.setHeader('Content-Security-Policy', "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
  if (req.headers.host !== host || (req.headers.origin && req.headers.origin !== 'http://' + host)) {
    return res.writeHead(403).end()
  }
  if (req.method === 'GET' && req.url === '/') {
    return res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' }).end(html)
  }
  if (req.method !== 'POST' || req.url !== '/control' || req.headers.authorization !== 'Bearer ' + token) {
    return res.writeHead(403).end()
  }
  if (clients.size >= 8) return res.writeHead(429).end()
  let message
  try {
    let body = ''
    req.setEncoding('utf8')
    for await (const part of req) {
      body += part
      if (body.length > 4096) return res.writeHead(413).end()
    }
    message = JSON.parse(body)
    if (typeof message?.action !== 'string') throw Error()
  } catch {
    return res.writeHead(400).end()
  }
  const request = ++seq
  clients.set(request, res)
  res.on('close', () => clients.delete(request))
  process.stdout.write(JSON.stringify({ ...message, request }) + '\n')
})
const input = createInterface({ input: process.stdin })
input.on('line', line => {
  const { request, ...data } = JSON.parse(line)
  const res = clients.get(request)
  clients.delete(request)
  res?.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(data))
})
input.on('close', () => process.exit(0))
server.listen(0, '127.0.0.1', () => console.log('http://127.0.0.1:' + server.address().port + '/#' + token))
