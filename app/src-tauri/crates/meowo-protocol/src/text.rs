//! 文本字节解码。从 meowo-git 的 fsutil 下沉（2026-12-08，终端解耦第 2b 步）：meowo-git 的 diff/文件查看器
//! 与 meowo-pty 的退出尾巴都要用，放在两边共同依赖的这里。

/// 把可能不是 UTF-8 的文本字节解码成 String：严格 UTF-8 成功则用之；失败按 GBK 解
/// （中文 Windows 上 GBK 源码文件常见，无脑 lossy 会整屏 U+FFFD）；仍失败才 lossy 兜底。
/// git.rs 的 diff 查看器与这里的文件查看器共用，两边口径必须一致。
pub fn decode_text_bytes(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => return text.to_string(),
        // error_len() == None：输入在一个合法多字节序列中间戛然而止——截断读取所致，
        // 本质仍是 UTF-8。只丢不完整的尾巴，不能整体误判成 GBK。
        Err(e) if e.error_len().is_none() => {
            return String::from_utf8_lossy(&bytes[..e.valid_up_to()]).into_owned()
        }
        Err(_) => {}
    }
    let (text, had_errors) = encoding_rs::GBK.decode_without_bom_handling(bytes);
    if !had_errors {
        return text.into_owned();
    }
    // 截断也可能把 GBK 双字节字符切半（错误只在最后一字节）：去尾重试一次。
    if !bytes.is_empty() {
        let (text, had_errors) = encoding_rs::GBK.decode_without_bom_handling(&bytes[..bytes.len() - 1]);
        if !had_errors {
            return text.into_owned();
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}
