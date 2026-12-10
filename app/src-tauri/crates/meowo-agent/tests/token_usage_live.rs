//! 本机真实会话的 token 去向核对（T1）。手动跑：
//! `TOKEN_PROBE=claude:<路径>;codex:<路径> cargo test -p meowo-agent --test token_usage_live -- --ignored --nocapture`

#[test]
#[ignore]
fn print_real_token_totals() {
    let spec = std::env::var("TOKEN_PROBE").expect("TOKEN_PROBE");
    for item in spec.split(';').filter(|s| !s.is_empty()) {
        let (id, path) = item.split_once(':').expect("id:path");
        let plugin = meowo_agent::registry::by_id(id).expect("plugin");
        let tx = plugin.telemetry().and_then(|t| t.transcript()).expect("transcript spec");
        let info = meowo_agent::TranscriptCache::new().analyze(tx, path);
        let t = info.tokens.unwrap_or_default();
        println!("{id} input={} read={} write={} output={} last_prompt={} ttl={:?}", t.input, t.cache_read, t.cache_write, t.output, t.last_prompt, t.cache_ttl_secs);
    }
}
