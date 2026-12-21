import { spawn } from 'node:child_process'
import { fileURLToPath, pathToFileURL } from 'node:url'

export const binary = fileURLToPath(new URL(
  './target/release/mobile-visual-agent' + (process.platform === 'win32' ? '.exe' : ''),
  import.meta.url
))

export function launch(args) {
  const child = spawn(binary, args, { stdio: 'inherit' })
  for (const name of ['SIGINT', 'SIGTERM']) process.once(name, () => child.kill(name))
  child.once('error', error => {
    console.error(error.code === 'ENOENT' ? 'Run cargo build --release --locked first.' : error.message)
    process.exitCode = 3
  })
  child.once('exit', code => { process.exitCode = code ?? 3 })
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  launch(process.argv.slice(2))
}
