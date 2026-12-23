import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { DatabaseSync } from 'node:sqlite'
import { appendFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { desktop, poll } from './runtime.mjs'
import { model, first, again, limited, ask, answer, revision, coordinate, format, nextTask, retry, small, hold, urgent, supplement, direct } from './model.mjs'

import { recovery,recoveryCases } from './recovery.mjs'
import { fileTask, edit, sample } from './file-task.mjs'
import { workspaceTask } from './workspace.mjs'
import { multiTask } from './multi-task.mjs'

// Codex 协调线程里的全部工具。
const coordination = ['dispatch','list','read','reply','search','status'].map(name=>'meowo_'+name)
const [root,output,...selected] = process.argv.slice(2)
const cases = ['ordinary','auto-claude','auto-codex','explicit-claude','explicit-codex','file','file-claude','upgrade-claude','upgrade-codex','denied-claude','workspace-full-claude','workspace-ask-claude','read-only','interrupt','multi-claude','multi-codex',...recoveryCases]
for (const scenario of selected.length?selected:cases) {
  assert.ok(cases.includes(scenario),scenario)
  console.log('scenario',scenario)
  await run(scenario)
}

async function run(scenario) {
  const automatic = /^(auto|explicit)-/.test(scenario)
  const provider = scenario.endsWith('claude') || ['ordinary','role'].includes(scenario)?'claude':'codex'
  const upgrade = scenario.startsWith('upgrade')
  const askMode = scenario==='file' || upgrade
  const switchModel = scenario.startsWith('file') || scenario.startsWith('role') || ['reassign','profile'].includes(scenario)
  const t0 = Date.now()
  let dir
  const log = event=>{
    const e = {ms:Date.now()-t0,...event}
    console.log(e.ms,event.step ?? event.agent,event.msg?.kind ?? event.reply?.name ?? '')
    if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n')
  }
  const {onModel,rows,block} = model(log,scenario)
  await desktop(root,output,onModel,async ({ipc,page,shot,home,out,cwd,reboot})=>{
    dir = out
    // 只读探针自己的数据库。写入必须经过产品按钮或 Tauri 原有命令。
    const db = new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
    const sessions = ()=>db.prepare('SELECT id,provider,profile,status,pid,cc_session_id,cwd,launch_args FROM sessions ORDER BY id').all()
    const snap = (name)=>{
      const values = {sessions:sessions()}
      for (const key of ['runs','models','dispatches','events']) {
        if (db.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?").get('delegation_'+key)) {
          values[key] = db.prepare('SELECT * FROM delegation_'+key+' ORDER BY rowid').all()
        }
      }
      log({step:name,...values})
      return values
    }
    // 操作中直接旁听 SQLite 状态。不要依赖手动刷新按钮推动暂停和停止确认。
    let previous = ''
    const transitions = setInterval(()=>{
      if (!db.prepare("SELECT 1 FROM sqlite_master WHERE name='delegation_dispatches'").get()) return
      const d = db.prepare('SELECT dispatch_id,child_id,generation,version,state,terminated_at FROM delegation_dispatches ORDER BY rowid DESC LIMIT 1').get()
      if (!d || previous===JSON.stringify(d)) return
      previous = JSON.stringify(d)
      log({step:'transition',...d,child:sessions().find(s=>s.id===d.child_id)})
    },15)
    const actor = sid=>sessions().find(s=>s.id===sid)
    const state = id=>ipc('delegation_get',{sessionId:id})
    // 重启后在新 WebView 上点击，不能保留已退出宿主的闭包。
    const click = (...args)=>page.click(...args)
    const type = (...args)=>page.type(...args)
    const seen = selector=>page.eval(sel=>!!document.querySelector(sel)?.getClientRects().length,selector)
    const show = async name=>{
      snap(name)
      await sleep(220)
      await shot(name)
      const visible = await page.eval(()=>document.body.innerText)
      assert.doesNotMatch(visible,/你是这件任务的执行者|子会话发来任务更新|发来更新。请协调|previousDecisions|delegation\/(?:no_submission|readonly|denied)|lead · (?:dispatch|reply|status)| · (?:false|true)\b|Command \w+ not found/)
    }
    const wait = (id,step,expect)=>poll(async ()=>{
      const task = await state(id)
      return task && expect(task) && task
    },step,22000)
    // 主会话只有一行概况。子会话里显示的是它自己那件任务的状态。
    const overview = kind=>poll(()=>page.eval(([kind,text])=>{
      const own = document.querySelector('.delegation-dock[data-delegation-view=child] .delegation-state')
      return own ? own.dataset.state===kind : document.querySelector('.delegation-overview')?.innerText.includes(text)
    },[kind,kind==='running'?'运行中':['waiting','failed'].includes(kind)?'待处理':['accepted','stopped'].includes(kind)?'都已结束':'未结束']),kind+' UI')
    const ready = async (sid,kind,version)=>{
      if (['paused','stopped'].includes(kind)) {
        await overview(kind)
      }
      const d = await wait(sid,kind+' v'+version,d=>d.state===kind && d.version===version
        && d.events.every(e=>e.delivery!=='pending' && e.delivery!=='claimed')
        && (kind!=='accepted' || d.events.some(e=>e.kind==='result' && e.version===version && e.delivery==='acked')))
      assert.equal(d.parentId,sid)
      assert.equal(d.profileId,'probe')
      assert.equal(d.cwd,cwd)
      const child = actor(d.childId)
      assert.equal(child.cc_session_id,d.childNativeId)
      assert.equal(child.provider,provider)
      assert.equal(d.provider,provider)
      assert.equal(actor(sid).provider,provider)
      assert.equal(actor(sid).profile,d.profileId)
      assert.ok(d.model)
      if (switchModel) assert.match(d.model,provider==='claude'?/sonnet/:/^gpt-5\.5$/)
      const args = JSON.parse(child.launch_args)
      assert.equal(args.model,d.model)
      assert.equal(args['meowo.worker'],'1')
      assert.equal(args['meowo.workerWrite'],d.workspaceWrite?'1':'0')
      const workers = rows.filter(r=>r.role==='worker' && r.msg.goal===d.goal)
      assert.ok(workers.length>0)
      for (const worker of workers) {
        assert.equal(worker.agent,provider)
        assert.equal(worker.model,d.model)
        if (provider==='claude') {
          // 授权前的代次即便目标相同也必须始终只读。
          const write = upgrade?worker.msg.version>=4:d.workspaceWrite
          assert.equal(worker.tools.includes('Write'),write)
          assert.equal(worker.tools.some(t=>['Bash','PowerShell'].includes(t)),write)
        }
      }
      assert.equal(child.profile,d.profileId)
      assert.equal(child.cwd,cwd)
      assert.equal(JSON.parse(child.launch_args).approval,d.workspaceWrite?'ask':'readOnly')
      await overview(kind)
      return d
    }
    const send = async text=>{
      await poll(()=>page.eval(()=>!document.querySelector('.chat-approval-overlay.is-active') &&
        !document.body.innerText.includes('先处理上方的审批再发送')),'available composer')
      await type('发送消息给 Agent',text)
      // 审批浮层收起后，历史快照可能仍在同步。此时按钮置灰但可点以解释原因。
      await click('发送','.chat-send-button:not([aria-disabled="true"])')
      log({step:'composer-submit',text})
    }
    const dock = async ()=>{
      await poll(()=>seen('.delegation-trigger'),'dock')
      if (!await seen('.tasks-panel')) await click('','.delegation-trigger')
      await poll(()=>seen('.tasks-panel'),'tasks panel')
      // 子会话里只有自己那件，直接就是详情。
      if (await seen('.task-detail') && !await seen('.task-back')) return
      const sid = await page.eval(()=>Number(document.querySelector('.chat-sidebar-item.is-active')?.dataset.sessionId)) || sessions()[0].id
      const tasks = await ipc('delegation_history',{sessionId:sid})
      await openTask(tasks.reduce((a,b)=>a.number>b.number?a:b))
    }
    // 从列表点进一件任务。已经在看它就不动。
    const openTask = async task=>{
      if (await page.eval(n=>document.querySelector('.task-head .task-number')?.innerText==='#'+n,task.number)) return
      if (await seen('.task-back')) await click('','.task-back')
      const row = '[data-task="'+task.taskId+'"]'
      await poll(()=>seen('.task-list'),'task list')
      if (!await seen(row) && await seen('.task-history[aria-expanded=false]')) await click('','.task-history')
      await click('',row)
      await poll(()=>page.eval(n=>document.querySelector('.task-head .task-number')?.innerText==='#'+n,task.number),'task detail')
    }
    const openChild = async ()=>{
      await click('在主区域打开完整会话')
      await poll(()=>seen('.delegation-link'),'child')
    }
    const backToParent = async ()=>{
      await click('返回主会话')
      await poll(async()=>await seen('.delegation-trigger') && !await seen('.delegation-link'),'parent')
    }
    const permission = async (approve)=>{
      const wording = '允许子任务修改'+(provider==='claude'?'工作区':'当前目录')+'的文件'
      await poll(()=>page.eval(t=>document.querySelector('.chat-approval-overlay.is-active')?.innerText
        .includes(t),wording),'approval card')
      log({step:'workspace approval',buttons:await page.dump()})
      await show(approve?'allow-once':'deny')
      assert.equal(sessions().length,upgrade?2:1)
      if (upgrade) {
        const card = await page.eval(()=>document.querySelector('.chat-approval-overlay.is-active').innerText)
        assert.ok(card.includes(first) && card.includes(edit))
      }
      await click(approve?'允许一次':'拒绝\nEsc')
    }
    const start = async (goal,write=false)=>{
      await send(goal)
      if (write && provider==='claude') await permission(true)
      await dock()
    }
    const assertRejected = async (command,payload,reason)=>{
      await assert.rejects(ipc(command,payload),reason)
      log({step:'blocked '+command,reason:String(reason)})
    }
    // 对照该条用户消息所属的 turnId，防止相邻交接、真实中断被页面统一隐藏或改写。
    const checkHandover = async (sid,expected)=>{
      const labels = {delegated:'已交给子会话',reassigned:'已重新安排',interrupted:'已中断',
        delegationFailed:'未能交给子会话',delegationUnconfirmed:'尚未确认子会话是否已启动'}
      const {items} = await ipc('chat_journal_snapshot',{sessionId:sid})
      const recorded = items.filter(i=>i.body.kind==='status' && i.body.presentation in labels).map(i=>({
        state:i.body.presentation,turn:i.turnId,
        input:items.find(m=>m.turnId===i.turnId && m.body.kind==='message' && m.body.role==='user')?.body.text
      }))
      const visible = await page.eval(names=>Array.from(document.querySelectorAll('.chat-meta'))
        .filter(el=>el.getClientRects().length).map(el=>el.innerText.trim()).filter(t=>names.includes(t)),Object.values(labels))
      log({step:'codex-handover',expected,recorded,visible})
      assert.deepEqual(visible,expected.map(([state])=>labels[state]))
      assert.deepEqual(recorded.map(r=>[r.state,r.input]),expected)
    }
    async function begin() {
      assert.equal((await ipc('get_settings')).delegation_enabled,undefined)
      if (scenario==='ordinary') {
        await click('打开设置')
        await show('settings')
        assert.ok(!(await page.dump()).some(t=>t.includes('会话委派')))
        await click('返回应用')
      }
      await poll(()=>seen('[data-testid=nsp-agent]'),'new session')
      if (provider==='codex') {
        await click('','[data-testid=nsp-agent]')
        await click('Codex')
        await poll(()=>seen('[data-testid=nsp-option-approval]'),'Codex selected')
        await sleep(420)
      }
      if (scenario==='ordinary') await show('new-session')
      assert.ok(!(await page.dump()).some(t=>/只协调|允许子会话写入/.test(t)))
      if (scenario.startsWith('explicit-')) {
        await click('','[data-testid=nsp-option-model]')
        await click(provider==='claude'?'Sonnet':'GPT-5.5')
        await sleep(180)
      }
      if (provider==='claude') {
        await click('权限')
        await click('请求批准\nDefault')
      } else {
        await click('','[data-testid=nsp-option-approval]')
        await click(askMode?'请求批准\nAsk for approval':'只读\nRead Only')
      }
      await click('开始')
      const parent = await poll(()=>sessions().find(s=>s.provider===provider && s.status==='waiting' && s.launch_args),'ordinary')
      const sid = parent.id
      assert.equal(parent.profile,'probe')
      const options = JSON.parse(parent.launch_args)
      assert.equal(options['meowo.coordinator'],undefined)
      assert.equal(options['meowo.coordinatorWrite'],undefined)
      if (provider==='claude') assert.equal(options.permission,'default')
      else assert.equal(options.approval,askMode?'ask':'readOnly')
      await poll(()=>seen('textarea[aria-label="发送消息给 Agent"]'),'composer')
      await show('01-normal')
      assert.ok(!await seen('.delegation-dock'))
      if (scenario==='ordinary' || automatic) {
        await send(small)
        const first = await poll(()=>rows.find(r=>r.received?.includes(small)),'small request')
        assert.equal(first.agent,provider)
        assert.ok(first.tools.includes(provider==='claude'?'mcp__lead__dispatch':'meowo_dispatch'))
        assert.ok(first.tools.includes(provider==='claude'?'Read':'exec_command'))
        await poll(()=>actor(sid).status==='waiting','small reply')
        assert.equal(await state(sid),null)
        assert.equal(sessions().length,1)
        await show('02-discussion')
      }
      if (switchModel) {
        await click('切换模型')
        await sleep(220)
        await click(provider==='claude'?'Sonnet':'GPT-5.5')
        await poll(()=>actor(sid).launch_args?.toLowerCase().includes(provider==='claude'?'sonnet':'gpt-5.5'),'changed model')
        await show('changed-model')
      }
      return sid
    }

    async function upgradeAccess(sid) {
      const original = sample(cwd)
      await send(first)
      await ready(sid,'waiting',1)
      await send(answer)
      const old = await ready(sid,'submitted',2)
      assert.equal(old.workspaceWrite,false)
      await send(edit)
      await permission(false)
      await poll(()=>rows.some(r=>JSON.stringify(r.result)?.includes('delegation/denied')),'denied upgrade')
      await poll(()=>actor(sid).status==='waiting','still available')
      assert.deepEqual(await state(sid),old)
      assert.deepEqual(sample(cwd),original)
      await show('old-task-kept')
      await send(edit)
      await permission(true)
      const d = await ready(sid,'submitted',4)
      assert.equal(d.generation,2)
      assert.equal(d.workspaceWrite,true)
      assert.equal(d.taskId,old.taskId)
      assert.equal(d.model,old.model)
      assert.notEqual(d.childNativeId,old.childNativeId)
      assert.equal(actor(old.childId).status,'ended')
      assert.equal((await state(old.childId)).workspaceWrite,false)
      assert.equal(sessions().length,3)
      const request = rows.find(r=>r.msg?.version===4 && r.msg.kind==='request')
      assert.equal(request.msg.goal,first)
      assert.deepEqual(request.msg.previousDecisions,[answer,edit])
      assert.deepEqual(request.msg.previousResult,{body:old.events.at(-1).body,evidence:old.events.at(-1).evidence})
      const current = sample(cwd)
      assert.notEqual(original.sha256,current.sha256)
      assert.deepEqual(current.lines,original.lines.with(3,original.lines[1]))
      assert.ok(d.events.at(-1).evidence.includes(current.sha256))
      log({step:'upgrade-verified',original,current})
      await dock()
      await show('write-upgraded')
    }

    async function ordinary(sid) {
      await start(first)
      const firstTask = await ready(sid,'waiting',1)
      assert.equal(firstTask.workspaceWrite,false)
      assert.equal(firstTask.events.at(-1).body,ask)
      await show('03-question')
      await openChild()
      await dock()
      assert.ok(!await seen('.tasks-panel textarea'))
      await assertRejected('delegation_act',{sessionId:firstTask.childId,action:{kind:'answer',id:randomUUID(),
        dispatchId:firstTask.dispatchId,version:1,body:'不能冒充主会话',evidence:null}},/delegation\/(conflict|locked|invalid|unsupported|wrong_session)/)
      await show('04-child')
      await backToParent()
      await dock()
      await type('答复',answer)
      await click('发送答复')
      const one = await ready(sid,'submitted',2)
      assert.equal(one.childId,firstTask.childId)
      assert.match(one.events.at(-1).evidence,/A01/)
      await show('05-first')
      await type('修改要求',revision)
      await click('退回修改')
      const two = await ready(sid,'submitted',3)
      assert.equal(two.childNativeId,firstTask.childNativeId)
      assert.deepEqual(two.events.map(e=>e.kind),['request','question','answer','result','revise','result'])
      assert.ok(two.events.every(e=>e.delivery==='acked'))
      assert.equal(two.events.filter(e=>e.evidence).length,2)
      assert.match(two.events.at(-1).evidence,/B02/)
      await show('06-second')
      await click('验收')
      await ready(sid,'accepted',3)
      await show('07-accepted')
    }

    async function priority(sid) {
      const releaseParent = block('parent'),releaseWorker = block('worker'),releaseTool = block('tool')
      await start(again)
      await poll(()=>rows.some(r=>r.msg?.goal===again),'second worker')
      const active = await ready(sid,'running',1)
      assert.equal(active.workspaceWrite,false)
      const [old] = (await ipc('delegation_history',{sessionId:sid})).filter(t=>t.goal===first)
      await openTask(old)
      await click('记录')
      await poll(()=>seen('.task-record .delegation-evidence'),'history')
      await show('08-history')
      await openChild()
      assert.equal(await page.eval(()=>document.querySelector('.delegation-name')?.innerText),first)
      await show('08-history-child')
      await backToParent()
      await openTask(active)
      await send(hold)
      await poll(()=>rows.some(r=>r.received?.includes(hold)),'parent busy')
      await send(urgent)
      // Claude 按原生插话能力立即接收，其他协议可走持久队列。两种情况下均须先处理用户句子。
      await poll(()=>page.eval(text=>document.body.innerText.includes(text),urgent),'visible user input')
      log({step:'user-interjection',queue:await ipc('prompt_queue_list',{sessionId:sid})})
      releaseWorker()
      // 进展只落库，不唤醒主会话。面板里能直接看到。
      await wait(sid,'progress recorded',d=>d.events.some(e=>e.kind==='progress' && e.delivery==='recorded'))
      await click('记录')
      await poll(()=>page.eval(()=>document.querySelector('.task-record')?.innerText.includes('正在核对缺失字段')),'visible progress')
      await show('09-progress')
      releaseParent()
      await poll(()=>rows.some(r=>r.received?.includes(urgent)),'user interjection handled')
      await poll(()=>actor(sid).status==='waiting','parent idle')
      assert.ok(!rows.some(r=>r.received?.includes('正在核对缺失字段')))
      await ready(sid,'running',1)
      await dock()
      await show('10-priority')
      await click('暂停')
      const paused = await ready(sid,'paused',1)
      assert.equal(actor(paused.childId).status,'ended')
      assert.equal(paused.canReassign,false)
      releaseTool()
      await show('11-paused')
      await click('继续')
      const resumed = await ready(sid,'waiting',2)
      assert.equal(resumed.childNativeId,paused.childNativeId)
      assert.equal(resumed.childId,paused.childId)
      assert.ok(actor(resumed.childId).pid)
      await show('12-resumed')
      // 之前的进展随这次提问一起带给主会话。
      const carried = rows.filter(r=>r.role==='parent').flatMap(r=>r.reports).find(r=>r.kind==='question' && r.goal===again)
      assert.deepEqual(carried.progress,['正在核对缺失字段。'])
      await openChild()
      await send(direct)
      const changed = await ready(sid,'waiting',3)
      assert.equal(changed.childId,resumed.childId)
      const journal = await ipc('chat_journal_snapshot',{sessionId:resumed.childId})
      const userText = journal.items.filter(i=>i.body.role==='user').map(i=>i.body.text)
      const bubbles = await page.eval(()=>Array.from(document.querySelectorAll('.chat-user-clip'),e=>e.innerText))
      log({step:'child-input',userText,bubbles})
      assert.deepEqual(userText,[direct])
      assert.deepEqual(bubbles,[direct])
      await show('12-child-input')
      await backToParent()
      await dock()
      await click('停止')
      await click('确认停止')
      const stopped = await ready(sid,'stopped',4)
      assert.ok(stopped.canReassign)
      assert.equal(actor(stopped.childId).status,'ended')
      await show('13-stopped')
      const releaseNext = block('tool')
      await send(retry)
      const next = await wait(sid,'reassigned',d=>d.generation===2 && d.events.filter(e=>e.kind==='progress' && e.delivery==='recorded').length===2)
      assert.notEqual(next.childNativeId,stopped.childNativeId)
      assert.equal(next.taskId,stopped.taskId)
      assert.equal(next.workspaceWrite,false)
      await show('14-reassigned')
      await ipc('stop_acp_session',{sessionId:sid})
      await poll(()=>actor(sid).status==='ended','parent closed')
      releaseNext()
      await wait(sid,'parent offline',d=>d.events.some(e=>e.kind==='idle' && e.delivery==='pending'))
      await show('15-offline')
      await ipc('reopen_chat_session',{sessionId:sid})
      await ready(sid,'idle',4)
      await show('16-reopened')
      assert.ok(await page.eval(([a,b])=>document.body.innerText.includes(a) && document.body.innerText.includes(b),[hold,urgent]))
      await dock()
      await type('补充要求',supplement)
      await click('发送补充')
      const after = await ready(sid,'submitted',5)
      assert.equal(after.childNativeId,next.childNativeId)
      assert.equal(after.events.at(-2).body,supplement)
      assert.equal(after.events.at(-1).kind,'result')
      await click('验收')
      await ready(sid,'accepted',5)
      await show('16-supplement')
      const idle = after.events.filter(e=>e.kind==='idle' && e.version===next.version)
      assert.equal(idle.length,1)
      assert.equal(idle[0].senderId,next.childId)
      assert.equal(idle[0].targetId,sid)
      assert.equal(idle[0].delivery,'acked')
      const reports = rows.filter(r=>r.role==='parent').flatMap(r=>r.reports)
      assert.equal(reports.filter(r=>r.kind==='idle' && r.version===next.version && r.body===idle[0].body).length,1)
      const history = await ipc('delegation_history',{sessionId:sid})
      assert.equal(history.length,2)
      assert.equal(history[1].state,'accepted')
      assert.equal(history[1].events.filter(e=>e.evidence).length,2)
    }

    async function coordinator(sid) {
      await send(coordinate)
      const active = await ready(sid,'waiting',1)
      await assertRejected('delegation_act',{sessionId:sid,action:{kind:'complete',id:randomUUID(),dispatchId:active.dispatchId,
        version:active.version,body:'不能代替模型核对',evidence:null}},/delegation\/(invalid|locked|unsupported)/)
      await assertRejected('set_session_launch_selection',{sessionId:sid,option:'model',choice:'another'},/delegation\/(active|locked)/)
      await assertRejected('set_session_launch_selection',{sessionId:sid,option:'meowo.coordinatorWrite',choice:'1'},/delegation\/locked/)
      await assertRejected('clear_chat_context',{sessionId:sid},/delegation\/(active|locked)/)
      await show('17-questions')
      if (provider==='claude') assert.ok(await page.eval(()=>document.body.innerText.includes('安排子任务')))
      await send(format)
      const task = await ready(sid,'accepted',3)
      assert.equal(active.dispatchId,task.dispatchId)
      assert.equal(task.goal,limited)
      assert.equal(task.workspaceWrite,false)
      assert.deepEqual(task.events.map(e=>e.kind),['request','question','answer','result','revise','result','complete'])
      assert.deepEqual(task.events.map(e=>e.senderId),[sid,task.childId,sid,task.childId,sid,task.childId,sid])
      assert.deepEqual(task.events.slice(0,-1).filter(e=>e.delivery!=='acked'),[])
      assert.equal(task.events.at(-1).delivery,'recorded')
      assert.match(task.events.at(-1).body,/第 4 行/)
      const calls = rows.filter(r=>r.role==='parent' && r.reply?.name)
      const prefix = provider==='claude'?'mcp__lead__':'meowo_'
      assert.deepEqual(calls.map(r=>r.reply.name),['dispatch','reply','reply','reply'].map(n=>prefix+n))
      if (provider==='codex') for (const r of calls.slice(1)) assert.deepEqual(r.tools,coordination)
      assert.ok(rows.some(r=>r.received?.includes('采用年月日格式')))
      const original = actor(sid)
      if (scenario.startsWith('explicit-')) {
        assert.match(task.model,provider==='claude'?/sonnet/:/^gpt-5\.5$/)
      }
      assert.ok(rows.filter(r=>r.role!=='auxiliary').every(r=>r.agent===provider && r.model===task.model))
      await dock()
      await show('18-coordinated')
      assert.ok(await page.eval(()=>document.body.innerText.includes('主会话已核对')))
      await poll(()=>actor(sid).status==='waiting','parent ready')
      await send(nextTask)
      const next = await ready(sid,'accepted',1)
      assert.notEqual(next.childNativeId,task.childNativeId)
      assert.equal(next.model,task.model)
      assert.equal(next.events.at(-1).kind,'complete')
      await show('19-final')
      const previous = rows.length
      await send(small)
      const restored = await poll(()=>rows.slice(previous).find(r=>r.received?.includes(small)),'normal chat after acceptance')
      assert.ok(restored.tools.includes(provider==='claude'?'Read':'exec_command'))
      assert.ok(restored.tools.includes(prefix+'dispatch'))
      assert.equal(restored.model,task.model)
      assert.equal(original.cc_session_id,actor(sid).cc_session_id)
      await poll(()=>actor(sid).status==='waiting','parent finished')
      const journal = await ipc('chat_journal_snapshot',{sessionId:sid})
      assert.deepEqual(journal.items.filter(i=>i.body.role==='user').map(i=>i.body.text),[small,coordinate,format,nextTask,small])
      await show('20-restored-parent')
      if (provider==='codex') await checkHandover(sid,[['delegated',coordinate],['delegated',nextTask]])
      const result = snap('checked')
      assert.equal(result.sessions.length,3)
      assert.equal(result.runs.length,2)
      assert.equal(result.dispatches.length,2)
      assert.ok(result.sessions.every(s=>s.provider===provider && s.profile==='probe' && s.cwd===cwd))
    }

    try {
      if (recoveryCases.includes(scenario)) return await recovery(scenario,{
        begin,ipc,state,click,type,show,send,actor,wait,ready,log,block,rows,page,start,dock,openChild,backToParent,coordination,
        sessions,reboot,db,assertRejected,cwd,provider,checkHandover
      })
      if (scenario.startsWith('workspace-')) {
        return await workspaceTask({scenario,home,cwd,ipc,page,poll,wait,sessions,state,send,click,show,log,rows,seen,openTask})
      }
      const sid = await begin()
      if (scenario==='interrupt') {
        const release = block('parent')
        await send(hold)
        await poll(()=>rows.some(r=>r.received?.includes(hold)),'ordinary user turn')
        await click('中断')
        await poll(()=>actor(sid).status==='waiting','user interrupt')
        release()
        assert.equal(await state(sid),null)
        await show('user-interrupted')
        await checkHandover(sid,[['interrupted',hold]])
        return
      }
      if (automatic) return await coordinator(sid)
      if (scenario.startsWith('multi-')) {
        return await multiTask({sid,provider,cwd,ipc,page,poll,send,click,type,show,log,rows,block,seen,sessions,actor,openTask,coordination,out})
      }
      if (upgrade) return await upgradeAccess(sid)
      if (scenario.startsWith('file')) return await fileTask({provider,cwd,sid,start,send,ready,show,log,rows})
      if (scenario==='denied-claude' || scenario==='read-only') {
        await send(edit)
        if (provider==='claude') await permission(false)
        const reason = provider==='claude'?'delegation/denied':'delegation/readonly'
        await poll(async ()=>rows.some(r=>JSON.stringify(r.result)?.includes(reason))
          || (await ipc('get_chat_history',{sessionId:sid,offset:0})).acpFailure?.message===reason,reason)
        assert.equal(sessions().length,1)
        assert.equal(await state(sid),null)
        assert.ok(!rows.some(r=>r.role==='worker'))
        if (provider==='codex') {
          await poll(()=>page.eval(()=>document.body.innerText.includes('当前会话只读')),'localized restriction')
        }
        await show('write-denied')
        if (provider==='codex') await checkHandover(sid,[['delegationFailed',edit]])
        return
      }
      await ordinary(sid)
      await priority(sid)
      const result = snap('checked')
      assert.ok(result.sessions.every(s=>s.cwd===cwd && s.profile==='probe'))
      assert.deepEqual(result.events.filter(e=>!['acked','recorded'].includes(e.delivery)),[])
      assert.ok(result.events.filter(e=>e.kind==='result').every(e=>e.evidence))
      assert.equal(result.runs.length,2)
      assert.equal(result.dispatches.length,3)
      assert.equal(result.sessions.length,4)
      assert.equal(new Set(result.sessions.map(s=>s.cc_session_id)).size,4)
      assert.equal(result.runs.filter(r=>r.accepted_at).length,2)
      log({step:'complete',sessions:result.sessions.length,events:result.events.length})
    } catch(e) {
      console.error(await page.dump())
      snap('failure')
      const sid = sessions()[0]?.id
      if (sid) {
        const history = await ipc('get_chat_history',{sessionId:sid,offset:0})
        log({step:'failure-interaction',pending:await ipc('pending_interaction',{sessionId:sid}),
          review:history.pendingReview,blocked:history.screenBlockedKind,failure:history.acpFailure})
      }
      throw e
    } finally {
      clearInterval(transitions)
      db.close()
    }
  })
  writeFileSync(join(dir,'PASS'),'Real desktop + loopback model '+scenario+'\n')
}
