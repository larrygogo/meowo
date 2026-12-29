use super::*;

impl BrowserPanes {
    /// 会话换了编号（新会话认领、/clear 换代）：浏览器归属跟过去。
    pub(crate) fn reassign_owner(&self, from: i64, to: i64) {
        if let Ok(mut map) = self.panes.lock() {
            for info in map.values_mut().filter(|info| info.owner == from) {
                info.owner = to;
            }
        }
    }

    /// 会话结束 / 关闭时关掉它在面板里开的所有浏览器。
    pub(crate) fn close_owner(&self, app: &tauri::AppHandle, owner: i64) {
        let ids: Vec<u32> = match self.panes.lock() {
            Ok(mut map) => {
                let ids: Vec<u32> = map
                    .values()
                    .filter(|info| info.owner == owner)
                    .map(|info| info.id)
                    .collect();
                for id in &ids {
                    map.remove(id);
                }
                ids
            }
            Err(_) => return,
        };
        for id in ids {
            let _ = dispose(app, id);
        }
    }

    /// chat 窗口销毁时调用：子 webview 已随窗口没了，表里的记录也作废。
    pub(crate) fn clear(&self) {
        if let Ok(mut panes) = self.panes.lock() {
            panes.clear();
        }
        if let Ok(mut map) = bars().lock() {
            map.clear();
        }
    }

    pub(crate) fn reserve(&self, owner: i64, target: &Url, extensions_enabled: bool) -> Result<u32, String> {
        let id = {
            let mut next = self.next_id.lock().map_err(|e| e.to_string())?;
            *next += 1;
            *next
        };
        let info = BrowserPaneInfo {
            id,
            owner,
            url: target.to_string(),
            title: String::new(),
            loading: target.as_str() != BLANK,
            agent_active: false,
            agent_paused: false,
            agent_generation: 0,
            agent_name: None,
            agent_action: None,
            zoom: 1.0,
            downloads: Vec::new(),
            permission: None,
            blocked: None,
            emulation: None,
            extensions_enabled,
            placement: Placement::Hidden,
            viewport: DEFAULT_VIEWPORT,
            shown: DEFAULT_VIEWPORT,
            origin: (0.0, 0.0),
            emulation_target: None,
            keep_rendering: false,
            ready: false,
            operation: Arc::new(Mutex::new(())),
        };
        // 先占名额，检查和登记必须在同一把锁内，否则最后一个名额可能分给多个并发请求。
        let mut map = self.panes.lock().map_err(|e| e.to_string())?;
        if map.len() >= MAX_PANES {
            return Err("browser_pane/too_many".into());
        }
        map.insert(id, info);
        Ok(id)
    }

    pub(super) fn finish_open(&self, id: u32) -> Result<BrowserPaneInfo, String> {
        // add_child 在主线程创建期间，加载回调、会话改号和关闭都可能先一步到达。
        let mut map = self.panes.lock().map_err(|e| e.to_string())?;
        let info = map.get_mut(&id).ok_or("browser_pane/not_found")?;
        info.ready = true;
        Ok(info.clone())
    }
}

pub(crate) fn dispose(app: &tauri::AppHandle, id: u32) -> Result<(), String> {
    crate::browser_permission::forget(app, id);
    close_bar(app, id);
    if let Ok(webview) = webview(app, id) {
        webview.close().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_during_creation_cannot_be_published() {
        let panes = BrowserPanes::default();
        let id = panes.reserve(1, &Url::parse(BLANK).unwrap(), false).unwrap();
        panes.clear();
        assert_eq!(
            panes.finish_open(id).err().as_deref(),
            Some("browser_pane/not_found")
        );
    }

    #[test]
    fn pane_created_after_owner_change_returns_current_state() {
        let panes = BrowserPanes::default();
        let id = panes.reserve(1, &Url::parse(BLANK).unwrap(), false).unwrap();
        panes.reassign_owner(1, 2);
        assert_eq!(panes.finish_open(id).unwrap().owner, 2);
    }

    #[test]
    fn pending_panes_count_towards_the_limit() {
        let panes = BrowserPanes::default();
        let target = Url::parse(BLANK).unwrap();
        for owner in 0..MAX_PANES {
            panes.reserve(owner as i64, &target, false).unwrap();
        }
        assert_eq!(
            panes.reserve(1, &target, false).err().as_deref(),
            Some("browser_pane/too_many")
        );
        panes.panes.lock().unwrap().remove(&1);
        assert!(panes.reserve(1, &target, false).is_ok());
    }
}
