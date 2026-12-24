// 分工说明以产品源码为准，测试不另抄一份。
import { readFileSync } from 'node:fs'
const source = readFileSync(new URL('../../app/src-tauri/src/delegation/coordinator.rs',import.meta.url),'utf8')
export const ROUTING = /const ROUTING: &str = "([^"]+)"/.exec(source)[1]
