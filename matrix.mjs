import { readFile } from 'node:fs/promises'
import { spawn } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const cli = fileURLToPath(new URL('./cli.mjs', import.meta.url))

function validate(rows) {
  if (!Array.isArray(rows) || !rows.length) throw Error('empty_matrix')
  const devices = new Set()
  for (const row of rows) {
    if (!row || typeof row.device !== 'string' || !row.device || devices.has(row.device)) {
      throw Error('missing_or_duplicate_device')
    }
    devices.add(row.device)
    if (row.serverEnv) {
      if (!/^[A-Z][A-Z0-9_]+$/.test(row.serverEnv)) throw Error('invalid_env_name')
      const url = new URL(process.env[row.serverEnv])
      if (url.protocol !== 'https:' || url.username || url.password) throw Error('invalid_worker_url')
    }
    if (row.tokenEnv && (!row.serverEnv || !process.env[row.tokenEnv])) throw Error('missing_worker_token')
    if (row.mode === 'hybrid' && !row.case) throw Error('missing_case')
    if (row.mode !== 'probe' && row.mode !== 'hybrid') throw Error('invalid_mode')
  }
}

function worker(row) {
  const args = [cli, 'run', '--device', row.device, '--mode', row.mode]
  if (row.video) args.push('--video')
  if (row.mode === 'hybrid') args.push('--case', row.case)
  const env = { ...process.env }
  if (row.serverEnv) {
    env.ARGENT_TOOLS_URL = process.env[row.serverEnv]
    env.ARGENT_AUTH_TOKEN = row.tokenEnv ? process.env[row.tokenEnv] : ''
  }
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, args, { env, stdio: 'inherit' })
    child.once('error', reject)
    child.once('exit', code => resolve(code ?? 3))
  })
}

try {
  const rows = JSON.parse(await readFile(process.argv[2], 'utf8'))
  validate(rows)
  const results = await Promise.all(rows.map(worker))
  process.exitCode = results.find(code => code >= 3) ?? (results.includes(1) ? 1 : Math.max(...results))
} catch (error) {
  console.error(error.message.match(/^[a-z_]+$/)?.[0] ?? 'invalid_matrix_or_worker')
  process.exitCode = 3
}
