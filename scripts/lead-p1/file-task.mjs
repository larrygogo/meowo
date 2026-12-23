import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

export const edit = '修改 sample.csv，按同编号的非空日期补齐缺失值，保留所有行和批次。'
export const revise = '在 sample.csv 末列加上每个编号的出现次数。'

// 仅下发以下固定命令，不拼接模型、用户或文件内容。通过真实 Codex 的 exec_command 执行。
const inspect = [
  '(Get-Location).Path',
  "Get-Content -LiteralPath './sample.csv' -Encoding UTF8",
  "(Get-FileHash -LiteralPath './sample.csv' -Algorithm SHA256).Hash",
].join('\n')
const updates = [
  [
    '$byId = @{}',
    "foreach ($row in $rows) { $id,$date,$batch = $row.Split(','); if ($date) { $byId[$id] = $date } }",
    "$next = foreach ($row in $rows) { $id,$date,$batch = $row.Split(','); if (!$date) { $id,$byId[$id],$batch -join ',' } else { $row } }"
  ],
  [
    '$counts = @{}',
    "foreach ($row in $rows[1..($rows.Length-1)]) { $counts[$row.Split(',')[0]]++ }",
    "$next = @($rows[0]+',次数')",
    "foreach ($row in $rows[1..($rows.Length-1)]) { $next += $row+','+$counts[$row.Split(',')[0]] }"
  ]
].map(steps=>[
  "$ErrorActionPreference = 'Stop'",
  "if ((Get-Item -LiteralPath './sample.csv').Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'unexpected link' }",
  "$rows = @(Get-Content -LiteralPath './sample.csv' -Encoding UTF8)",
  ...steps,
  "Set-Content -LiteralPath './sample.csv' -Value $next -Encoding UTF8"
].join('\n'))

const parse = value=>value.trim().split(/\r?\n/)

function claudeReply({msg,body,tool,text,cwd}) {
  const first = body.messages.findLastIndex(m=>m.content.some?.(c=>c.text?.includes(msg.goal)))
  assert.ok(first>=0)
  const outputs = body.messages.slice(first+1).flatMap(m=>m.content)
    .filter(c=>c.type==='tool_result').map(c=>{
      assert.ok(!c.is_error)
      return typeof c.content==='string'?c.content:c.content[0].text
    })
  const pass = msg.kind==='request'?0:1
  assert.ok(pass===0 && msg.kind==='request' || pass===1 && msg.kind==='revise' && msg.instruction===revise)
  // 读取范围每次不同，避免 CLI 对重复读取只回「内容未变」。
  const read = ()=>tool('Read',{file_path:join(cwd,'sample.csv'),limit:100+body.messages.length})
  const lines = output=>output.split(/\r?\n/).flatMap(l=>l.match(/^\s*\d+\t(.+)$/)?.[1] ?? [])
  const digest = rows=>createHash('sha256').update(rows.join('\n')+'\n').digest('hex').toUpperCase()
  if (outputs.length===0) return read()
  if (outputs.length===1) {
    // 只从 CLI 工具的实际读回结果取值。独立磁盘摘要用于阻断错误样本。
    const [title,...rows] = lines(outputs[0])
    assert.equal(digest([title,...rows]),sample(cwd).sha256)
    const changed = rows.map(line=>{
      const [id,date,batch] = line.split(',')
      const matches = rows.map(r=>r.split(',')).filter(r=>r[0]===id)
      return pass ? line+','+matches.length : [id,date||matches.find(r=>r[1])[1],batch].join(',')
    })
    return tool('Write',{file_path:join(cwd,'sample.csv'),content:[pass?title+',次数':title,...changed,''].join('\n')})
  }
  if (outputs.length===2) {
    return read()
  }
  if (outputs.length===3) {
    const rows = lines(outputs[2])
    assert.notDeepEqual(rows,lines(outputs[0]))
    const hash = digest(rows)
    return tool('mcp__lead__meowo_submit',{
      summary:pass?'已增加次数列。':'已补齐空白日期。',
      evidence:[...rows,'SHA256 '+hash].join('\n')
    })
  }
  assert.equal(outputs.length,4)
  assert.equal(JSON.parse(outputs[3]).recorded,true)
  return text('已交回文件与校验结果。')
}

