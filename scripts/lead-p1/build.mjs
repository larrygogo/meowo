// Rust 保持单独副本和独立 target，不能指向正在用的检出或覆盖原来的 dist。
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { execFileSync } from 'node:child_process'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const read = path => readFileSync(path, 'utf8').replaceAll('\r\n', '\n')
const app = fileURLToPath(new URL('../../app/', import.meta.url))
const src = join(app, 'src-tauri')
const header = 'meowo-lead-p1-isolated-v1'
const local = name => fileURLToPath(new URL(name, import.meta.url))

export function verify(root) {
  root = realpathSync(root)
  assert.equal(dirname(root), realpathSync(tmpdir()))
  assert.match(basename(root), /^lead-p1-[a-z0-9]+$/i)
  assert.equal(read(join(root, 'probe-root')), header)
  return root
}

// 只准调用产品原来就注册的命令。省去自动更新、登录、接线、外部终端和远程控制等入口。
function instrument(lib) {
  const start = lib.indexOf('pub fn run() {')
  const end = lib.indexOf('\n#[cfg(test)]\nmod test_data_isolation_tests', start)
  const state = lib.indexOf('.manage(AppState {', start)
  const handler = lib.indexOf('.invoke_handler(tauri::generate_handler![', state)
  const registered = lib.slice(handler, lib.indexOf('.setup(move |app|', handler))
  assert.ok(start > 0 && end > handler && handler > state && state > start)
  const allowed = [
    'get_live_sessions_counts get_live_sessions_page get_session_admin_page get_chat_history',
    'get_session_lineage pending_interaction probe_subagent_states refresh_session_model refresh_session_todos',
    'session_launch_selections set_session_launch_selection managed_terminal_binding',
    'acp::send_acp_prompt acp::cancel_acp_turn acp::stop_acp_session acp::stop_chat_task terminal::reopen_chat_session',
    'journal::chat_journal_snapshot journal::chat_journal_since watch::mark_session_read',
    'terminal::continue_in_terminal terminal::fork_chat_session terminal::clear_chat_context session_settings::apply_session_settings model_sources::model_sources terminal::source::switch_session_source terminal::engine::switch_session_engine profile::api::create_api_profile',
    'delegation::delegation_capabilities delegation::delegation_get delegation::delegation_tasks awaiting_interaction_sessions respond_runtime_request delegation::delegation_history delegation::delegation_session_links',
    'resolve_pending_approval delegation::delegation_act lead_task_snapshot',
    'get_settings set_settings host_os list_agents list_all_agents agent_chat_ui profile::list_profiles profile::set_active_profile',
    'lead_provider_installations workspace::shared_rules_load lead_workflow_installed team_workflow_state get_effective_proxy',
    'agent_models agent_model_catalog session_settings::agent_launch_defaults',
    'session_settings::session_live_settings session_settings::queued_session_settings session_settings::queue_session_settings session_settings::take_queued_session_settings session_settings::cancel_queued_session_settings',
    'session_settings::agent_dynamic_mode_choices new_session recent_cwds workspace::workspace_list',
    'prompt_queue::prompt_queue_list prompt_queue::prompt_queue_enqueue prompt_queue::prompt_queue_claim_batch',
    'prompt_queue::prompt_queue_dispatch_chat prompt_queue::prompt_queue_finish prompt_queue::prompt_queue_orphans',
    'prompt_queue::prompt_queue_claim prompt_queue::prompt_queue_release',
    'open_new_session_window open_settings register_approval_consumer unregister_approval_consumer',
    'shell_terminal::shell_terminal_list_all material::window_material snap_layout::set_caption_overlay_rects'
  ].join(' ').split(' ')
  for (const cmd of allowed) assert.ok(registered.includes(cmd + ','), 'unregistered ' + cmd)
  assert.ok(!registered.includes('delegation_start,'))
  // 只有并发冲突和未绑定中断测试可走这个入口。测试命令不接受写权限。
  allowed.push('probe_reserved_dispatch', 'confirm::confirm_dialog')
  const host = read(local('host.rs')).replace('// APP_STATE', lib.slice(state, handler))
    .replace('// HANDLERS', '.invoke_handler(tauri::generate_handler![' + allowed.join(', ') + '])')
  return '#![allow(dead_code, unused_imports)]\n' + lib.slice(0, start) + host + lib.slice(end)
}

