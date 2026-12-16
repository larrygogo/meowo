//! macOS 菜单栏的喵呜 Logo。眼睛沿用灵动岛的表情，常态从单色模板里镂空，提醒时单独着色。
//! 纯像素绘制，方便在 Windows 上也能验证每一帧。

/// tray-icon 按高 18pt 显示。按 icons/icon.svg 的 1024 画布等比缩到 2x，保留略靠上的眼位。
pub(crate) const WIDTH: usize = 36;
pub(crate) const HEIGHT: usize = WIDTH;
const SCALE: f32 = WIDTH as f32 / 1024.0;
const EYES_X: [f32; 2] = [362.0 * SCALE, 662.0 * SCALE];
const EYE_CY: f32 = 470.0 * SCALE;
const R: f32 = 110.0 * SCALE;

#[derive(PartialEq, Eq)]
pub(crate) struct Frame {
    pub pixels: Vec<u8>,
    pub is_template: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mood {
    Idle,
    Running,
    Pending,
    Waiting,
    Error,
}

/// 表情：灵动岛 Eyes 算出来的那个（islandParts.tsx 的 EyeMode），由前端连同 tone 一起推来，
/// 菜单栏和岛上就是同一个神态。`Auto` = 没给或认不出，按整体状态（Mood）画。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Face {
    Auto,
    Open,
    Dead,
    Frustrated,
    Wide,
    Plead,
    Dizzy,
    Star,
    Surprised,
    Blush,
    Yawn,
    Happy,
    Worried,
    Focus,
    Sleep,
    Drowsy,
}

impl Face {
    pub(crate) fn parse(mode: Option<&str>) -> Face {
        match mode.unwrap_or("") {
            "open" => Face::Open,
            "dead" => Face::Dead,
            "frustrated" => Face::Frustrated,
            "wide" => Face::Wide,
            "plead" => Face::Plead,
            "dizzy" => Face::Dizzy,
            "star" => Face::Star,
            "surprised" => Face::Surprised,
            "blush" => Face::Blush,
            "yawn" => Face::Yawn,
            "happy" => Face::Happy,
            "worried" => Face::Worried,
            "focus" => Face::Focus,
            "sleep" => Face::Sleep,
            "drowsy" => Face::Drowsy,
            _ => Face::Auto,
        }
    }
}

impl Mood {
    /// 前端传来的整体状态（Island.tsx 的 islandTone）。认不出的按空闲。
    pub(crate) fn parse(tone: &str) -> Mood {
        match tone {
            "running" => Mood::Running,
            "pending" => Mood::Pending,
            "waiting" => Mood::Waiting,
            "error" => Mood::Error,
            _ => Mood::Idle,
        }
    }
}

struct Canvas(Vec<f32>);

impl Canvas {
    fn new() -> Self {
        Canvas(vec![0.0; WIDTH * HEIGHT])
    }

