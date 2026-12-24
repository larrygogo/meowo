// 执行者的真实流程：互派、各用各的 worktree、主会话不受限制、做完关闭再叫起来。
// approve：窗口藏着时两个执行者同时要批准，都要等得到人。
// lower：Codex 主会话切到计划模式后，执行者的命令要改为询问。
// 另有两项只对 Codex：旧对话补说明，单独停下一个自带的子任务。
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { appendFileSync, existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { basename, dirname, join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { claude, codex } from './model.mjs'
import { desktop, poll } from './runtime.mjs'

const [root,output,scenario] = process.argv.slice(2)
assert.ok(['claude','codex','approve','lower','routing','stop'].includes(scenario),'场景：claude codex approve lower routing stop')
const provider = scenario==='claude'?'claude':'codex'
const other = provider==='claude'?'codex':'claude'
const BOX = 'textarea[aria-label="发送消息给 Agent"]'
const GOALS = {alpha:'给甲模块写一行说明 WK-ALPHA',beta:'给乙模块写一行说明 WK-BETA'}
const SPLIT = '这两处要改代码，分给两个执行者同时做 QS-1'
const WRITE = '你自己先写一个文件 QS-2'
const MODEL = '换了模型，继续聊 QS-3'
const MORE = '甲模块那件再补一行 QS-4'
const EXTRA = '再补第二行 WK-MORE'
const SPAWN = '用自带的子任务查一下 QS-5'
const CHILD = '自带子任务的活 SUB-1'

// PowerShell 的重定向会写成 UTF-16。
const ascii = file=>readFileSync(file,'latin1').replace(/[^\x20-\x7e\n]/g,'')

let dir, db, release, dropped
const gate = new Promise(done=>{ release = done })
const rows = []
const log = e=>{ console.log(JSON.stringify(e).slice(0,360)); if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n') }

const onModel = async (path,body,res)=>{
  const anthropic = path==='/v1/messages'
  const engine = anthropic?'claude':'codex'
  const input = anthropic?body.messages:body.input
  // 新模型的工具放在输入的第一条里，宿主的工具写在 exec 的说明中。
  const nested = JSON.stringify(input.find(m=>m.type==='additional_tools') ?? '').match(/meowo_(dispatch|submit)\b/g) ?? []
  const tools = [...body.tools?.map(t=>t.name).filter(Boolean) ?? [],...nested]
  const plain = m=>typeof m.content==='string'?m.content:(m.content ?? []).map(c=>c.text ?? '').join('\n')
  const last = input.at(-1)
  const result = anthropic
    ? (Array.isArray(last.content)?last.content.find(c=>c.type==='tool_result'):undefined)
    : /_call_output$/.test(last.type ?? '')?last:undefined
  const users = input.filter(m=>m.role==='user').map(plain)
  // 工具结果和 CLI 自己加的提醒也算用户消息，只认带标记的那条。
  const said = users.findLast(t=>/QS-\d|WK-|SUB-1|说明已写好/.test(t)) ?? ''
  const all = users.join('\n')
  const call = (name,args,namespace)=>anthropic
    ? {type:'tool_use',name,id:'toolu_'+randomUUID(),input:args}
    : {type:'function_call',id:'fc_'+randomUUID(),call_id:'call_'+randomUUID(),name,...namespace&&{namespace},arguments:JSON.stringify(args)}
  const text = value=>anthropic?{type:'text',text:value}
    : {type:'message',id:'m_'+randomUUID(),role:'assistant',content:[{type:'output_text',text:value}]}
  const shell = line=>anthropic?call('Bash',{command:line,description:'写一行'})
    : call('exec_command',{cmd:line,login:false})
  const worker = tools.some(t=>t.endsWith('meowo_submit'))
  const kind = worker?'worker':tools.some(t=>/(mcp__lead__|meowo_)dispatch$/.test(t))?'parent':'auxiliary'
  const developer = input.filter(m=>m.role==='developer').map(plain)
  const row = {engine,kind,model:body.model,said:said.slice(-300),result:result&&JSON.stringify(result.content ?? result.output).slice(0,900),
    error:result?.is_error,notes:developer.filter(t=>t.startsWith('以下说明取代')).length,
    advice:body.tools?.find(t=>/dispatch$/.test(t.name))?.description?.slice(0,120),
    namespaces:body.tools?.filter(t=>t.type==='namespace').map(t=>t.name)}
  let item = text('收到')
  if (kind==='worker') {
    const key = all.includes('WK-ALPHA')?'alpha':all.includes('WK-BETA')?'beta':undefined
    assert.ok(key,'执行者没收到目标')
    const again = said.includes('WK-MORE')
    Object.assign(row,{key,again})
    assert.ok(!row.error,'执行者的工具调用失败')
    if (result) {
      const previous = rows.findLast(r=>r.key===key)
      item = previous?.act==='write' ? call((anthropic?'mcp__lead__':'')+'meowo_submit',{summary:again?'第二行已补上。':'说明已写好。',evidence:'note.txt 已写入。'}) : text('已交付。')
      row.act = previous?.act==='write'?'submit':'end'
    } else {
      if (!again) { log({step:'worker waiting',key}); await gate }
      // 用相对路径，写到哪里由执行者真正的工作目录决定。
      item = shell(`echo ${key}${again?'-2':'-1'} >> note.txt`)
      row.act = 'write'
    }
  } else if (kind==='parent') {
    const dispatch = (anthropic?'mcp__lead__':'meowo_')+'dispatch'
    if (result) item = text('好的。')
    else if (said.includes('QS-1')) item = call(dispatch,{tasks:Object.entries(GOALS).map(([name,goal])=>({goal,agent:other,needsWrite:true,worktree:true,name}))})
    else if (said.includes('QS-2')) item = shell('echo parent > parent-check.txt')
    else if (said.includes('QS-4')) item = call((anthropic?'mcp__lead__':'meowo_')+'reply',{task:1,action:'send',body:EXTRA})
    else if (said.includes('QS-5')) item = call('spawn_agent',{task_name:'probe_child',message:CHILD,fork_turns:'none'},'collaboration')
  }
  // 交给子任务的话不一定是用户消息，按「看得到这句、看不到主对话」认。
  if (kind!=='worker' && !all.includes('QS-') && JSON.stringify(input).includes('SUB-1')) {
    row.kind = 'child'
    log({step:'child waiting'})
    res.on('close',()=>{ dropped ??= !res.writableEnded; log({step:'child request closed',dropped}) })
    rows.push(row); log({step:'request',...row})
    await gate
    if (res.destroyed) return
  } else { rows.push(row); log({step:'request',...row}) }
  if (res.destroyed) return
  return anthropic?claude(res,body.model,item):codex(res,item)
}

const git = execFileSync('where.exe',['git'],{encoding:'utf8',windowsHide:true}).split(/\r?\n/)[0]
const prepare = ({env,home})=>{
  env.PATH += ';'+dirname(git)
  const run = (...args)=>execFileSync(git,['-c','user.name=probe','-c','user.email=probe@localhost',...args],{cwd:join(home,'repo'),env,windowsHide:true})
  run('init','-q','-b','main'); run('add','.'); run('commit','-qm','init')
}

await desktop(root,output,onModel,async ({ipc,page,shot,home,out,cwd,reboot})=>{
  dir = out
  const open = ()=>new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
  db = open()
  const sessions = ()=>db.prepare('SELECT id,provider,status,pid,cc_session_id,cwd,launch_args FROM sessions ORDER BY id').all()
  const parent = ()=>sessions()[0]
  const alive = pid=>{ try { process.kill(pid,0); return true } catch { return false } }
  const tasks = async()=>(await ipc('delegation_history',{sessionId:parent().id})).sort((a,b)=>a.number-b.number)
  const idle = ()=>poll(()=>parent()?.status==='waiting','主会话空闲',30000)
  const got = mark=>rows.filter(r=>r.kind==='parent' && r.said.includes(mark))
  const seen = selector=>page.eval(s=>!!document.querySelector(s)?.getClientRects().length,selector)
  const say = async (text,mark)=>{
    await page.type('发送消息给 Agent',text)
    await page.click('发送','.chat-send-button:not([aria-disabled="true"])')
    await poll(()=>got(mark).length,mark,30000); await idle(); await sleep(600)
    return got(mark)
  }
  const show = async ()=>{
    await page.eval(id=>{ location.search = '?sessionId='+id },parent().id).catch(()=>{})
    await poll(()=>page.eval(s=>!!document.querySelector(s)?.getClientRects().length,BOX).catch(()=>false),'输入框',20000)
    await sleep(800)
  }
  const work = async ()=>{ if (!await seen('.panel-work')) { await page.click('','.dock-workbar .ui-pill[aria-expanded]'); await poll(()=>seen('.panel-work'),'面板') } }

  await ipc('new_session',{cwd,provider,options:{'meowo.ui':'chat',...provider==='claude'?{permission:'bypassPermissions'}:{approval:scenario==='approve'?'ask':'yolo',
    // 子任务接口的版本由模型决定，现在的模型大多是第二代。
    ...scenario==='stop'?{model:'gpt-5.6-sol'}:{}}}})
  await poll(()=>parent()?.status==='waiting','会话',40000)
  await show()

  if (scenario==='stop') return stop()
  if (scenario==='routing') return routing()
  if (['approve','lower'].includes(scenario)) return approve()

  // 两件都要改文件，指定另一家，各自一个 worktree。
  await say(SPLIT,'QS-1')
  await poll(()=>rows.length && sessions().length===3,'两个执行者',40000)
  let list = await poll(async()=>{ const t = await tasks(); return t.length===2 && t.every(d=>d.state==='running') && t },'都在运行',30000)
  assert.ok(list.every(d=>d.provider===other),'没有用指定的那一家')
  assert.equal(new Set(list.map(d=>d.cwd.toLowerCase())).size,2)
  for (const [i,name] of ['alpha','beta'].entries()) assert.equal(basename(list[i].cwd),'repo-'+name)
  log({step:'worktrees',list:execFileSync(git,['worktree','list'],{cwd,encoding:'utf8'})})

  // 执行者还没做完，主会话照常写文件、跑命令、换模型。
  await say(WRITE,'QS-2')
  assert.equal(ascii(join(cwd,'parent-check.txt')).trim(),'parent')
  assert.ok((await tasks()).every(d=>d.state==='running'))
  const before = got('QS-2')[0].model
  await page.click('切换模型'); await sleep(400)
  log({step:'models',buttons:await page.dump()})
  await page.click(provider==='claude'?'Sonnet':'GPT-5.5')
  await sleep(1500)
  const after = (await say(MODEL,'QS-3'))[0].model
  log({step:'model',before,after})
  assert.notEqual(before,after)
  assert.ok((await tasks()).every(d=>d.state==='running'),'换模型影响了执行者')
  await work(); await shot('01-running')
  await page.click('',BOX)

  // 做完即完成，结果叫醒主会话。
  release()
  list = await poll(async()=>{ const t = await tasks(); return t.every(d=>d.state==='submitted' && d.events.at(-1).delivery==='acked') && t },'都已交付',60000)
  const finished = Date.now()
  await idle()
  const woken = rows.filter(r=>r.kind==='parent' && /说明已写好/.test(r.said))
  assert.ok(woken.length>=1 && woken.every(r=>r.model===after),'主会话没有被叫醒')
  for (const [i,key] of ['alpha','beta'].entries()) assert.match(ascii(join(list[i].cwd,'note.txt')),new RegExp(key+'-1'))
  assert.equal(existsSync(join(cwd,'note.txt')),false,'执行者写进了主检出')
  await work(); await shot('02-done')
  await page.click('',BOX)

  // 留两分钟再关。没到点时还开着，关掉后仍是已完成。
  const child = ()=>sessions().find(s=>s.id===list[0].childId)
  const pid = child().pid
  await sleep(100000-(Date.now()-finished))
  assert.ok(alive(pid),'提前关闭')
  const told = rows.filter(r=>r.kind==='parent').length
  await poll(()=>!alive(pid),'两分钟后关闭',45000)
  log({step:'closed',after:Date.now()-finished,status:child().status,state:(await tasks()).map(d=>d.state)})
  await sleep(2500)
  assert.deepEqual((await tasks()).map(d=>d.state),['submitted','submitted'])
  assert.equal(rows.filter(r=>r.kind==='parent').length,told,'关闭被当成了新情况告诉主会话')
  await work(); await shot('03-closed')
  await page.click('',BOX)

  // 再提要求，同一个会话接着做。
  const native = child().cc_session_id
  await say(MORE,'QS-4')
  list = await poll(async()=>{ const t = await tasks(); return t[0].state==='submitted' && t[0].version>list[0].version && t[0].events.at(-1).delivery==='acked' && t },'补充后交付',60000)
  assert.equal(child().cc_session_id,native,'换了会话')
  assert.notEqual(child().pid,pid)
  assert.match(ascii(join(list[0].cwd,'note.txt')),/alpha-1\s+alpha-2/)
  assert.equal(sessions().length,3)
  await idle(); await sleep(800); await shot('04-reopened')
  log({step:'PASS'})

  async function approve() {
    await say(SPLIT,'QS-1')
    const list = await poll(async()=>{ const t = await tasks(); return t.length===2 && t.every(d=>d.childId && d.state==='running') && t },'两个执行者',40000)
    if (scenario==='lower') {
      await ipc('apply_session_settings',{sessionId:parent().id,model:null,effort:null,modes:{collaboration:'plan'},current:{},
        tui:{idle:true,composerEmpty:true,approvalPending:false}})
      assert.equal(JSON.parse(parent().launch_args).collaboration,'plan')
    }
    release()
    const asking = ()=>ipc('awaiting_interaction_sessions')
    await poll(async()=>(await asking()).length===2,'两张审批卡',30000)
    // 界面只能切到其中一个，超过原来放弃等待的 10 秒，另一张也还在。
    await sleep(13000)
    assert.equal((await asking()).length,2)
    assert.ok((await tasks()).every(d=>d.state==='running'))
    await shot('01-asking')
    for (const d of list) {
      await page.eval(id=>{ location.search = '?sessionId='+id },d.childId).catch(()=>{})
      await sleep(1500)
      await page.click('允许一次')
    }
    await poll(async()=>(await tasks()).every(d=>d.state==='submitted'),'都已交付',40000)
    for (const [i,key] of ['alpha','beta'].entries()) assert.match(ascii(join(list[i].cwd,'note.txt')),new RegExp(key+'-1'))
    await shot('02-done')
    log({step:'PASS'})
  }

  async function stop() {
    await page.type('发送消息给 Agent',SPAWN)
    await page.click('发送','.chat-send-button:not([aria-disabled="true"])')
    await poll(()=>rows.some(r=>r.kind==='child'),'子任务开始',30000)
    await sleep(1500)
    await work(); await shot('01-child')
    assert.ok(await seen('.chat-task-stop'),'没有停止按钮')
    await page.click('','.chat-task-stop')
    await poll(async()=>!await seen('.chat-task-stop'),'停止按钮收起',15000)
    await sleep(1200); await shot('02-stopped')
    log({step:'after stop',row:await page.eval(()=>document.querySelector('.chat-task-row')?.className),status:parent().status})
    assert.ok(await seen('.chat-task-row.is-stop'),'没有标成已中断')
    assert.equal(dropped,true,'子任务的模型请求没有断开')
    const later = await say('子任务停了，继续聊 QS-6','QS-6')
    assert.equal(later.length,1)
    release()
    log({step:'PASS'})
  }

  async function routing() {
    const first = (await say('第一句 QS-7','QS-7'))[0]
    assert.equal(first.notes,0,'新对话不用补')
    const { ROUTING } = await import('./routing-text.mjs')
    const stale = '凡是要多步才能完成的事都要主动派给子任务。'
    const files = readdirSync(join(home,'.meowo/profiles/codex/probe/sessions'),{recursive:true,withFileTypes:true}).filter(f=>f.name.endsWith('.jsonl')).map(f=>join(f.parentPath,f.name))
    db.close()
    // 还原成改动之前建的对话：存档里的工具说明和开头的说明都没有现在这段分工。
    await reboot(()=>{
      let changed = 0
      for (const f of files) {
        const raw = readFileSync(f,'utf8')
        changed += raw.split(ROUTING).length-1
        writeFileSync(f,raw.replaceAll(ROUTING,stale))
      }
      log({step:'aged',files:files.length,changed})
      assert.ok(changed>0)
    })
    db = open()
    await ipc('reopen_chat_session',{sessionId:parent().id})
    await poll(()=>parent().status==='waiting','恢复',30000)
    await show()
    const old = (await say('旧对话接着聊 QS-8','QS-8'))[0]
    assert.ok(old.advice.includes(stale),'旧对话的工具说明应当还是旧的')
    assert.equal(old.notes,1,'没有补说明')
    assert.equal((await say('再聊一句 QS-9','QS-9'))[0].notes,1,'补了不止一次')
    const count = rows.length
    await page.type('发送消息给 Agent','/compact')
    await page.click('发送','.chat-send-button:not([aria-disabled="true"])')
    await poll(()=>rows.length>count,'压缩',20000); await idle(); await sleep(1500)
    assert.ok(files.some(f=>readFileSync(f,'utf8').includes('"type":"compacted"')),'没有真的压缩')
    const compacted = (await say('压缩之后 QS-0','QS-0'))[0]
    assert.equal(compacted.notes,1,'压缩后没有补回')
    await shot('01-routing')
    log({step:'PASS'})
  }
},{prepare})
db.close()
console.log('PASS workers',scenario)
