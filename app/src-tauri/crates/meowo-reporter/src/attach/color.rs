//! 旧版 Apple Terminal 会把 RGB 分量当成独立的 SGR 指令，前景色也会意外改变背景。
//! 参见 anthropics/claude-code#103418。这里只处理完整的 SGR，其他控制序列由外层透传。

use std::io::Write;

pub(super) fn write_sgr(params: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    out.extend_from_slice(b"\x1b[");
    // 常见的复位、加粗、16 色等不需要拆分。遇到残缺参数也保留原序列。
    let has_color = params
        .windows(2)
        .any(|p| matches!(p, b"38" | b"48" | b"58"));
    if !has_color || rewrite(params, out).is_none() {
        out.truncate(start + 2);
        out.extend_from_slice(params);
    } else if out.len() == start + 2 {
        // 仅有不支持的下划线颜色时整条略过，空的 SGR 会把其他样式一起复位。
        out.truncate(start);
        return;
    } else {
        out.pop(); // 删除最后一个参数后的分隔符，保留显式空参数（复位）。
    }
    out.push(b'm');
}

fn rewrite(params: &[u8], out: &mut Vec<u8>) -> Option<()> {
    let mut fields = std::str::from_utf8(params).ok()?.split(';');
    while let Some(field) = fields.next() {
        let rgb = match field {
            "38" | "48" | "58" => match fields.next()? {
                "2" => Some((field, fields.next()?, fields.next()?, fields.next()?)),
                // 色号本身也可能是 38 或 48，必须与前面的 5 一起消费。
                "5" => {
                    write!(out, "{field};5;{};", fields.next()?).ok()?;
                    continue;
                }
                _ => return None,
            },
            _ => colon_rgb(field),
        };
        match rgb {
            // 旧版不支持单独指定下划线颜色，改写成 58;5;n 仍可能被拆作闪烁和背景色。
            Some(("58", ..)) => continue,
            Some((code, r, g, b)) => {
                let index = nearest(r.parse().ok()?, g.parse().ok()?, b.parse().ok()?);
                write!(out, "{code};5;{index}").ok()?;
            }
            None => out.extend_from_slice(field.as_bytes()),
        }
        out.push(b';');
    }
    Some(())
}

// 冒号形式允许在 RGB 前留空或显式指定 0 作为色彩空间。
fn colon_rgb(field: &str) -> Option<(&str, &str, &str, &str)> {
    let (code @ ("38" | "48" | "58"), rgb) = field.split_once(":2:")? else {
        return None;
    };
    let mut parts = rgb.rsplit(':');
    let (b, g, r) = (parts.next()?, parts.next()?, parts.next()?);
    match parts.next() {
        None | Some("" | "0") if parts.next().is_none() => Some((code, r, g, b)),
        _ => None,
    }
}

/// 前 16 色受用户主题影响，只在 xterm 固定色板的 6³ 色立方和 24 级灰阶之间比较。
fn nearest(r: u8, g: u8, b: u8) -> u8 {
    const LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let rgb = [r, g, b].map(i32::from);
    let [ri, gi, bi] = rgb.map(|v| (0..6).min_by_key(|&i| (LEVELS[i] - v).abs()).unwrap());
    let gray = ((rgb.iter().sum::<i32>() - 3 * 8 + 15) / 30).clamp(0, 23);
    let distance = |other: [i32; 3]| {
        rgb.into_iter()
            .zip(other)
            .map(|(a, b)| (a - b).pow(2))
            .sum::<i32>()
    };
    if distance([8 + gray * 10; 3]) < distance([LEVELS[ri], LEVELS[gi], LEVELS[bi]]) {
        232 + gray as u8
    } else {
        (16 + 36 * ri + 6 * gi + bi) as u8
    }
}
