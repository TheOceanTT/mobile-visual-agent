import test from 'node:test'
import assert from 'node:assert/strict'
import { writeFile, readFile } from 'node:fs/promises'
import { join, dirname } from 'node:path'
import { PNG } from 'pngjs'
import { app, fixture } from './support/cli.mjs'
import { feed, streaming } from './support/stream.mjs'

async function nonzero(f, code, ...args) {
  return f.call('test', ...args).then(() => assert.fail('意外成功'), err => {
    assert.equal(err.code, code, err.stderr || err.stdout)
    return f.track(JSON.parse(err.stdout))
  })
}

test('三份模板都能离线导入，整表校验在连接设备之前完成', async t => {
  const f = await fixture(t)
  for (const type of ['xlsx', 'csv', 'md']) {
    assert.deepEqual(await f.call('test', 'examples/suite.' + type, '--check'), { valid: true, cases: 3 })
  }
  const file = f.path + '.csv'
  for (const [row, expected] of [
    ['A,打开详情,详情,无', 'duplicate_id_case_2'],
    ['B,随意操作,详情,无', 'invalid_task_case_2'],
    ['B,点击详情,详情,未知', 'unknown_visual_case_2']
  ]) {
    await writeFile(file, '\uFEFFid,task,expect,visual\nA,"点击打开,确认详情",详情,无\n' + row)
    const result = await nonzero(f, 3, file, '--device', f.device, '--app', app)
    assert.equal(result.reason, expected)
  }
  assert.deepEqual(f.state.calls, [])
})

test('Excel 模板共用设备，视觉检查后自动返回，显式恢复两次再执行末行', async t => {
  const { call, state, device } = await fixture(t)
  const home = [{ identifier: 'general', label: '通用' }]
  const back = { identifier: 'BackButton', label: '返回' }
  const general = [back, { identifier: 'About', label: '关于本机' }]
  const about = [back, { identifier: 'version', label: 'iOS版本：26.5', type: 'text' }]
  state.roots = () => [home, general, home, general, about, general, home][state.taps]
  const out = await call('test', 'examples/suite.xlsx', '--device', device, '--app', app)
  assert.equal(out.summary.pass, 3)
  assert.equal(state.taps, 6)
  assert.equal(state.calls.filter(m => m === 'list-devices').length, 1)
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].steps[0].process.status, 'pass')
  assert.ok(data.cases.every(row => row.recovery.status === 'pass'))
  assert.equal(data.released, true)
  assert.ok(!(await readFile(out.html, 'utf8')).includes('26.5'))
})

test('CSV 断言失败后恢复，继续执行下一行，报告转义文本', async t => {
  const f = await fixture(t)
  f.state.roots = () => f.state.taps % 2 ? [{ label: '返回' }] : [{ label: '打开', selected: true }]
  const path = f.path + '.csv'
  await writeFile(path, 'id,task,expect\n<script>,点击打开,不存在\nB,确认打开,打开处于选中状态\n')
  const out = await nonzero(f, 1, path, '--device', f.device, '--app', app)
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].reason, 'expected_result_missing')
  assert.equal(data.cases[1].status, 'pass')
  assert.equal(f.state.taps, 2)
  assert.equal(out.summary.fail, 1)
  const html = await readFile(out.html, 'utf8')
  assert.match(html, /data-label='Case'>&lt;script&gt;<\/td>/)
  assert.match(html, /class='tag fail'>fail<\/span>/)
  assert.ok(html.includes('&lt;script&gt;') && !html.includes('<script>'))
})

test('Markdown 模型模式无法恢复初始页时终止且标出未运行行', async t => {
  const f = await fixture(t)
  const path = f.path + '.md'
  await writeFile(path, '# 测试\n| 用例编号 | 测试目标 | 预期结果 |\n|---|---|---|\n| A | 帮我去详情页 | 已打开 |\n| B | 回首页 | 打开 |\n')
  const out = await nonzero(f, 3, path, '--device', f.device, '--app', app, '--planner', 'model', '--allow-ui')
  assert.equal(out.reason, 'recovery_failed')
  const data = JSON.parse(await readFile(out.file))
  assert.equal(data.cases[0].recovery.reason, 'target_not_found')
  assert.equal(data.cases[0].testStatus, 'pass')
  assert.equal(out.summary.error, 1)
  assert.equal(data.cases[1].status, 'skipped')
  assert.equal(f.state.taps, 1)
  assert.equal(f.state.prompts.length, 2)
})