    /// 按像素中心到图形的有符号距离画（SDF 抗锯齿），各图形取覆盖度最大值。
    fn paint(&mut self, dist: impl Fn(f32, f32) -> f32) {
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let a = (0.5 - dist(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0);
                let i = y * WIDTH + x;
                self.0[i] = self.0[i].max(a);
            }
        }
    }

    fn eyes(&mut self, dx: f32, dy: f32, radius: f32, open: f32) {
        // 上下眼皮合拢时仍留一条缝，18pt 下才能看出眨眼。
        let half_height = (radius * open).max(1.0);
        for cx in EYES_X {
            self.paint(|px, py| {
                let x = ((px - cx - dx).abs() - (radius - half_height)).max(0.0);
                let y = py - EYE_CY - dy;
                (x * x + y * y).sqrt() - half_height
            });
        }
    }

    fn disc(&mut self, cx: f32, cy: f32, r: f32) {
        self.paint(|px, py| ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r);
    }

    /// 粗线段（叉、笑眼的两笔）。
    fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), half: f32) {
        self.paint(|px, py| {
            let (vx, vy) = (x1 - x0, y1 - y0);
            let t = (((px - x0) * vx + (py - y0) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
            let (qx, qy) = (x0 + vx * t - px, y0 + vy * t - py);
            (qx * qx + qy * qy).sqrt() - half
        });
    }

    fn frame(self, mood: Mood, dark_bar: bool) -> Frame {
        // NSImage 的模板开关作用于整张图。提醒帧按菜单栏配色手绘底板，白底上的眼睛用深一档状态色。
        let tint = match (mood, dark_bar) {
            (Mood::Pending, true) => Some([0xad, 0x66, 0x00]),
            (Mood::Pending, false) => Some([0xff, 0xa1, 0x26]),
            (Mood::Error, true) => Some([0xb5, 0x1c, 0x2e]),
            (Mood::Error, false) => Some([0xff, 0x5c, 0x57]),
            _ => None,
        };
        let mut panel = Canvas::new();
        let radius = 232.0 * SCALE;
        let inner = 488.0 * SCALE - radius;
        panel.paint(|px, py| {
            let x = ((px - WIDTH as f32 / 2.0).abs() - inner).max(0.0);
            let y = ((py - HEIGHT as f32 / 2.0).abs() - inner).max(0.0);
            (x * x + y * y).sqrt() - radius
        });
        let mut pixels = vec![0u8; WIDTH * HEIGHT * 4];
        for (i, px) in pixels.chunks_exact_mut(4).enumerate() {
            let eye = self.0[i];
            let mut alpha = panel.0[i];
            if let Some(color) = tint {
                let base = if dark_bar { 255.0 } else { 0.0 };
                for (channel, value) in px.iter_mut().zip(color) {
                    *channel = (base + (value as f32 - base) * eye).round() as u8;
                }
            } else {
                alpha *= 1.0 - eye;
            }
            px[3] = (alpha * 255.0).round() as u8;
        }
        Frame {
            pixels,
            is_template: tint.is_none(),
        }
    }
}

/// 10 帧/秒时闭眼峰值落在第 1 帧，避免眨眼刚好被两帧夹过去。
fn blink(t: f32) -> f32 {
    ((t - 0.1).abs() / 0.1).min(1.0)
}

/// t 从进入当前状态开始计算。待确认只在刚进入时连眨两下，之后靠颜色持续提示。
pub(crate) fn render(t: f32, mood: Mood, face: Face, dark_bar: bool) -> Frame {
    let mut c = Canvas::new();
    let face = match (face, mood) {
        (Face::Auto | Face::Open, Mood::Pending) => Face::Wide,
        (Face::Auto | Face::Open, Mood::Error) => Face::Dead,
        (Face::Auto | Face::Open, Mood::Waiting) => Face::Happy,
        _ => face,
    };
    let glance = 1.8 * (t * 3.5).sin();
    match face {
        Face::Auto | Face::Open => {
            let dx = if mood == Mood::Running { glance } else { 0.0 };
            c.eyes(dx, 0.0, R, blink(t % 4.0));
        }
        Face::Wide => c.eyes(0.0, 0.0, R + 0.35, blink(t).min(blink(t - 0.3))),
        Face::Surprised => c.eyes(0.0, -0.8, R + 0.35, 1.0),
        Face::Plead => c.eyes(0.0, -1.8, R + 0.35, 1.0),
        Face::Focus => c.eyes(glance, 0.0, R, 0.6),
        Face::Drowsy => c.eyes(0.0, 1.2, R, 0.45),
        Face::Dizzy => {
            for (cx, dir) in EYES_X.into_iter().zip([1.0, -1.0]) {
                let angle = t * 6.0 * dir;
                c.disc(cx + 1.5 * angle.cos(), EYE_CY + 1.5 * angle.sin(), 2.8);
            }
        }
        Face::Frustrated => {
            let shake = 0.6 * (t * 12.0).sin();
            for (cx, dir) in EYES_X.into_iter().zip([1.0, -1.0]) {
                for dy in [-3.2, 3.2] {
                    c.line(
                        (cx + shake - dir * 3.0, EYE_CY + dy),
                        (cx + shake + dir * 2.5, EYE_CY),
                        1.2,
                    );
                }
            }
        }
        Face::Dead => {
            for cx in EYES_X {
                for dy in [-3.0, 3.0] {
                    c.line((cx - 3.0, EYE_CY - dy), (cx + 3.0, EYE_CY + dy), 1.3);
                }
            }
        }
        Face::Happy | Face::Yawn => {
            let dy = if face == Face::Happy { 1.8 } else { -1.4 };
            for cx in EYES_X {
                for dx in [-3.2, 3.2] {
                    c.line((cx + dx, EYE_CY + dy), (cx, EYE_CY - dy), 1.2);
                }
            }
        }
        Face::Star => {
            let radius = 3.5 + 0.5 * (t * 8.0).sin();
            for cx in EYES_X {
                c.line((cx, EYE_CY - radius), (cx, EYE_CY + radius), 1.0);
                c.line((cx - radius, EYE_CY), (cx + radius, EYE_CY), 1.0);
                c.disc(cx, EYE_CY, 2.3);
            }
        }
        Face::Blush => {
            c.eyes(0.0, -1.0, R, 1.0);
            for cx in EYES_X {
                for dx in [-2.0, 1.0] {
                    c.line((cx + dx, EYE_CY + 6.5), (cx + dx + 1.0, EYE_CY + 5.0), 0.8);
                }
            }
        }
        Face::Worried => {
            c.eyes(0.0, 1.5, R - 0.4, 1.0);
            for (cx, dir) in EYES_X.into_iter().zip([1.0, -1.0]) {
                c.line(
                    (cx - dir * 3.0, EYE_CY - 4.0),
                    (cx + dir * 2.0, EYE_CY - 6.0),
                    1.0,
                );
            }
        }
        Face::Sleep => {
            c.eyes(0.0, 1.0, R, 0.0);
            let y = 7.0 - (t * 1.5).sin();
            c.line((23.0, y), (27.0, y), 0.8);
            c.line((27.0, y), (23.0, y + 4.0), 0.8);
            c.line((23.0, y + 4.0), (27.0, y + 4.0), 0.8);
        }
    }
    c.frame(mood, dark_bar)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_at(rgba: &[u8], x: usize, y: usize) -> u8 {
        rgba[(y * WIDTH + x) * 4 + 3]
    }

    #[test]
    fn logo_has_round_cutouts_in_a_solid_panel() {
        let frame = render(0.0, Mood::Idle, Face::Auto, false).pixels;
        assert_eq!(WIDTH, HEIGHT);
        assert_eq!(alpha_at(&frame, 0, 0), 0);
        assert_eq!(alpha_at(&frame, 18, 16), 255);
        assert_eq!(alpha_at(&frame, 18, 29), 255);
        for x in [12, 23] {
            assert_eq!(alpha_at(&frame, x, 16), 0);
            assert_eq!(alpha_at(&frame, x, 14), 0);
            assert_eq!(alpha_at(&frame, x, 11), 255);
        }
    }

    #[test]
    fn running_uses_a_template_and_alerts_only_color_the_eyes() {
        for dark in [true, false] {
            for mood in [Mood::Idle, Mood::Running, Mood::Waiting] {
                let frame = render(0.6, mood, Face::Open, dark);
                assert!(frame.is_template);
                assert!(frame.pixels.chunks_exact(4).all(|p| p[..3] == [0, 0, 0]));
            }
            for (mood, face) in [(Mood::Pending, Face::Wide), (Mood::Error, Face::Dead)] {
                let frame = render(0.8, mood, face, dark);
                assert!(!frame.is_template);
                let center = (16 * WIDTH + 18) * 4;
                let eye = (16 * WIDTH + 12) * 4;
                let rgba = frame.pixels;
                let base = if dark { 255 } else { 0 };
                assert_eq!(rgba[center..center + 4], [base, base, base, 255]);
                assert_eq!(rgba[eye + 3], 255);
                assert!(rgba[eye] > rgba[eye + 1]);
                if mood == Mood::Pending {
                    assert!(rgba[eye + 1] > rgba[eye + 2] + 80);
                } else {
                    assert!(rgba[eye + 1].abs_diff(rgba[eye + 2]) < 32);
                }
            }
        }
    }

    #[test]
    fn idle_eyes_are_open_then_blink() {
        let open = render(0.5, Mood::Idle, Face::Open, false);
        let shut = render(4.1, Mood::Idle, Face::Open, false);
        assert_eq!(alpha_at(&open.pixels, 12, 14), 0);
        assert_eq!(alpha_at(&shut.pixels, 12, 14), 255);
        assert_eq!(alpha_at(&shut.pixels, 12, 16), 0);
    }

    #[test]
    fn pending_blinks_twice_on_entry() {
        let pending = |t| render(t, Mood::Pending, Face::Wide, false).pixels;
        let open = pending(0.0);
        assert_ne!(pending(0.1), open);
        assert_eq!(pending(0.2), open);
        assert_ne!(pending(0.4), open);
        assert_eq!(pending(0.6), open);
        assert_eq!(pending(4.1), open);
    }

    #[test]
    fn running_eyes_look_around() {
        assert_ne!(
            render(0.5, Mood::Running, Face::Auto, false).pixels,
            render(1.0, Mood::Running, Face::Auto, false).pixels
        );
    }

    #[test]
    fn each_mood_draws_something_different() {
        let frames: Vec<Vec<u8>> = [Mood::Idle, Mood::Pending, Mood::Waiting, Mood::Error]
            .into_iter()
            .map(|m| render(0.5, m, Face::Auto, false).pixels)
            .collect();
        for (i, a) in frames.iter().enumerate() {
            assert!(a.iter().skip(3).step_by(4).any(|&v| v > 0), "mood {i} 空白");
            for b in frames.iter().skip(i + 1) {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn every_face_draws_something_and_they_differ() {
        let faces = [
            Face::Open,
            Face::Dead,
            Face::Frustrated,
            Face::Wide,
            Face::Plead,
            Face::Dizzy,
            Face::Star,
            Face::Surprised,
            Face::Blush,
            Face::Yawn,
            Face::Happy,
            Face::Worried,
            Face::Focus,
            Face::Sleep,
            Face::Drowsy,
        ];
        let frames: Vec<Vec<u8>> = faces
            .iter()
            .map(|f| render(0.5, Mood::Idle, *f, false).pixels)
            .collect();
        for (i, a) in frames.iter().enumerate() {
            assert!(
                a.iter().skip(3).step_by(4).any(|&v| v > 0),
                "{:?} 空白",
                faces[i]
            );
            for (j, b) in frames.iter().enumerate().skip(i + 1) {
                assert_ne!(a, b, "{:?} 和 {:?} 画得一样", faces[i], faces[j]);
            }
        }
        // 没给表情、或普通睁眼，都按整体状态画；在跑时眼睛照样左右扫。
        assert_eq!(
            render(0.5, Mood::Running, Face::Open, false).pixels,
            render(0.5, Mood::Running, Face::Auto, false).pixels
        );
        assert_ne!(
            render(0.5, Mood::Running, Face::Open, false).pixels,
            render(1.0, Mood::Running, Face::Open, false).pixels
        );
        assert_eq!(Face::parse(Some("dizzy")), Face::Dizzy);
        assert_eq!(Face::parse(Some("whatever")), Face::Auto);
        assert_eq!(Face::parse(None), Face::Auto);
    }

    /// 把每种表情画成一张拼图（PGM 灰度图）给人看。手动跑：
    /// `cargo test --lib tray_anim::tests::dump_faces -- --ignored`，输出在系统临时目录。
    #[test]
    #[ignore]
    fn dump_faces() {
        let faces = [
            Face::Open,
            Face::Dead,
            Face::Frustrated,
            Face::Wide,
            Face::Plead,
            Face::Dizzy,
            Face::Star,
            Face::Surprised,
            Face::Blush,
            Face::Yawn,
            Face::Happy,
            Face::Worried,
            Face::Focus,
            Face::Sleep,
            Face::Drowsy,
        ];
        let cols = faces.len();
        let (w, h) = (WIDTH * cols + cols - 1, HEIGHT);
        let mut pixels = vec![255u8; w * h];
        for (i, face) in faces.iter().enumerate() {
            let frame = render(0.5, Mood::Idle, *face, false).pixels;
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    pixels[y * w + i * (WIDTH + 1) + x] = 255 - frame[(y * WIDTH + x) * 4 + 3];
                }
            }
        }
        let mut out = format!("P5 {w} {h} 255\n").into_bytes();
        out.extend(pixels);
        std::fs::write(std::env::temp_dir().join("meowo-tray-faces.pgm"), out).unwrap();
    }

    #[test]
    fn parse_falls_back_to_idle() {
        assert_eq!(Mood::parse("running"), Mood::Running);
        assert_eq!(Mood::parse("whatever"), Mood::Idle);
    }
}