export function fileReply({msg,body,tool,text,cwd}) {
  if (body.messages) return claudeReply({msg,body,tool,text,cwd})
  assert.ok(body.tools.some(t=>t.name==='exec_command' && t.type==='function'))
  const pass = msg.kind==='request'?0:1
  assert.ok(pass===0 && msg.kind==='request' || pass===1 && msg.kind==='revise' && msg.instruction===revise)
  const turn = body.input.slice(body.input.findLastIndex(i=>i.role==='user')+1)
  const results = turn.filter(i=>i.type==='function_call_output')
  const commands = [inspect,updates[pass],inspect]
  const index = results.length
  if (index===4) {
    assert.match(results.at(-1).output,/已记录/)
    return text('已交回文件与校验结果。')
  }
  for (const r of results) assert.match(r.output,/Process exited with code 0/)
  // 在允许写入之前，要求 CLI 自报目录及首次读回摘要与本轮刚建的文件完全相符。
  if (index===1) {
    const before = parse(results[0].output.split(/Output:\r?\n/).at(-1))
    assert.equal(before[0],cwd)
    assert.equal(before.at(-1),sample(cwd).sha256)
  }
  if (index<3) return tool('exec_command',{cmd:commands[index],workdir:cwd,login:false,yield_time_ms:10000})
  assert.equal(index,3)
  const [folder,header,...rows] = parse(results.at(-1).output.split(/Output:\r?\n/).at(-1))
  assert.equal(folder,cwd)
  const hash = rows.pop()
  assert.match(hash,/^[0-9A-F]{64}$/)
  assert.ok(!results[0].output.includes(hash))
  const batch = rows[0].split(',')[2]
  assert.ok(results[0].output.includes(batch))
  return tool('meowo_submit',{
    summary:pass?'已增加次数列。':'已补齐空白日期。',
    evidence:[header,...rows,'SHA256 '+hash].join('\n')
  })
}

export function sample(cwd) {
  const bytes = readFileSync(join(cwd,'sample.csv'))
  return {
    lines:parse(bytes.toString('utf8')),
    sha256:createHash('sha256').update(bytes).digest('hex').toUpperCase()
  }
}

export async function fileTask({provider,cwd,sid,start,send,ready,show,log,rows}) {
  const original = sample(cwd)
  const batch = original.lines[1].split(',')[2]
  assert.match(batch,/^[0-9a-f-]{36}$/)
  assert.equal(original.lines[3],'A01,,'+batch)
  const first = original.lines.with(3,original.lines[1])
  const second = first.map((line,i)=>line+(i?',2':',次数'))
  const hashes = new Set([original.sha256])
  log({step:'original',...original})
  await start(edit,true)
  let native
  for (const [i,expected] of [first,second].entries()) {
    if (i) await send(revise)
    const task = await ready(sid,'submitted',i+1)
    native ??= task.childNativeId
    assert.equal(task.childNativeId,native)
    assert.equal(task.workspaceWrite,true)
    const actual = sample(cwd)
    log({step:'file-v'+(i+1),...actual})
    hashes.add(actual.sha256)
    assert.equal(hashes.size,i+2)
    assert.deepEqual(actual.lines,expected)
    assert.deepEqual(task.events.filter(e=>e.kind==='result').map(e=>e.version),i?[1,2]:[1])
    const result = task.events.at(-1)
    assert.equal(result.senderId,task.childId)
    assert.equal(result.targetId,sid)
    assert.equal(result.delivery,'acked')
    assert.deepEqual(parse(result.evidence),[...actual.lines,'SHA256 '+actual.sha256])
    const calls = rows.filter(r=>r.msg?.goal===edit && r.msg.version===i+1).map(r=>r.item?.name).slice(0,3)
    assert.deepEqual(calls,provider==='claude'?['Read','Write','Read']:Array(3).fill('exec_command'))
    assert.ok(rows.some(r=>r.received?.includes(actual.sha256)))
    await show('file-v'+(i+1))
  }
  await send('这一版符合要求，核对后收尾吧。')
  const final = await ready(sid,'accepted',2)
  assert.equal(final.events.at(-1).kind,'complete')
  await show('file-accepted')
}
