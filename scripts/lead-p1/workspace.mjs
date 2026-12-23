import assert from 'node:assert/strict'
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

// 多目录工作区：会话目录里只有说明文件，项目仓库在别处。
const goal = '在仓库里统计样例表格的行数，写进 worker.txt。'
const question = '要不要把空白日期也算进去？'

export function workspaceReply({body,tools,tool,text,cwd,scenario}) {
  const all = body.messages.flatMap(m=>typeof m.content==='string'?[{type:'text',text:m.content}]:m.content)
  const results = all.filter(c=>c.type==='tool_result').map(c=>({
    error:!!c.is_error,text:typeof c.content==='string'?c.content:c.content.map(p=>p.text ?? '').join('')
  }))
  const last = results.at(-1)
  if (tools.includes('mcp__lead__meowo_ask')) {
    // 两种命令行不一定都有，看机器和账号。
    const shell = ['Bash','PowerShell'].find(t=>tools.includes(t))
    assert.ok(shell && tools.includes('Write'))
    assert.ok(!tools.some(t=>['Agent','Task','Workflow','mcp__lead__dispatch'].includes(t)))
    assert.ok(!last?.error,last?.text)
    const [out,csv] = ['worker.txt','sample.csv'].map(name=>join(cwd,name).replaceAll('\\','/'))
    const command = shell==='Bash'?"wc -l < '"+csv+"' > '"+out+"'"
      : "Set-Content -LiteralPath '"+out+"' -Value (Get-Content -LiteralPath '"+csv+"').Count"
    const reply = results.length===0?tool('Read',{file_path:join(cwd,'sample.csv')})
      : results.length===1?tool(shell,{command,description:'统计行数'})
      : results.length===2?tool('mcp__lead__meowo_ask',{question})
      : text('等待答复。')
    return {role:'worker',results:results.length,reply}
  }
  const uses = all.filter(c=>c.type==='tool_use').map(c=>c.name)
  const asked = all.some(c=>c.type==='text' && c.text.includes(question))
  const reply = uses.length===0?tool('mcp__lead__dispatch',{tasks:[{goal,needsWrite:true}]})
    : uses.length===1 && !asked?text('已交给子会话。')
    : uses.length===1?tool('mcp__lead__reply',{action:'stop',body:'由主会话接着做。'})
    : uses.length===2?tool('Write',{file_path:join(cwd,'parent.txt'),content:scenario})
    : text('已由本会话完成。')
  return {role:'parent',result:last?.text,denied:last?.error,reply}
}

export async function workspaceTask({scenario,home,cwd,ipc,page,poll,wait,sessions,state,send,click,show,log,rows,seen,openTask}) {
  const full = scenario==='workspace-full-claude'
  const root = join(home,'.meowo','workspaces')
  const hub = join(root,'demo')
  mkdirSync(hub,{recursive:true})
  writeFileSync(join(root,'demo.json'),JSON.stringify({version:1,name:'demo',dirs:[cwd],createdAt:Date.now()}))
  await ipc('new_session',{cwd:hub,provider:'claude',terminal:null,
    options:{permission:full?'bypassPermissions':'default','meowo.ui':'chat'}})
  const parent = await poll(()=>sessions().find(s=>s.cwd===hub && s.status==='waiting'),'workspace session')
  await poll(()=>page.eval(()=>!!document.querySelector('textarea[aria-label="发送消息给 Agent"]')?.getClientRects().length),'composer')
  // 会话页还在载入时输入框会重建，先等它稳定下来再输入。
  await show('01-normal')
  const card = text=>poll(()=>page.eval(t=>Array.from(document.querySelectorAll('.chat-approval')).some(el=>el.getClientRects().length && el.innerText.includes(t)),text),'card '+text)
  await send(goal)
  if (!full) {
    await card('允许子任务修改工作区的文件')
    await click('允许一次')
    await poll(()=>rows.some(r=>r.role==='worker' && r.results===1),'worker command')
    await show('command-pending')
    assert.ok(!existsSync(join(cwd,'worker.txt')))
    // 测试窗口是隐藏的，没人看着子会话时宿主会把主区域切过去。留在主会话时就在右侧面板里批准。
    if (!await seen('.delegation-link')) {
      if (!await seen('.tasks-panel')) await click('','.delegation-trigger')
      await openTask(await state(parent.id))
      await card('子任务 #1')
    }
    await card('统计行数')
    await show('command-card')
    await click('允许一次')
  }
  const task = await wait(parent.id,'stopped',d=>d.state==='stopped')
  assert.equal(task.workspaceWrite,true)
  assert.deepEqual(task.events.map(e=>e.kind),['request','question','stop'])
  assert.match(readFileSync(join(cwd,'worker.txt'),'utf8'),/^\s*5\b/)
  const stop = await poll(()=>rows.find(r=>r.role==='parent' && r.result?.includes('"state"') && r.result.includes('由主会话接着做')),'stop reply')
  assert.match(stop.result,/"state":"stopped"/)
  if (!full) {
    if (await seen('.delegation-link')) await click('返回主会话').catch(()=>{})
    await card('parent.txt')
    // 切换会话时卡片还在移动，等它停稳再点。
    await show('parent-card')
    await click('允许一次')
  }
  // 没有再发用户消息，主会话在同一轮里恢复执行。
  await poll(()=>existsSync(join(cwd,'parent.txt')),'parent resumed')
  assert.equal(readFileSync(join(cwd,'parent.txt'),'utf8'),scenario)
  assert.ok(!rows.some(r=>r.denied))
  assert.equal((await state(parent.id)).state,'stopped')
  await show('parent-resumed')
  log({step:'workspace-verified'})
}
