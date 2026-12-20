import assert from 'node:assert/strict'
import { DatabaseSync } from 'node:sqlite'
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import { randomUUID } from 'node:crypto'
import { setTimeout as sleep } from 'node:timers/promises'
import { poll } from './runtime.mjs'
import { again, supplement, probe, status, retry, nextTask } from './model.mjs'

export const recoveryCases = ['queue','reassign','clear','profile','legacy','draft','limits','role','role-codex','restart','unbound',
  'progress-codex','progress-claude','result-codex','result-claude']

export async function recovery(scenario,actions) {
  const {begin,ipc,state,click,type,show,send,actor,wait,ready,log,block,rows,page,dock,
    start,sessions,reboot,db,assertRejected,provider,cwd} = actions
  const sid = await begin()
  if (/^(progress|result)-/.test(scenario)) return await deliveryAfterSwitch(scenario.split('-')[0])
  const request = {sessionId:sid,goal:again,retryOf:null,requestId:randomUUID()}
  if (scenario==='unbound') return await unknownStart()
  const release = block('tool')
  if (scenario==='restart') {
    const race = [request,request,...Array.from({length:3},()=>({...request,requestId:randomUUID()}))]
    const results = await Promise.allSettled(race.map(r=>ipc('probe_reserved_dispatch',r)))
    log({step:'concurrent',results:results.map(r=>r.value?.dispatchId ?? r.reason?.message)})
    const ids = new Set(results.filter(r=>r.value).map(r=>r.value.dispatchId))
    assert.equal(ids.size,1)
    assert.ok(results.slice(0,2).every(r=>r.status==='fulfilled'))
  } else await start(again)
  const task = await wait(sid,'progress',d=>d.events.some(e=>e.kind==='progress' && e.delivery==='acked'))
  assert.equal(task.workspaceWrite,false)
  if (scenario.startsWith('role')) return await role()
  const history = await ipc('get_chat_history',{sessionId:sid,offset:0})
  assert.equal(history.busySubagents,0)
  const input = ()=>page.eval(()=>document.querySelector('.delegation-panel textarea')?.value)
  if (scenario==='profile') return await profile()
  if (scenario==='legacy') return await legacy()
  if (scenario==='draft') return await draft()
  if (scenario==='limits') return await limits()
  if (scenario==='restart') return await restart()

  const texts = scenario==='clear'?[supplement]:
    ['只读分析，禁止修改原始数据。','只看 2026 年。','列出空值。','输出一张表。','加上日期列。',supplement]
  for (const [i,body] of texts.entries()) {
    await type('补充要求',body)
    await click('发送补充')
    await wait(sid,'queued answer',d=>d.version===i+2 && d.events.some(e=>e.body===body && e.delivery==='pending'))
    await poll(async ()=>await input()==='','cleared sent text')
  }
  await show('queued')
  if (scenario==='clear') {
    await assertRejected('clear_chat_context',{sessionId:sid},/delegation\/active/)
    const change = {option:'meowo.ui',choice:'cli'}
    await assertRejected('set_session_launch_selection',{sessionId:sid,...change},/delegation\/active/)
    await assertRejected('set_session_launch_selection',{sessionId:task.childId,...change},/delegation\/locked/)
  }
  let next
  if (scenario==='reassign') {
    await click('停止')
    await click('确认停止')
    await ready(sid,'stopped',8)
    release()
    await show('stopped')
    await send(retry)
    next = await ready(sid,'idle',8)
    assert.equal(next.generation,2)
    assert.equal(next.taskId,task.taskId)
    assert.notEqual(next.childNativeId,task.childNativeId)
  } else {
    release()
    next = await ready(sid,'submitted',texts.length+1)
    assert.equal(next.childNativeId,task.childNativeId)
  }
  const incoming = rows.filter(r=>r.msg?.version===next.version && !r.output)
  assert.equal(incoming.length,1)
  const {msg} = incoming[0]
  log({step:'latest input',msg})
  await show('delivered')
  if (scenario==='reassign') await actions.checkHandover(sid,[['delegated',again],['reassigned',retry]])
  assert.equal(msg.source,'parent')
  assert.equal(msg.kind,scenario==='reassign'?'request':'answer')
  assert.equal(msg.instruction,scenario==='reassign'?'':texts.at(-1))
  assert.deepEqual(msg.previousDecisions,scenario==='reassign'?texts:texts.slice(0,-1))

  async function draft() {
    const draft = '仅保留编号，不要处理金额。'
    await type('补充要求',draft)
    assert.equal(await input(),draft)
    await show('draft-running')
    release()
    await ready(sid,'idle',1)
    await show('draft-idle')
    assert.equal(await input(),draft)
    await click('打开子会话')
    await poll(()=>page.eval(()=>document.querySelector('.delegation-link')?.innerText.includes('返回主会话')),'child after draft')
    await click('返回主会话')
    await poll(()=>page.eval(()=>document.querySelector('.delegation-link')?.innerText.includes('打开子会话')),'parent after draft')
    await dock()
    await show('draft-returned')
    assert.equal(await input(),draft)
    assert.ok(!rows.some(r=>r.msg?.instruction===draft))
  }

  async function limits() {
    // 先超过累计 UTF-8 预算，再超过单条字符上限。两次均不得改变先前排队的要求。
    const body = '核'.repeat(12000)
    await type('补充要求',body)
    await click('发送补充')
    await wait(sid,'first large answer',d=>d.version===2)
    await poll(async ()=>await input()==='','cleared first answer')
    const next = '验'.repeat(12000)
    await type('补充要求',next)
    await click('发送补充')
    await poll(()=>page.eval(()=>document.querySelector('.delegation-panel [role=alert]')?.innerText.includes('63 KiB')),'context limit')
    assert.equal(await input(),next)
    await show('cumulative-budget')
    const extra = '缩'.repeat(4385)
    await type('补充要求',extra)
    assert.equal((await input()).length,16385)
    assert.ok(await page.eval(()=>!!document.querySelector('.delegation-panel textarea[aria-invalid=true]') &&
      !!document.querySelector('.delegation-panel button.btn-primary:disabled')))
    const d = await state(sid)
    assert.equal(d.version,2)
    assert.equal(d.events.at(-1).body,body)
    assert.equal(d.events.at(-1).delivery,'pending')
    await show('single-budget')
  }

  async function legacy() {
    await click('暂停')
    const prior = await ready(sid,'paused',1)
    release()
    await ipc('stop_acp_session',{sessionId:sid})
    await poll(()=>actor(sid).status==='ended','main session closed')
    const calls = rows.length
    // 仅在本场景的宿主完全退出后，留存新表原件并让本次空库呈现旧版缺表状态。
    // 保留真实 CLI 产生的父子会话、任务目标与每一条回执，不捏造成功、身份或状态。
    log({step:'legacy-reboot',...await reboot(path=>{
      assert.equal(path,join(cwd,'../.meowo/board.db'))
      assert.ok(existsSync(join(cwd,'../probe-only')))
      const fixture = new DatabaseSync(path,{timeout:2000})
      try {
        assert.deepEqual(fixture.prepare('SELECT id FROM sessions ORDER BY id').all().map(r=>r.id),[sid,prior.childId])
        fixture.exec('BEGIN IMMEDIATE; ALTER TABLE delegation_models RENAME TO probe_saved_models; '+
          'ALTER TABLE delegation_grants RENAME TO probe_saved_grants; COMMIT')
      } finally { fixture.close() }
    })})
    const old = await state(sid)
    assert.deepEqual(old,{...prior,model:null})
    assert.deepEqual(await ipc('delegation_history',{sessionId:sid}),[old])
    assert.equal(old.provider,'codex')
    await click('','.chat-sidebar-item[data-session-id="'+sid+'"]')
    await dock()
    await poll(()=>page.eval(()=>document.body.innerText.includes('旧任务未记录模型，无法继续执行。可以查看记录或停止任务。')),'missing model in history')
    assert.ok(!await page.eval(()=>Array.from(document.querySelectorAll('.delegation-panel button')).some(e=>e.innerText==='继续')))
    await show('legacy-history')
    await assertRejected('reopen_chat_session',{sessionId:sid},/delegation\/model/)
    await assertRejected('reopen_chat_session',{sessionId:prior.childId},/delegation\/(model|locked)/)
    await assertRejected('delegation_act',{sessionId:sid,action:{id:randomUUID(),dispatchId:prior.dispatchId,
      version:old.version,kind:'resume',body:'',evidence:null}},/delegation\/model/)
    assert.deepEqual(await state(sid),old)
    assert.equal(sessions().length,2)
    assert.ok(sessions().every(s=>s.provider==='codex' && s.profile==='probe' && !s.pid))
    await show('legacy-blocked')
    assert.equal(rows.length,calls)
    await click('停止')
    await click('确认停止')
    const ended = await wait(sid,'legacy termination',d=>d.state==='stopped' && d.canReassign)
    assert.equal(ended.childNativeId,old.childNativeId)
    assert.equal(ended.model,null)
    assert.deepEqual(ended.events.slice(0,-1),old.events)
    assert.equal(ended.events.at(-1).kind,'stop')
    await assertRejected('reopen_chat_session',{sessionId:prior.childId},/delegation\/locked/)
    await show('legacy-stopped')
    assert.equal(rows.length,calls)
    assert.ok(sessions().every(s=>!s.pid))
    const native = actor(sid).cc_session_id
    await ipc('reopen_chat_session',{sessionId:sid})
    await poll(()=>actor(sid).status==='waiting' && actor(sid).pid,'main session available')
    assert.equal(actor(sid).cc_session_id,native)
    assert.equal(actor(sid).provider,old.provider)
    assert.equal(actor(prior.childId).pid,null)
    assert.equal(sessions().length,2)
    assert.deepEqual(await ipc('delegation_history',{sessionId:sid}),[ended])
  }

  async function select(id) {
    await ipc('set_active_profile',{provider,id})
    assert.equal((await ipc('get_settings')).active_profile[provider] ?? null,id)
  }

  async function deliveryAfterSwitch(kind) {
    const progress = kind==='progress'
    const goal = progress?again:nextTask
    // Codex 调用核对工具后会把同一段会话历史连同工具结果一起发回。只统计新输入，
    // 不把这种工具续答算成第二次投递。不能按正文去重，否则会漏掉真正的重复。
    const reports = ()=>rows.filter(r=>r.role==='parent' && r.result===undefined)
      .flatMap(r=>r.reports).filter(r=>r.kind===kind)
    const blocked = ()=>page.eval(()=>document.querySelector('.delegation-blocked')?.innerText)
    // 先等真实执行者发起模型请求，再换账号。进度要等主会话收到后才允许执行者空闲，
    // 否则后来的空闲事件会合并前一条进度，无法单独证明哪一条送达。
    const releaseWorker = block('worker')
    const finish = progress?block('tool'):null
    try {
      await send(goal)
      await poll(()=>rows.some(r=>r.msg?.goal===goal),'worker request')
      await select(null)
      releaseWorker()
      const before = await wait(sid,'pending '+kind,d=>d.events.some(e=>e.kind===kind && e.delivery==='pending'))
      const event = before.events.find(e=>e.kind===kind)
      await show('account-changed')
      assert.equal(reports().length,0)
      assert.equal((await state(sid)).deliveryBlocked,'delegation/profile')
      const hint = '当前账号与任务不符。切回原账号后，更新会在会话空闲时自动发送。'
      await poll(async()=>await blocked()===hint,'account warning')
      assert.ok(!await page.eval(()=>document.querySelector('.delegation-panel')))
      await dock()
      await show(scenario+'-changed')
      assert.equal(await blocked(),hint)
      assert.doesNotMatch(await page.eval(()=>document.querySelector('.delegation-dock').innerText),/probe|delegation\/profile/)
      assert.equal(reports().length,0)
      await select('probe')
      await poll(()=>reports().length>0,'automatic '+kind)
      await wait(sid,'delivered '+kind,d=>d.events.some(e=>e.id===event.id && e.delivery==='acked'))
      await poll(async()=>!await blocked(),'warning cleared')
      if (finish) finish()
      const done = await ready(sid,progress?'idle':'accepted',1)
      assert.equal(done.dispatchId,before.dispatchId)
      assert.equal(done.childNativeId,before.childNativeId)
      assert.equal(done.deliveryBlocked??null,null)
      assert.equal(done.events.filter(e=>e.kind===kind).length,1)
      await show(scenario+'-restored')
      // 已送达后重复切换，不能再次发送、启动新会话或把补送写成用户输入。
      for (const id of [null,'probe',null,'probe']) await select(id)
      await sleep(600)
      assert.deepEqual(await state(sid),done)
      assert.equal(sessions().length,2)
      assert.equal(reports().length,1)
      assert.equal(reports()[0].body,event.body)
      const journal = await ipc('chat_journal_snapshot',{sessionId:sid})
      assert.deepEqual(journal.items.filter(i=>i.body.role==='user').map(i=>i.body.text),[goal])
      log({step:'account-restored',kind,eventId:event.id,received:reports().length,extraSwitches:4})
    } finally {
      releaseWorker()
      finish?.()
    }
  }

  async function profile() {
    await click('暂停')
    const paused = await ready(sid,'paused',1)
    release()
    await show('paused')
    // 两个账号均由本次新建。默认账号使用同一回环模型，不允许悄悄启动另一条线程。
    await select(null)
    await click('继续')
    await poll(()=>page.eval(()=>document.querySelector('.delegation-panel [role=alert]')?.innerText.includes('账号')),'profile warning')
    await show('profile-mismatch')
    const failed = await state(sid)
    assert.equal(failed.state,'paused')
    assert.equal(failed.version,paused.version)
    assert.equal(actor(task.childId).pid,null)
    assert.equal(sessions().length,2)
    assert.equal(failed.events.filter(e=>e.kind==='resume').length,0)
    assert.ok(await page.eval(()=>!!document.querySelector('.delegation-state[data-state=paused]')))
    await select('probe')
    await click('继续')
    const resumed = await ready(sid,'waiting',2)
    assert.equal(resumed.childNativeId,task.childNativeId)
    assert.equal(resumed.childId,task.childId)
    assert.ok(actor(task.childId).pid)
    assert.equal(resumed.events.filter(e=>e.kind==='resume' && e.delivery==='acked').length,1)
    assert.equal(rows.filter(r=>r.msg?.kind==='resume' && !r.output).length,1)
    await show('profile-recovered')
  }

  async function role() {
    const marker = join(cwd,'parent-check.txt')
    const first = actor(sid)
    for (const restored of [false,true]) {
      if (restored) {
        await ipc('stop_acp_session',{sessionId:sid})
        await poll(()=>actor(sid).status==='ended','parent stopped')
        await ipc('reopen_chat_session',{sessionId:sid})
        await poll(()=>actor(sid).pid && actor(sid).status==='waiting','parent reopened')
        assert.equal(actor(sid).cc_session_id,first.cc_session_id)
      }
      await assertRejected('set_session_launch_selection',{sessionId:sid,option:'permission',choice:'default'},/delegation\/(active|locked)/)
      assert.equal(existsSync(marker),false)
      const offset = rows.length
      await send(probe)
      const attempted = await poll(()=>rows.slice(offset).find(r=>r.reply?.name),'attempt parent write')
      assert.equal(attempted.model,task.model)
      if (provider==='codex') assert.deepEqual(attempted.tools,['meowo_reply','meowo_status'])
      const denial = await poll(()=>rows.slice(offset).find(r=>r.role==='parent' && r.result),'write rejected')
      if (provider==='claude') {
        assert.ok(denial.denied)
        assert.match(JSON.stringify(denial.result),/协调|denied|blocked/i)
      } else assert.match(JSON.stringify(denial.result),/unsupported|not found|not available/i)
      assert.equal(existsSync(marker),false)
      await poll(()=>actor(sid).status==='waiting','parent available')
      await show(restored?'restored-denied':'restricted-denied')
    }
    const offset = rows.length
    await send(status)
    await poll(()=>rows.slice(offset).some(r=>r.reply?.name?.endsWith('status')),'status after denial')
    await poll(()=>rows.slice(offset).some(r=>JSON.stringify(r.result)?.includes('running')),'status returned')
    assert.equal(existsSync(marker),false)
    await show('restricted-status')
    release()
  }

  async function restart() {
    await ipc('stop_acp_session',{sessionId:sid})
    await poll(()=>actor(sid).status==='ended','parent closed')
    release()
    await wait(sid,'queued idle',d=>d.events.some(e=>e.kind==='idle' && e.delivery==='pending'))
    await show('standby')
    log({step:'reboot',...await reboot()})
    await ipc('reopen_chat_session',{sessionId:sid})
    await wait(sid,'delivered',d=>d.events.some(e=>e.kind==='idle' && e.delivery==='acked'))
    const repeated = await ipc('probe_reserved_dispatch',request)
    assert.equal(repeated.dispatchId,task.dispatchId)
    assert.equal(repeated.childNativeId,task.childNativeId)
    assert.equal(sessions().length,2)
    await ipc('delegation_act',{sessionId:sid,action:{kind:'answer',id:randomUUID(),dispatchId:task.dispatchId,version:1,body:supplement,evidence:null}})
    const final = await wait(sid,'submitted',d=>d.events.some(e=>e.kind==='result' && e.delivery==='acked'))
    assert.equal(final.childNativeId,task.childNativeId)
    assert.equal(rows.flatMap(r=>r.reports??[]).filter(r=>r.kind==='idle' && r.version===1).length,1)
    await show('delivered')
  }

  async function unknownStart() {
    // 在登记落盘而尚未绑定子会话的窗口内中断。本次 IPC 可能随宿主退出，不能当作成功回执。
    const command = ipc('probe_reserved_dispatch',request).catch(e=>e.message)
    let reserved
    for (let i=0;i<200;i++) {
      if (db.prepare("SELECT 1 FROM sqlite_schema WHERE name='delegation_dispatches'").get()) {
        reserved = db.prepare("SELECT * FROM delegation_dispatches WHERE state='reserved'").get()
        if (reserved) break
      }
      await sleep(4)
    }
    assert.ok(reserved,'did not catch reservation')
    assert.equal(reserved.child_id,null)
    log({step:'unbound',reserved})
    log({step:'reboot',...await reboot()})
    await ipc('reopen_chat_session',{sessionId:sid})
    const d = await ipc('probe_reserved_dispatch',request)
    assert.equal(d.dispatchId,reserved.dispatch_id)
    assert.equal(d.state,'reserved')
    assert.equal(d.childId,null)
    assert.equal(d.canReassign,false)
    await assertRejected('probe_reserved_dispatch',{...request,requestId:randomUUID(),retryOf:d.dispatchId},/delegation\/(locked|conflict)/)
    await assertRejected('probe_reserved_dispatch',{...request,requestId:randomUUID(),goal:'另起一件'},/delegation\/(locked|conflict)/)
    await command
    await show('unknown-start')
    assert.equal(rows.filter(r=>r.role==='worker').length,0)
  }
}