for (const [visual, reason] of [['无回退', 'visual_reverted'], ['无白屏', 'white_screen']]) {
  test('实时测试集保存失败帧并恢复，检查' + visual, streaming, async t => {
    const f = await fixture(t)
    const path = f.path + '.csv'
    await writeFile(path, 'id,task,expect,visual\nA,点击打开,返回,' + visual + '\nB,确认打开,打开,无\n')
    f.state.roots = () => f.state.taps % 2 ? [{ label: '返回' }] : [{ label: '打开' }]
    let index = 0
    f.state.streamUrl = await feed(t, 'mpjpeg', () => f.state.taps === 1 ? Number(++index !== 5) : 0)
    const out = await nonzero(f, 1, path, '--device', f.device, '--app', app, '--live', '--evidence')
    const report = JSON.parse(await readFile(out.file))
    assert.equal(report.cases[0].reason, reason)
    assert.equal(report.cases[1].status, 'pass')
    assert.equal(f.state.calls.includes('screenshot'), false)
    const image = PNG.sync.read(await readFile(join(dirname(out.file), 'case-1', report.cases[0].steps[0].evidence)))
    assert.equal(image.width, 33)
    assert.equal(image.data[0] > 220, visual === '无白屏')
  })
}

test('没有采样的视觉用例需要复核，选中断言独立判断', async t => {
  const f = await fixture(t)
  const path = f.path + '.csv'
  await writeFile(path, 'id,task,expect,visual\nA,确认打开,打开,无回退\n')
  const result = await nonzero(f, 2, path, '--device', f.device, '--app', app)
  assert.equal(result.summary.review, 1)
  await writeFile(path, 'id,task,expect\nB,确认打开,打开处于选中状态\n')
  const failed = await nonzero(f, 1, path, '--device', f.device, '--app', app)
  assert.equal(failed.summary.fail, 1)
  assert.equal(f.state.taps, 0)
})

for (const [visual, reason] of [['无白屏','white_screen'], ['无回退','visual_reverted']]) {
  test('观察正文时仍独立检查' + visual + '，同一动作只派发一次', async t => {
    const f = await fixture(t)
    const path = f.path + '.csv'
    await writeFile(path, 'id,task,expect,visual\nA,"点击打开，观察body变化",返回,' + visual + '\n')
    f.state.roots = () => [
      {identifier:'go',label:f.state.taps % 2 ? '返回' : '打开'},
      {identifier:'body',label:'正文',frame:{x:0,y:0,width:.08,height:.08}}
    ]
    let frames = 0
    f.state.paint = img => {
      if (f.state.taps !== 1 || ++frames !== 5) return
      img.data.fill(visual === '无白屏' ? 255 : 50)
      for (let y=0; y<3; y++) img.data.fill(230, y*img.width*4, (y*img.width+4)*4)
    }
    const out = await nonzero(f,1,path,'--app',app,'--device',f.device,'--evidence')
    const [row] = JSON.parse(await readFile(out.file)).cases
    const [step] = row.steps
    assert.equal(row.reason,reason)
    assert.equal(step.process.checks.content.status,'pass')
    assert.equal(step.process.checks[row.visual].reason,reason)
    const html = await readFile(out.html,'utf8')
    assert.match(html,/content · pass/)
    assert.ok(html.includes(row.visual+' · fail '+reason))
    assert.equal(step.process.firstDifference,5)
    assert.equal(f.state.taps,2)
    const image = PNG.sync.read(await readFile(join(dirname(out.file),'case-1',step.evidence)))
    assert.equal(image.data[0],visual === '无白屏' ? 255 : 50)
    assert.equal(image.width,25)
  })
}
