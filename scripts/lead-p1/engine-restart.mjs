// 在切回旧线程的事务提交后立即结束隔离宿主。启动前模拟 WebView 丢失尚未刷盘的草稿。
import assert from 'node:assert/strict'
import { appendFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { reply } from './plain-reply.mjs'
import { desktop, poll } from './runtime.mjs'

const [root,output] = process.argv.slice(2)
const BOX = 'textarea[aria-label="发送消息给 Agent"]'
const DRAFT = '写了一半的草稿'
const rows = []
let dir
const log = e=>{ console.log(JSON.stringify(e).slice(0,420)); if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n') }
const onModel = async (path,body,res)=>{
  const text = JSON.stringify(body.messages ?? body.input)
  const row = {path,model:body.model,marks:[...new Set(text.match(/QX-\d/g) ?? [])]}
  rows.push(row); log({step:'request',...row}); reply(path,body,res)
}
await desktop(root,output,onModel,async ({ipc,page,shot,home,out,cwd,reboot})=>{
  dir = out
  const db = new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
  const sessions = ()=>db.prepare('SELECT id,provider,profile,status,cc_session_id,launch_args FROM sessions ORDER BY id').all()
  const row = ()=>sessions()[0]
  const idle = ()=>poll(()=>row()?.status==='waiting','idle',25000)
  const got = (path,mark)=>rows.filter(r=>r.path===path && r.marks.includes(mark))
  const say = async (path,text,mark)=>{ await ipc('send_acp_prompt',{sessionId:row().id,text,attachments:null}); await poll(()=>got(path,mark).length,mark,25000); await idle(); await sleep(600) }
  const box = ()=>page.eval(sel=>document.querySelector(sel)?.value,BOX)
  await ipc('new_session',{cwd,provider:'kimi',options:{'meowo.ui':'chat'}})
  await poll(()=>row()?.status==='waiting','session',40000)
  await say('/v1/chat/completions','第一句 QX-1','QX-1')
  await page.eval(id=>{ location.search = '?sessionId='+id },row().id).catch(()=>{})
  await poll(()=>page.eval(sel=>!!document.querySelector(sel)?.getClientRects().length,BOX).catch(()=>false),'composer',20000)
  await sleep(1500)
  const state=async step=>{
    const text=await box(),stored=await page.eval(()=>Object.keys(localStorage).filter(k=>k.startsWith('meowo-chat-draft:')).map(k=>[k,JSON.parse(localStorage.getItem(k)).prompt]))
    log({step,text,stored})
    return {text,stored}
  }
  await page.type('发送消息给 Agent',DRAFT)
  const typed=await state('typed')
  assert.equal(typed.text,DRAFT,'before any switch')

  const sid=row().id, native=row().cc_session_id
  const move = (from,provider)=>ipc('switch_session_engine',{sessionId:sid,from,provider,source:null,model:null})
  await move('kimi','codex')
  await say('/v1/responses','第二句 QX-2','QX-2')
  await sleep(1200)
  const codex=row().cc_session_id
  const prepared=await state('before return')
  assert.equal(prepared.text,DRAFT)
  assert.deepEqual(prepared.stored,[['meowo-chat-draft:'+sid,DRAFT]])
  // 仅在隔离目录里模拟 WebView 丢掉最后一次 localStorage 写入。
  await page.eval(id=>localStorage.removeItem('meowo-chat-draft:'+id),sid)
  void move('codex','kimi').catch(()=>{})
  await poll(()=>row().provider==='kimi','swapped',30000)
  const stopped=row()
  log({step:'stopped',stopped})
  assert.equal(stopped.cc_session_id,native)
  const ids=await reboot()
  log({step:'restarted',ids,row:row()})
  await state('immediately after restart')
  await ipc('reopen_chat_session',{sessionId:sid})
  await page.eval(id=>{ location.search = '?sessionId='+id },sid).catch(()=>{})
  await poll(()=>page.eval(sel=>!!document.querySelector(sel)?.getClientRects().length,BOX).catch(()=>false),'composer',20000)
  await sleep(1200)
  await state('after reopening')
  await shot('after-restart')
  log({step:'draft',text:await box(),status:row().status,sessions:sessions().length})
  assert.equal(await box(),DRAFT)
  assert.equal(sessions().length,1)
  assert.equal(row().cc_session_id,native)
  assert.equal(db.prepare('SELECT native_id FROM session_bindings WHERE provider=?').get('codex').native_id,codex)
  await say('/v1/chat/completions','第三句 QX-3','QX-3')
  assert.ok(got('/v1/chat/completions','QX-3')[0].marks.includes('QX-2'))
  log({step:'PASS'}); db.close()
})