export async function build(previous) {
  assert.equal(process.platform, 'win32')
  const root = previous ? verify(previous) : mkdtempSync(join(tmpdir(), 'lead-p1-'))
  if (!previous) writeFileSync(join(root, 'probe-root'), header, { flag: 'wx' })
  console.log('probe root', root)
  const desktop = join(root, 'app', 'src-tauri')
  writeFileSync(join(root,'fingerprint.json'), '{}')
  const copy = (from, to) => {
    if (existsSync(to) && readFileSync(to).equals(readFileSync(from))) return
    mkdirSync(dirname(to), { recursive: true })
    cpSync(from, to)
  }
  const stamp = createHash('sha256')
  const product = createHash('sha256')
  const put = (file, bytes) => {
    stamp.update(file).update(bytes)
    const dest = join(desktop, file)
    if (existsSync(dest) && readFileSync(dest).equals(Buffer.from(bytes))) return
    mkdirSync(dirname(dest), {recursive:true})
    writeFileSync(dest, bytes)
  }
  const files = readdirSync(src, {withFileTypes:true})
  const stage = (entry, prefix='') => {
    const file = join(prefix, entry.name)
    if (entry.isDirectory()) {
      for (const e of readdirSync(join(src, file), {withFileTypes:true})) stage(e, file)
      return
    }
    assert.ok(entry.isFile())
    const key = file.replaceAll('\\', '/')
    const source = join(src, file)
    if (key.endsWith('.rs') || key.endsWith('.sql')) product.update(key).update(readFileSync(source))
    if (key === 'src/lib.rs') return put(file, instrument(read(source)))
    if (key === 'src/delegation/dispatch.rs') return put(file, read(source) + read(local('probe-dispatch.rs')))
    if (key === 'src/confirm.rs') {
      // 确认框是独立的原生小窗，弹出来会抢用户的焦点。改为把文案记进宿主日志并当作同意。
      const confirm = read(source)
      const body = confirm.indexOf('{\n', confirm.indexOf(') -> Result<bool, String>', confirm.indexOf('fn confirm_dialog(')))
      assert.ok(body > 0)
      return put(file, '#![allow(unreachable_code, unused_variables)]\n' + confirm.slice(0, body + 2)
        + '    println!("CONFIRM {title} | {message}");\n    return Ok(true);\n' + confirm.slice(body + 2))
    }
    if (key === 'src/window.rs') {
      // 新建会话仍由产品 emit 切换会话，只禁止把测试用的隐藏窗口拉到前台。
      const window = read(source)
      const begin = window.indexOf('        if activate {', window.indexOf('fn open_chat_window_target('))
      const end = window.indexOf('        return Ok(());', begin)
      assert.ok(begin > 0 && window.slice(begin, end).includes('raise_window(&w)'))
      return put(file, window.slice(0, begin) + window.slice(end))
    }
    if (key === 'capabilities/default.json') {
      const cfg = JSON.parse(read(source))
      cfg.permissions = cfg.permissions.filter(p => !p.endsWith(':allow-show') && p.startsWith('core:'))
      return put(file, JSON.stringify(cfg))
    }
    if (key === 'Cargo.toml') return put(file, read(source).replace('["staticlib", "cdylib", "rlib"]','["rlib"]'))
    put(file, readFileSync(source))
  }
  for (const e of files) if (!['target','gen','tests'].includes(e.name)) stage(e)
  copy(join(app,'src/i18n/statusVocab.json'),join(root,'app/src/i18n/statusVocab.json'))
  mkdirSync(join(root,'app/dist-mobile'),{recursive:true})
  const outDir = join(root, 'app/dist')
  const {build: bundle} = await import(pathToFileURL(join(app,'node_modules/vite/dist/node/index.js')))
  await bundle({root: app, envFile:false, logLevel:'warn', build:{outDir,emptyOutDir:false,target:'chrome105'}})
  const env = {...process.env, CARGO_PROFILE_DEV_DEBUG:'0', CARGO_INCREMENTAL:'0', CARGO_NET_OFFLINE:'true'}
  for (const k of Object.keys(env)) if (/^(CARGO_TARGET_DIR|TAURI_CONFIG|RUSTC.*WRAPPER)$/i.test(k)) delete env[k]
  execFileSync('cargo', ['build','--offline','--locked','--bin','meowo-app','-j','8'], {cwd:desktop, env, stdio:'inherit'})
  const built = join(desktop,'target/debug/meowo-app.exe')
  const exe = join(root,'probe.exe')
  copy(built,exe)
  writeFileSync(join(root,'fingerprint.json'),JSON.stringify({
    productRust:product.digest('hex'),stagedSources:stamp.digest('hex'), exe:createHash('sha256').update(readFileSync(exe)).digest('hex'),
    index:createHash('sha256').update(readFileSync(join(outDir,'index.html'))).digest('hex')
  }))
  return root
}

if (resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await build(process.argv[2])
