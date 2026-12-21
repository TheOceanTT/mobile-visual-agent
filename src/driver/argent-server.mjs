import { readdir, readFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { parseEnv } from 'node:util'

// 仅在独立桥接进程中配置 SDK，避免改变宿主程序或其他任务的连接。
export async function configureArgent(env) {
  if (env.ARGENT_TOOLS_URL || env.ARGENT_CLOUD_URL || env.ARGENT_CLOUD_API_KEY ||
      env.ARGENT_CLOUD_SESSION || env.SIM_REMOTE_SESSION) return
  const home = env.ARGENT_HOME_DIR?.trim() || join(homedir(), '.argent')
  let files
  try {
    files = await readdir(home)
  } catch (error) {
    if (error.code === 'ENOENT') return
    throw error
  }
  if (files.includes('link.json')) return

  // Argent 0.38 按安装路径区分服务。跨安装只复用用户手动启动的本地服务。
  let server
  for (const file of files) {
    if (!/^tool-server-[a-f0-9]{12}\.json$/.test(file)) continue
    const state = JSON.parse(await readFile(join(home, file), 'utf8'))
    if (state.managed !== 'cli' || !['127.0.0.1', 'localhost', '::1'].includes(state.host)) continue
    if (!Number.isInteger(state.pid) || state.pid <= 0 || !Number.isInteger(state.port) ||
        state.port < 1 || state.port > 65535) throw Error('invalid_argent_server')
    try {
      process.kill(state.pid, 0)
    } catch (error) {
      if (error.code === 'ESRCH') continue
      throw error
    }
    if (server) throw Error('ambiguous_argent_server')
    server = state
  }
  if (server) {
    const host = server.host === '::1' ? '[::1]' : server.host
    env.ARGENT_TOOLS_URL = 'http://' + host + ':' + server.port
    env.ARGENT_AUTH_TOKEN = server.token ?? ''
    return
  }

  // Team ID 只在新服务启动时生效，已有服务的签名配置由启动者管理。
  if (!env.ARGENT_IOS_TEAM_ID?.trim() && files.includes('mobile-visual-agent.env')) {
    const { ARGENT_IOS_TEAM_ID: team } = parseEnv(await readFile(join(home, 'mobile-visual-agent.env'), 'utf8'))
    if (!/^[A-Z0-9]{10}$/.test(team ?? '')) throw Error('invalid_ios_team_id')
    env.ARGENT_IOS_TEAM_ID = team
  }
}
