// 切换模型失败时消息不能交给原来的模型。真实产品窗口、真实 Claude Code 与 Kimi Code，模型接口由本机合成。
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { appendFileSync } from 'node:fs'
import { DatabaseSync } from 'node:sqlite'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { desktop, poll } from './runtime.mjs'

const [root,output,...selected] = process.argv.slice(2)
const BOX = 'textarea[aria-label="发送消息给 Agent"]'
const FIRST = '第一句：记住编号 QX1', HELD = '第二句：不能交给旧模型 QX2', QUEUED = '第三句：排队的也不能发 QX3', BACK = '第四句：换回原模型 QX4'
const REASON = '模型没有切换成功，消息没有发出'

function reply(path,body,res) {
  const text = '收到'
  const sse = rows=>{ res.writeHead(200,{'Content-Type':'text/event-stream'}); res.end(rows.join('')) }
  if (path==='/v1/chat/completions') {
    const chunk = (delta,finish_reason=null)=>'data: '+JSON.stringify({id:'c1',object:'chat.completion.chunk',created:1,model:body.model,choices:[{index:0,delta,finish_reason}]})+'\n\n'
    return sse([chunk({role:'assistant',content:text}),chunk({},'stop'),'data: [DONE]\n\n'])
  }
  const message = {type:'message',id:'msg_'+randomUUID(),model:body.model,role:'assistant',content:[],stop_reason:null,stop_sequence:null,usage:{input_tokens:5,output_tokens:0}}
  if (!body.stream) {
    res.writeHead(200,{'Content-Type':'application/json'})
    return res.end(JSON.stringify({...message,content:[{type:'text',text}],stop_reason:'end_turn'}))
  }
  const emit = (type,data={})=>'event: '+type+'\ndata: '+JSON.stringify({type,...data})+'\n\n'
  sse([emit('message_start',{message}),emit('content_block_start',{index:0,content_block:{type:'text',text:''}}),
    emit('content_block_delta',{index:0,delta:{type:'text_delta',text}}),emit('content_block_stop',{index:0}),
    emit('message_delta',{delta:{stop_reason:'end_turn',stop_sequence:null},usage:{output_tokens:2}}),emit('message_stop')])
}

const agents = {
  // 内置别名（sonnet）切换时不校验，直接算成功（2.1.354 实测）。不认识的模型 ID 才先发一次校验请求，被拒就不切换。
  claude: {label:'Claude Code', bad:'gpt-5.4', good:'sonnet', served:/sonnet/},
  // Kimi 的配置里没有这个模型，由 Kimi 自己拒绝，不经模型接口。
  kimi: {label:'Kimi Code', bad:'none-missing', good:'k-two', served:/^k-two$/},
}

