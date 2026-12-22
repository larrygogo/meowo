//! 端到端：API 账号的建号、启动注入、删除，以及旧全局中转并入账号列表。
//!
//! 跑在独立进程里：要设 `CLAUDE_CONFIG_DIR` / `MEOWO_DB` 这类进程级环境变量。本文件只有
//! 一个用例、分阶段断言（同 profile_merge.rs 的理由）。

use std::path::PathBuf;

use meowo_app_lib::profile::test_api as api;

fn tmp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("meowo-api-profile-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("建临时目录");
    p
}

fn settings(meowo_dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(meowo_dir.join("settings.json")).unwrap_or_else(|_| "{}".into()))
        .expect("settings.json 应为合法 JSON")
}

fn get<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    // 同名变量以后出现的为准（与终端启动器合并环境的方式一致）。
    env.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[test]
fn api_profiles_end_to_end() {
    let claude_dir = tmp_dir("claude");
    let meowo_dir = tmp_dir("meowo");
    std::env::set_var("CLAUDE_CONFIG_DIR", &claude_dir);
    std::env::set_var("MEOWO_DB", meowo_dir.join("board.db"));
    std::fs::write(meowo_dir.join("settings.json"), "{}").unwrap();

    // ── 1. 两个 API 账号，各自的地址、凭据类型、模型 ──
    let a = api::create("claude", "中转甲", "https://a.example.com", "claude-opus-5-5", "bearer", "sk-a\u{200B}")
        .expect("建 A");
    let b = api::create("claude", "", "https://b.example.com/", "", "api_key", "sk-b").expect("建 B");
    assert_ne!(a, b);
    assert!(api::is_api("claude", &a) && api::is_api("claude", &b));

    let env_a = api::launch_env("claude", Some(&a));
    assert!(get(&env_a, "ANTHROPIC_BASE_URL").is_some_and(|url| url.starts_with("http://127.0.0.1:")));
    assert_eq!(get(&env_a, "ANTHROPIC_AUTH_TOKEN"), Some("sk-a"), "零宽字符应在保存前洗掉");
    assert_eq!(get(&env_a, "ANTHROPIC_API_KEY"), None);
    assert_eq!(get(&env_a, "ANTHROPIC_MODEL"), Some("claude-opus-5-5"));
    assert_eq!(get(&env_a, "MEOWO_PROFILE"), Some(a.as_str()));
    let a_dir = meowo_dir.join("profiles").join("claude").join(&a);
    let config_dir = get(&env_a, "CLAUDE_CONFIG_DIR").expect("应隔离到账号目录");
    assert_eq!(PathBuf::from(config_dir), a_dir);

    let env_b = api::launch_env("claude", Some(&b));
    assert!(get(&env_b, "ANTHROPIC_BASE_URL").is_some_and(|url| url.starts_with("http://127.0.0.1:")), "自定义中转经本机兼容层");
    assert_eq!(get(&env_b, "ANTHROPIC_API_KEY"), Some("sk-b"));
    assert_eq!(get(&env_b, "ANTHROPIC_AUTH_TOKEN"), None);
    assert_eq!(get(&env_b, "ANTHROPIC_MODEL"), None, "没填模型就不给默认模型");

    // 默认账号什么都不注入（安全底线）。
    assert!(api::launch_env("claude", None).is_empty());

    // 密钥不进 settings.json，也不进账号目录。
    let raw_settings = std::fs::read_to_string(meowo_dir.join("settings.json")).unwrap();
    assert!(!raw_settings.contains("sk-a") && !raw_settings.contains("sk-b"));
    let api_file = std::fs::read_to_string(a_dir.join("meowo-api.json")).unwrap();
    assert!(!api_file.contains("sk-a"));

    // ── 2. 非法输入不留下半个账号 ──
    let before = settings(&meowo_dir)["profiles"]["claude"].as_array().unwrap().len();
    assert!(api::create("claude", "", "http://remote.example.com", "", "bearer", "k").is_err(), "远程 http 明文应拒绝");
    assert!(api::create("claude", "", "https://c.example.com", "", "bearer", "  ").is_err(), "空密钥应拒绝");
    assert_eq!(settings(&meowo_dir)["profiles"]["claude"].as_array().unwrap().len(), before);

    // ── 3. 删除账号连同密钥 ──
    let key_a = api::secret_key("claude", &a);
    assert!(api::secret(&key_a).is_some());
    api::remove("claude", &a).expect("删 A");
    assert!(api::secret(&key_a).is_none(), "账号删了，密钥不能留在加密存储里");
    assert!(!a_dir.exists());
    assert!(api::secret(&api::secret_key("claude", &b)).is_some(), "删 A 不能波及 B");

    // ── 4. 旧的全局中转并入账号列表 ──
    let mut s = settings(&meowo_dir);
    s["relay"] = serde_json::json!({ "per_agent": {
        "claude": { "enabled": true, "base_url": "https://old.example.com", "model": "m-old",
                    "protocol": "", "auth": "bearer", "env_options": ["disable_nonessential_traffic"] },
        "kimi": { "enabled": false, "base_url": "https://kimi.example.com", "model": "k",
                  "protocol": "kimi", "auth": "bearer", "env_options": [] }
    }});
    std::fs::write(meowo_dir.join("settings.json"), s.to_string()).unwrap();
    api::set_secret("claude", "sk-old").unwrap();
    api::set_secret("kimi", "sk-kimi").unwrap();

    api::migrate();
    let s = settings(&meowo_dir);
    assert!(s["relay"]["per_agent"].get("claude").is_none(), "Claude 的全局中转应已删除");
    assert!(s["relay"]["per_agent"].get("kimi").is_none(), "Kimi 的全局中转同样并入账号列表");
    assert!(api::secret("kimi").is_none() && api::secret("claude").is_none(), "旧密钥搬走后应删掉");
    // Kimi 原来没启用：建出账号但不设为当前账号；协议、模型、密钥都在。
    assert!(s["active_profile"].get("kimi").is_none());
    let kimi_rows = s["profiles"]["kimi"].as_array().expect("Kimi 多出一个账号");
    assert_eq!(kimi_rows.len(), 1);
    let kimi_id = kimi_rows[0]["id"].as_str().unwrap().to_string();
    assert!(api::is_api("kimi", &kimi_id));
    let env_k = api::launch_env("kimi", Some(&kimi_id));
    assert_eq!(get(&env_k, "KIMI_MODEL_BASE_URL"), Some("https://kimi.example.com"));
    assert_eq!(get(&env_k, "KIMI_MODEL_API_KEY"), Some("sk-kimi"));
    assert_eq!(get(&env_k, "KIMI_MODEL_NAME"), Some("k"));
    assert_eq!(get(&env_k, "KIMI_MODEL_PROVIDER_TYPE"), Some("kimi"));
    // 中转的其余模型写进这个账号自己的 config.toml（环境变量只认一个模型），密钥不进文件。
    api::store_models("kimi", &kimi_id, &["k", "k2"]).unwrap();
    let kimi_cfg = std::fs::read_to_string(meowo_dir.join("profiles").join("kimi").join(&kimi_id).join("config.toml"))
        .expect("Kimi 账号目录里写了 config.toml");
    assert!(kimi_cfg.contains("[models.k2]") && kimi_cfg.contains("__kimi_env__"), "{kimi_cfg}");
    assert!(!kimi_cfg.contains("[models.k]"), "选定的模型由环境变量声明：{kimi_cfg}");
    assert!(!kimi_cfg.contains("sk-kimi"));
    let migrated = s["active_profile"]["claude"].as_str().expect("原来启用着 → 设为当前账号").to_string();
    assert!(api::is_api("claude", &migrated));
    let env_m = api::launch_env("claude", Some(&migrated));
    assert!(get(&env_m, "ANTHROPIC_BASE_URL").is_some_and(|url| url.starts_with("http://127.0.0.1:")));
    assert_eq!(get(&env_m, "ANTHROPIC_AUTH_TOKEN"), Some("sk-old"));
    assert_eq!(get(&env_m, "ANTHROPIC_MODEL"), Some("m-old"));
    assert_eq!(get(&env_m, "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"), Some("1"), "附加变量一起搬");

    // 幂等：再跑一次不多建账号。
    let count = s["profiles"]["claude"].as_array().unwrap().len();
    api::migrate();
    assert_eq!(settings(&meowo_dir)["profiles"]["claude"].as_array().unwrap().len(), count);

    // 什么都没填过的空规则：直接删，不建账号。
    let mut s = settings(&meowo_dir);
    s["relay"]["per_agent"]["claude"] = serde_json::json!({ "enabled": false, "base_url": "", "model": "", "auth": "bearer" });
    std::fs::write(meowo_dir.join("settings.json"), s.to_string()).unwrap();
    api::migrate();
    let s = settings(&meowo_dir);
    assert!(s["relay"]["per_agent"].get("claude").is_none());
    assert_eq!(s["profiles"]["claude"].as_array().unwrap().len(), count);

    // ── 5. Codex：账号的 provider 靠 -c 参数声明，模型必填并钉死 ──
    assert!(
        api::create("codex", "", "https://codex.example.com/v1", "", "bearer", "sk-c").is_err(),
        "模型必填的家不能留空模型"
    );
    let c = api::create("codex", "", "https://codex.example.com/v1/", "gpt-x", "bearer", "sk-c").expect("建 Codex 账号");
    let env_c = api::launch_env("codex", Some(&c));
    assert_eq!(get(&env_c, "MEOWO_CODEX_RELAY_KEY"), Some("sk-c"));
    let argv_c = api::launch_argv("codex", Some(&c), &["codex"]);
    assert!(argv_c.iter().any(|a| a == "model_provider=\"meowo-relay\""), "{argv_c:?}");
    assert!(argv_c.iter().any(|a| a == "model_providers.meowo-relay.base_url=\"https://codex.example.com/v1\""), "{argv_c:?}");
    assert!(argv_c.iter().any(|a| a == "model=\"gpt-x\""), "{argv_c:?}");
    // 默认账号与登录账号：参数原样。
    assert_eq!(api::launch_argv("codex", None, &["codex"]), vec!["codex".to_string()]);
    // 钉死模型：只在当前账号是它时；Claude 的模型选填，从不钉死。
    assert_eq!(api::pinned_model("codex"), None);
    api::set_active("codex", &c).unwrap();
    assert_eq!(api::pinned_model("codex").as_deref(), Some("gpt-x"));
    // 新建时选了另一个账号：同名模型不能把请求导向全局账号，非默认模型不能被中转配置覆盖。
    let other = api::create("codex", "", "https://team.example.com/v1", "gpt-x", "bearer", "sk-test").unwrap();
    api::store_models("codex", &other, &["gpt-x", "gpt-y"]).unwrap();
    let args = api::new_session_argv("codex", &other, "gpt-y").unwrap();
    assert!(args.iter().any(|a| a.contains("team.example.com")));
    assert!(args.iter().any(|a| a == "model=\"gpt-y\""));
    assert!(api::new_session_argv("codex", &c, "gpt-y").is_err());
    assert_eq!(api::pinned_model("codex").as_deref(), Some("gpt-x"));
    assert!(api::launch_argv("codex", Some(&other), &["codex"]).contains(&"model=\"gpt-x\"".to_owned()));
    api::remove("codex", &other).unwrap();
    assert!(api::new_session_argv("codex", &other, "gpt-x").is_err());
    api::set_active("claude", &migrated).unwrap();
    assert_eq!(api::pinned_model("claude"), None);
    // Claude 账号不改参数（只走环境变量）。
    assert_eq!(api::launch_argv("claude", Some(&migrated), &["claude"]), vec!["claude".to_string()]);

    // ── 6. OpenCode：配置整段走环境变量 ──
    let o = api::create("opencode", "", "https://oc.example.com/v1", "ds-1", "bearer", "sk-o").expect("建 OpenCode 账号");
    let env_o = api::launch_env("opencode", Some(&o));
    let content = get(&env_o, "OPENCODE_CONFIG_CONTENT").expect("应注入配置");
    assert!(content.contains("https://oc.example.com/v1") && content.contains("sk-o") && content.contains("meowo-relay/ds-1"));

    // ── 7. 对话界面建的会话记下账号：对话里多数家不开 hook，等不到 reporter 写；漏记时恢复
    //       落回默认账号，Codex 的中转参数跟着丢。 ──
    let cwd = meowo_dir.to_string_lossy().to_string();
    assert_eq!(api::chat_row_profile("codex", &cwd, "thread-api", &env_c).as_deref(), Some(c.as_str()));
    assert_eq!(api::chat_row_profile("kimi", &cwd, "session-default", &[]), None);

    // ── 8. 反重力：没有账号目录，API 账号和默认账号共用数据目录，只多注入网关变量 ──
    let g = api::create("antigravity", "", "https://gw.example.com/v1", "gpt-g", "bearer", "sk-g").expect("建反重力账号");
    let env_g = api::launch_env("antigravity", Some(&g));
    assert_eq!(get(&env_g, "MEOWO_PROFILE"), Some(g.as_str()));
    // 默认 OpenAI 协议：多数中转只开 `/v1/chat/completions`，填 `/v1` 结尾的地址时去掉版本段让 agy 自己拼。
    assert_eq!(get(&env_g, "AGY_LLM_GATEWAY_WIRE_PROTOCOL"), Some("openai"));
    assert_eq!(get(&env_g, "AGY_LLM_GATEWAY_URL"), Some("https://gw.example.com"), "不能拼成 /v1/v1beta 之类的 404 地址");
    assert_eq!(get(&env_g, "AGY_LLM_GATEWAY_API_KEY"), Some("sk-g"));
    assert_eq!(get(&env_g, "AGY_LLM_GATEWAY_MODELS"), Some("gpt-g"));
    assert!(
        env_g.iter().all(|(k, _)| !matches!(k.as_str(), "HOME" | "USERPROFILE" | "GEMINI_HOME")),
        "不换目录：数据和默认账号是同一份"
    );
    let g_root = meowo_dir.join("profiles").join("antigravity").join(&g);
    let entries: Vec<_> = std::fs::read_dir(&g_root).expect("账号根目录").flatten().map(|e| e.file_name()).collect();
    assert_eq!(entries.len(), 1, "账号根里只放接入配置，不建数据目录：{entries:?}");
    assert_eq!(api::launch_argv("antigravity", Some(&g), &["agy"]), vec!["agy".to_string()]);
    api::set_active("antigravity", &g).expect("切到反重力 API 账号");
    assert_eq!(api::pinned_model("antigravity").as_deref(), Some("gpt-g"));
    assert!(api::switchable_models("antigravity").is_empty(), "中转只报了一个模型：没得换");
    // 后台拉到中转的模型列表：会话能换的模型全带上，选定的排第一；新建会话窗能换。
    api::store_models("antigravity", &g, &["gpt-h", "gpt-g"]).unwrap();
    assert_eq!(get(&api::launch_env("antigravity", Some(&g)), "AGY_LLM_GATEWAY_MODELS"), Some("gpt-g,gpt-h"));
    assert_eq!(api::switchable_models("antigravity"), vec!["gpt-g".to_string(), "gpt-h".to_string()]);
    assert!(api::set_model("antigravity", &g, "not-on-relay").is_err(), "中转没报过的模型不收");
    api::set_model("antigravity", &g, "gpt-h").unwrap();
    assert_eq!(api::pinned_model("antigravity").as_deref(), Some("gpt-h"));
    assert_eq!(get(&api::launch_env("antigravity", Some(&g)), "AGY_LLM_GATEWAY_MODELS"), Some("gpt-h,gpt-g"));
    api::set_model("antigravity", &g, "gpt-g").unwrap();
    assert_eq!(api::chat_row_profile("antigravity", &cwd, "agy-conv", &env_g).as_deref(), Some(g.as_str()));
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        // 中转账号还在，只切回默认账号。旧会话重启时不能再带中转地址或密钥。
        let mut s = settings(&meowo_dir);
        s["active_profile"].as_object_mut().unwrap().remove("antigravity");
        std::fs::write(meowo_dir.join("settings.json"), s.to_string()).unwrap();
        let official = api::resume_env("agy-conv").unwrap();
        assert_eq!(get(&official, "MEOWO_PROFILE"), None);
        assert!(!official.iter().any(|(key, _)| key.starts_with("AGY_LLM_GATEWAY_")));
        assert_eq!(api::chat_row_profile("antigravity", &cwd, "agy-default", &official), None);
        api::set_active("antigravity", &g).unwrap();
        let relay = api::resume_env("agy-default").unwrap();
        assert_eq!(get(&relay, "MEOWO_PROFILE"), Some(g.as_str()));
        assert_eq!(get(&relay, "AGY_LLM_GATEWAY_URL"), Some("https://gw.example.com"));
        // 对话里单独选过账号：全局切走后仍用它；那个账号删掉后跟全局走，会话不能从此打不开。
        let own = api::create("antigravity", "", "https://own.example.com/v1", "gpt-o", "bearer", "sk-own").unwrap();
        assert_eq!(api::chat_row_profile("antigravity", &cwd, "agy-own", &env_g).as_deref(), Some(g.as_str()));
        api::pin("agy-own", &own);
        assert_eq!(get(&api::resume_env("agy-own").unwrap(), "MEOWO_PROFILE"), Some(own.as_str()));
        api::remove("antigravity", &own).unwrap();
        let after = api::resume_env("agy-own").expect("账号删了会话仍能打开");
        assert_eq!(get(&after, "MEOWO_PROFILE"), Some(g.as_str()));
    }
    // 密钥丢了（备份恢复、DPAPI 解不开）：仍注入网关地址、只缺密钥，请求还是发往中转被拒，
    // 不能什么都不注入、静默改走共用的 Google 登录。
    api::set_secret(&api::secret_key("antigravity", &g), "").unwrap();
    let env_lost = api::launch_env("antigravity", Some(&g));
    assert_eq!(get(&env_lost, "MEOWO_PROFILE"), Some(g.as_str()));
    assert_eq!(get(&env_lost, "AGY_LLM_GATEWAY_URL"), Some("https://gw.example.com"));
    assert_eq!(get(&env_lost, "AGY_LLM_GATEWAY_API_KEY"), None);
    api::remove("antigravity", &g).expect("删反重力账号");
    assert!(!g_root.exists());
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    assert_eq!(get(&api::resume_env("agy-conv").unwrap(), "MEOWO_PROFILE"), None);
    assert!(api::launch_env("antigravity", Some(&g)).is_empty());

    // Grok 的登录凭据优先于 API Key，因此 API 账号也要有独立的 GROK_HOME。
    let grok_home = meowo_dir.join("grok-default");
    std::fs::create_dir_all(&grok_home).unwrap();
    std::env::set_var("GROK_HOME", &grok_home);
    let xai = api::create("grok", "Grok API", "https://example.test/v1/", "fixture-two", "bearer", "test-xai-key").unwrap();
    let xai_env = api::launch_env("grok", Some(&xai));
    let xai_root = meowo_dir.join("profiles").join("grok").join(&xai);
    assert_eq!(PathBuf::from(get(&xai_env, "GROK_HOME").unwrap()), xai_root);
    assert_eq!(get(&xai_env, "XAI_API_KEY"), Some("test-xai-key"));
    assert_eq!(get(&xai_env, "GROK_XAI_API_BASE_URL"), Some("https://example.test/v1"));
    assert_eq!(get(&xai_env, "GROK_DEFAULT_MODEL"), Some("fixture-two"));
    assert_eq!(api::chat_row_profile("grok", &cwd, "grok-api", &xai_env).as_deref(), Some(xai.as_str()));
    assert!(!settings(&meowo_dir).to_string().contains("test-xai-key"));
    assert!(!xai_root.join("auth.json").exists());
    assert!(api::launch_env("grok", None).is_empty());
    // 选中 API 账号时点「系统默认 → 登录」，轮询必须检查刚登录的目录。
    api::set_active("grok", &xai).unwrap();
    assert!(!api::logged_in_as("grok", None));
    std::fs::write(grok_home.join("auth.json"), r#"{"https://auth.x.ai::client":{"key":"test-login"}}"#).unwrap();
    assert!(api::logged_in_as("grok", None));
    assert!(!api::logged_in_as("grok", Some(&xai)));
    api::remove("grok", &xai).unwrap();
    assert!(api::logged_in_as("grok", None));
    assert!(api::secret(&api::secret_key("grok", &xai)).is_none());
    assert!(!xai_root.exists());

    let _ = std::fs::remove_dir_all(&claude_dir);
    let _ = std::fs::remove_dir_all(&meowo_dir);
}
