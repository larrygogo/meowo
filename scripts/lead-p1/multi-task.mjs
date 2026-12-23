import assert from 'node:assert/strict'
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import { several, first, again, limited, nextTask, answer, ask, format, small, probe } from './model.mjs'

// 一次派三件，在右侧面板看两件、回答一件、停掉另一件，主会话始终留在原处。
export async function multiTask({sid,provider,cwd,ipc,page,poll,send,click,type,show,log,rows,block,seen,sessions,actor,openTask,coordination}) {
  const prefix = provider==='claude'?'mcp__lead__':'meowo_'
  const marker = join(cwd,'parent-check.txt')
  const all = async ()=>(await ipc('delegation_history',{sessionId:sid})).sort((a,b)=>a.number-b.number)
  const until = (label,expect)=>poll(async ()=>{
    const tasks = await all()
    return expect(tasks) && tasks
  },label,25000)
  const states = tasks=>tasks.map(t=>t.state)
  const inPanel = text=>poll(()=>page.eval(t=>document.querySelector('.tasks-panel')?.innerText.includes(t),text),'panel '+text)
  const stayed = async ()=>{
    assert.ok(!await seen('.delegation-link'),'离开了主会话')
    assert.ok(await page.eval(t=>Array.from(document.querySelectorAll('.chat-user-clip')).some(e=>e.innerText.includes(t)),several))
  }
  // 主会话还锁着：想改文件会被拒绝，Codex 只剩协调和查看工具。
  const locked = async step=>{
    const offset = rows.length
    await send(probe)
    const tried = await poll(()=>rows.slice(offset).find(r=>r.role==='parent' && r.reply?.name),'attempt '+step)
    if (provider==='codex') assert.deepEqual(tried.tools,coordination)
    const denial = await poll(()=>rows.slice(offset).find(r=>r.role==='parent' && r.result),'denied '+step)
    if (provider==='claude') assert.ok(denial.denied)
    else assert.match(JSON.stringify(denial.result),/unsupported|not found|not available/i)
    assert.equal(existsSync(marker),false)
    await poll(()=>actor(sid).status==='waiting','parent idle '+step)
    log({step:'locked '+step})
  }

  const release = block('tool')
  await send(several)
  let tasks = await until('three tasks',t=>t.length===3 && states(t).join()==='waiting,waiting,running'
    && t.slice(0,2).every(d=>d.events.at(-1).delivery==='acked') && t[2].events.some(e=>e.kind==='progress'))
  assert.deepEqual(tasks.map(t=>[t.number,t.goal]),[[1,first],[2,limited],[3,again]])
  assert.equal(new Set(tasks.map(t=>t.childId)).size,3)
  assert.equal(sessions().length,4)
  await poll(()=>actor(sid).status==='waiting','parent idle')
  // 有提示，但面板不自己弹开。
  await poll(()=>page.eval(()=>document.querySelector('.delegation-overview')?.innerText==='1 个运行中 · 2 个待处理'),'overview')
  assert.ok(!await seen('.tasks-panel'))
  await show('multi-overview')
  await locked('with three')

  // 还有任务在跑时，用户又提一件不相关的事。
  await send(nextTask)
  tasks = await until('fourth task',t=>t.length===4 && t[3].state==='accepted')
  assert.equal(tasks[3].goal,nextTask)
  assert.deepEqual(states(tasks).slice(0,3),['waiting','waiting','running'])
  await poll(()=>actor(sid).status==='waiting','parent idle again')

  // 主会话输入框留一份草稿，后面的操作都在面板里。
  const draft = '这是还没发出的草稿'
  await type('发送消息给 Agent',draft)
  await click('','.delegation-trigger')
  await poll(()=>seen('.task-list'),'list')
  assert.deepEqual(await page.eval(()=>Array.from(document.querySelectorAll('.task-list [data-task] .task-number'),e=>e.innerText)),['#1','#2','#3'])
  await show('multi-list')
  await openTask(tasks[0])
  await inPanel(ask)
  await stayed()
  await show('multi-question')
  await type('答复',answer)
  await click('发送答复')
  tasks = await until('first submitted',t=>t[0].state==='submitted' && t[0].events.at(-1).delivery==='acked')
  assert.deepEqual(states(tasks).slice(1,3),['waiting','running'])
  await stayed()

  await openTask(tasks[2])
  await click('记录')
  await inPanel('正在核对缺失字段')
  await show('multi-progress')
  await click('停止')
  await click('确认停止')
  tasks = await until('third stopped',t=>t[2].state==='stopped')
  assert.deepEqual(states(tasks).slice(0,2),['submitted','waiting'])
  release()
  await show('multi-stopped')
  await stayed()
  assert.equal(await page.eval(()=>document.querySelector('textarea[aria-label="发送消息给 Agent"]').value),draft)
  await page.eval(()=>document.querySelector('textarea[aria-label="发送消息给 Agent"]').select())
  // 停掉一件不会放开主会话。
  await locked('after stop')

  // 通过主会话回答第二件。它按编号转达，之后自己核对收尾。
  await send(format)
  tasks = await until('second accepted',t=>t[1].state==='accepted')
  assert.equal(tasks[0].state,'submitted')
  await openTask(tasks[0])
  await click('验收')
  tasks = await until('all ended',t=>states(t).join()==='accepted,accepted,stopped,accepted')
  await poll(()=>page.eval(()=>document.querySelector('.delegation-overview')?.innerText==='都已结束'),'ended overview')
  await poll(()=>actor(sid).status==='waiting','parent ready')
  await show('multi-ended')
  const offset = rows.length
  await send(small)
  const restored = await poll(()=>rows.slice(offset).find(r=>r.received?.includes(small)),'normal chat')
  assert.ok(restored.tools.includes(provider==='claude'?'Write':'exec_command'))
  assert.ok(restored.tools.includes(prefix+'dispatch'))
  await poll(()=>actor(sid).status==='waiting','parent finished')

  // 每条回报恰好送到一次，编号和内容对得上。
  const reports = rows.filter(r=>r.role==='parent' && r.result===undefined).flatMap(r=>r.reports)
  const sent = tasks.flatMap(t=>t.events.filter(e=>e.targetId===sid && e.delivery==='acked' && e.kind!=='progress')
    .map(e=>[t.number,e.kind,e.version,e.body].join('|')))
  const got = reports.map(r=>[r.task,r.kind,r.version,r.body].join('|'))
  log({step:'reports',sent,got})
  assert.deepEqual([...got].sort(),[...sent].sort())
  assert.equal(new Set(got).size,got.length)
  assert.ok(reports.every(r=>r.goal===tasks[r.task-1].goal))
  const calls = rows.filter(r=>r.role==='parent' && r.reply?.name===prefix+'dispatch')
  assert.equal(calls.length,2)
  assert.equal(sessions().length,5)
  await show('multi-restored')
}