for (const name of selected.length?selected:Object.keys(agents)) {
  const agent = agents[name]
  assert.ok(agent,name)
  console.log('scenario',name)
  const rows = []
  let refuse = false, dir
  const log = e=>{ console.log(JSON.stringify(e).slice(0,300)); if (dir) appendFileSync(join(dir,'events.jsonl'),JSON.stringify(e)+'\n') }
  const onModel = async (path,body,res)=>{
    const text = JSON.stringify(body.messages ?? body.input)
    const row = {path,model:body.model,max:body.max_tokens,marks:[...new Set(text.match(/QX\d/g) ?? [])],check:body.max_tokens===1}
    rows.push(row)
    log({step:'request',...row})
    if (refuse && body.model===agent.bad) {
      res.writeHead(400,{'Content-Type':'application/json'})
      return res.end(JSON.stringify({type:'error',error:{type:'invalid_request_error',message:'fixture rejected this model'}}))
    }
    reply(path,body,res)
  }
  await desktop(root,output,onModel,async ({ipc,page,shot,home,out})=>{
    dir = out
    const db = new DatabaseSync(join(home,'.meowo/board.db'),{readOnly:true,timeout:2000})
    const sessions = ()=>db.prepare('SELECT id,provider,status,cc_session_id,launch_args FROM sessions ORDER BY id').all()
    const seen = selector=>page.eval(sel=>!!document.querySelector(sel)?.getClientRects().length,selector)
    const box = ()=>page.eval(sel=>document.querySelector(sel)?.value,BOX)
    const alert = ()=>page.eval(()=>[...document.querySelectorAll('.chat-send-error [role=alert]')].map(e=>e.innerText).join('\n'))
    const got = mark=>rows.filter(r=>r.marks.includes(mark))
    await poll(()=>seen('[data-testid=nsp-agent]'),'new session')
    if (name!=='claude') { await page.click('','[data-testid=nsp-agent]'); await sleep(250); log({step:'agents',buttons:await page.dump()}); await page.click(agent.label,'button,[role=button],[role=option],[role=menuitem],[role=menuitemradio]') }
    await sleep(400)
    await shot('00-new')
    await page.click('开始')
    const sid = (await poll(()=>sessions().find(s=>s.provider===name && s.status==='waiting'),'session',40000)).id
    const idle = ()=>poll(()=>sessions().find(s=>s.id===sid)?.status==='waiting','idle',25000)
    // 会话刚打开时命令目录、模型清单陆续到位，输入区会挪动。等发送按钮的位置稳定再点。
    const settled = async ()=>{
      let last = '', same = 0
      await poll(async ()=>{
        const now = await page.eval(()=>JSON.stringify(document.querySelector('.chat-send-button')?.getBoundingClientRect()))
        same = now===last ? same+1 : 0
        last = now
        return same>=8
      },'stable composer')
    }
    const send = async text=>{ if (text) await page.type('发送消息给 Agent',text); await page.click('发送','.chat-send-button:not([aria-disabled="true"])') }
    await poll(()=>seen(BOX),'composer')
    if (process.env.TRACE_CLICK) await page.eval(()=>{
      window.__clicks = []
      const at = performance.now()
      for (const type of ['pointerdown','click']) document.addEventListener(type,e=>{
        const button = document.querySelector('.chat-send-button'), r = button?.getBoundingClientRect()
        window.__clicks.push({type,ms:Math.round(performance.now()-at),target:e.target.closest('button')?.className ?? e.target.className?.toString(),x:e.clientX,y:e.clientY,
          button:r && [r.x,r.y,r.width,r.height].map(Math.round),disabled:button?.getAttribute('aria-disabled')})
      },true)
    })
    else await settled()
    await send(FIRST)
    if (process.env.TRACE_CLICK) { await sleep(1500); log({step:'clicks',box:await box(),clicks:await page.eval(()=>window.__clicks)}) }
    await poll(()=>got('QX1').length,'first request',25000)
    await idle(); await sleep(600)
    const original = got('QX1')[0].model
    const native = sessions()[0].cc_session_id

    // 选一个会被拒的模型，再发：不能出现在任何请求里，话留在输入框，界面说明原因。
    refuse = true
    await ipc('set_session_launch_selection',{sessionId:sid,option:'model',choice:agent.bad})
    await send(HELD)
    await poll(async()=>(await alert()).includes(REASON),'reason shown',40000)
    await sleep(1200)
    await shot('01-held')
    log({step:'held',alert:await alert(),box:await box(),status:sessions()[0].status})
    assert.equal(got('QX2').length,0,'message reached a model')
    assert.equal(await box(),HELD)
    assert.equal(sessions()[0].status,'waiting')
    const users = async()=>(await ipc('chat_journal_snapshot',{sessionId:sid})).items.filter(i=>i.body.kind==='message' && i.body.role==='user').map(i=>i.body.text)
    assert.deepEqual(await users(),[FIRST])

    // 排队的那句由宿主投递，同样不能绕过。
    await ipc('prompt_queue_enqueue',{sessionId:sid,draft:{prompt:QUEUED,attachments:[]}})
    await poll(async()=>(await ipc('prompt_queue_list',{sessionId:sid})).some(q=>q.state==='failed'),'queue failed',40000)
    await sleep(600)
    await shot('02-queue')
    assert.equal(got('QX3').length,0,'queued message reached a model')
    const queue = await ipc('prompt_queue_list',{sessionId:sid})
    log({step:'queue',queue})
    assert.equal(queue.length,1)
    assert.equal(queue[0].draft.prompt,QUEUED)

    // 模型可用后，原样重发输入框里的话，交给新模型，仍是同一条会话。
    refuse = false
    await ipc('set_session_launch_selection',{sessionId:sid,option:'model',choice:agent.good})
    const before = rows.length
    await send()
    await poll(()=>got('QX2').length,'resent',25000)
    await idle(); await sleep(600)
    assert.match(got('QX2')[0].model,agent.served)
    assert.ok(got('QX2')[0].marks.includes('QX1'),'history lost')
    log({step:'resent',requests:rows.slice(before)})
    assert.equal(await box(),'')

    // 没再改设置：这一句只多一个请求，不重复校验。
    const steady = rows.length
    await send(BACK)
    await poll(()=>got('QX4').length,'steady',25000)
    await idle(); await sleep(600)
    const extra = rows.slice(steady).filter(r=>r.check)
    log({step:'steady',requests:rows.slice(steady),original})
    assert.equal(extra.length,0)
    assert.deepEqual(await users(),[FIRST,HELD,BACK])
    assert.equal(sessions().length,1)
    assert.equal(sessions()[0].cc_session_id,native)
    await shot('03-done')
    log({step:'PASS'})
    db.close()
  })
  console.log('PASS',name)
}
