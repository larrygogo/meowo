// 换引擎时目标进程起不来：退回原来的引擎，草稿和排队的消息都在。随后从界面菜单完成一次切换。
import assert from 'node:assert/strict'
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { reply } from './plain-reply.mjs'
import { desktop, poll } from './runtime.mjs'

const [root,output] = process.argv.slice(2)
const BOX = 'textarea[aria-label="发送消息给 Agent"]'
const DRAFT = '/src/chat.ts 这个文件现在在哪里？QX-7'
const rows = []
let dir
const log = e=>{ console.log(JSON.stringify(e).slice(0,420)); if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n') }
const onModel = async (path,body,res)=>{
  const text = JSON.stringify(body.messages ?? body.input)
  const row = {path,model:body.model,marks:[...new Set(text.match(/QX-\d/g) ?? [])]}
  rows.push(row); log({step:'request',...row}); reply(path,body,res)
}
await desktop(root,output,onModel,async ({ipc,page,shot,home,out,cwd})=>{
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
  await page.type('发送消息给 Agent',DRAFT)

  // 第一次用 Codex，配置坏了起不来。
  const configs = [join(home,'.codex/config.toml'),join(home,'.meowo/profiles/codex/probe/config.toml')]
  const good = configs.map(f=>readFileSync(f))
  for (const f of configs) writeFileSync(f,'这不是合法配置 = = [')
  const before = row()
  // 其他窗口改过默认账号，退回仍应是这条对话原来用的那个。
  await ipc('set_active_profile',{provider:'kimi',id:null})
  await assert.rejects(ipc('switch_session_engine',{sessionId:before.id,from:'kimi',provider:'codex',source:null,model:null}),/source_restored/)
  await idle()
  const after = row()
  log({step:'recovered',before,after})
  assert.deepEqual([after.provider,after.profile,after.cc_session_id,after.launch_args],[before.provider,before.profile,before.cc_session_id,before.launch_args])
  assert.equal(sessions().length,1)
  assert.equal(await box(),DRAFT,'草稿丢了')
  assert.ok(!(await ipc('chat_journal_snapshot',{sessionId:before.id})).items.some(i=>i.body.presentation==='engine-switched'),'没切成却写了切换记录')
  await say('/v1/chat/completions','退回后 QX-2','QX-2')
  assert.ok(got('/v1/chat/completions','QX-2')[0].marks.includes('QX-1'),'退回后历史丢了')

  // 修好以后从界面切：菜单里选 Agent、选模型、确认。
  configs.forEach((f,i)=>writeFileSync(f,good[i]))
  await page.click('切换模型'); await sleep(900)
  await page.click('Claude Code','.model-agent-rail button'); await sleep(1500)
  await shot('01-menu')
  assert.ok(await page.eval(()=>[...document.querySelectorAll('.model-agent-rail img')].every(img=>img.naturalWidth>0)),'切换菜单的图标没载入')
  await page.click('默认模型','.model-source-panel [role=menuitem]')
  await poll(()=>row().provider==='claude' && row().status==='waiting','switched from menu',40000)
  await sleep(1200)
  await shot('02-switched')
  // 确认框由测试宿主代答，文案记在宿主日志里。
  assert.match(readFileSync(join(out,'host.log'),'utf8'),/CONFIRM 切换 Agent \| 切换到「Claude Code」？最近的对话内容会发送给它/)
  assert.match(await page.eval(()=>document.body.innerText),/已从 Kimi Code 切换到 Claude Code/)
  assert.equal(await box(),DRAFT,'切换后草稿丢了')
  assert.equal(JSON.parse(row().launch_args).permission,'default')
  await page.click('发送','.chat-send-button:not([aria-disabled="true"])')
  await poll(()=>rows.some(r=>r.path==='/v1/messages' && r.marks.includes('QX-7') && r.marks.includes('QX-1') && r.marks.includes('QX-2')),'context reached Claude',25000)
  await idle()
  assert.equal(sessions().length,1)
  log({step:'PASS'}); db.close()
})
console.log('PASS engine-failure')
