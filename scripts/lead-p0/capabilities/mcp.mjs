// 由本机 CLI 通过 stdio 启动。只把协调调用交还探针，避免让模型自行指定目标服务或命令。
import { createInterface } from 'node:readline'
const [port, nonce] = process.argv.slice(2)
if (!/^\d+$/.test(port) || !/^[a-f0-9]{32}$/.test(nonce)) throw Error('invalid probe connection')
const tools = ['dispatch', 'status', 'reply'].map(name => ({
  name, description: 'Lead ' + name,
  inputSchema: {
    type: 'object', required: ['ticket'], additionalProperties: false,
    properties: { ticket: { type: 'string' } }
  }
}))
for await (const line of createInterface({input:process.stdin})) {
  const {id, method, params} = JSON.parse(line)
  if (id == null) continue
  let result
  if (method === 'initialize') {
    result = {protocolVersion: params.protocolVersion, capabilities: {tools: {}}, serverInfo: {name:'lead', version:'0.1'}}
  } else if (method === 'tools/list') {
    result = {tools}
  } else if (method === 'tools/call') {
    const reply = await fetch('http://127.0.0.1:' + port + '/coordinate/' + nonce, {
      method: 'POST', body: JSON.stringify({name:params.name, input:params.arguments}),
      redirect: 'error', signal: AbortSignal.timeout(30000)
    })
    result = {isError:!reply.ok, content:[{type:'text', text:await reply.text()}]}
  } else if (method === 'ping') {
    result = {}
  }
  console.log(JSON.stringify({jsonrpc:'2.0',id,...(result ? {result} : {error:{code:-32601,message:'unsupported'}})}))
}
