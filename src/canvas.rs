/// Bộ vẽ pixel 32-bit BGRA khử răng cưa bằng SDF (Signed Distance Field)
/// giúp bo góc, viền mảnh 1px, hình tròn và thanh trượt mịn tuyệt đối chuẩn Windows 11 Fluent.
pub struct Canvas {
    pub width: i32,
    pub height: i32,
    pixels: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
}

/// Bảng màu Windows 11 Fluent Dark dùng chung cho toàn hệ sinh thái tool.
pub mod theme {
    use super::Rgba;
    use windows_sys::Win32::Foundation::COLORREF;

    pub const BG_TOP: Rgba = Rgba::rgb(28, 31, 38);
    pub const BG_BOTTOM: Rgba = Rgba::rgb(21, 23, 28);
    pub const BG_GLOW: Rgba = Rgba::new(96, 205, 255, 18);

    pub const CARD_BG: Rgba = Rgba::new(42, 46, 56, 235);
    pub const CARD_HOVER: Rgba = Rgba::new(51, 56, 68, 245);
    pub const CARD_BORDER: Rgba = Rgba::new(255, 255, 255, 22);
    pub const CARD_BORDER_HOVER: Rgba = Rgba::new(255, 255, 255, 42);

    pub const TRACK_BG: Rgba = Rgba::new(255, 255, 255, 34);
    pub const ACCENT_START: Rgba = Rgba::rgb(56, 152, 255);
    pub const ACCENT_END: Rgba = Rgba::rgb(96, 205, 255);
    pub const ACCENT_TINT: Rgba = Rgba::new(96, 205, 255, 34);
    pub const ACCENT_TINT_HOVER: Rgba = Rgba::new(96, 205, 255, 52);
    pub const ACCENT_BORDER: Rgba = Rgba::new(96, 205, 255, 120);

    pub const BADGE_HW_BG: Rgba = Rgba::new(96, 205, 255, 28);
    pub const BADGE_SW_BG: Rgba = Rgba::new(255, 194, 76, 30);

    pub const THUMB_OUTER: Rgba = Rgba::rgb(245, 247, 250);
    pub const THUMB_RING: Rgba = Rgba::new(0, 0, 0, 55);
    pub const THUMB_INNER: Rgba = Rgba::rgb(76, 194, 255);

    // COLORREF định dạng 0x00BBGGRR cho DrawTextW
    pub const TEXT_PRIMARY: COLORREF = 0x00FAFAFA;
    pub const TEXT_SECONDARY: COLORREF = 0x00B8B0A8;
    pub const TEXT_ACCENT: COLORREF = 0x00FFCD60;
    pub const TEXT_WARM: COLORREF = 0x0066CCFF;
    pub const DWM_BORDER: u32 = 0x0045403B;
}

/// Pha trộn màu src lên nền dst (công thức alpha blending chuẩn, không tràn số).
pub fn blend_pixel(dst: u32, src: Rgba, coverage: f32) -> u32 {
    let eff_a = ((src.a as f32 / 255.0) * coverage.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    if eff_a <= 0.001 {
        return dst;
    }
    let inv_a = 1.0 - eff_a;
    let db = (dst & 0xFF) as f32;
    let dg = ((dst >> 8) & 0xFF) as f32;
    let dr = ((dst >> 16) & 0xFF) as f32;

    let r = (src.r as f32 * eff_a + dr * inv_a + 0.5).clamp(0.0, 255.0) as u32;
    let g = (src.g as f32 * eff_a + dg * inv_a + 0.5).clamp(0.0, 255.0) as u32;
    let b = (src.b as f32 * eff_a + db * inv_a + 0.5).clamp(0.0, 255.0) as u32;
    (255u32 << 24) | (r << 16) | (g << 8) | b
}

/// Khoảng cách có dấu (SDF) từ điểm (px, py) tới hình chữ nhật bo góc.
pub fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, radius: f32) -> f32 {
    let r = radius.min(hw).min(hh).max(0.0);
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let out_dist = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_dist = qx.max(qy).min(0.0);
    out_dist + in_dist - r
}

fn lerp_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: (a.r as f32 + (b.r as f32 - a.r as f32) * t) as u8,
        g: (a.g as f32 + (b.g as f32 - a.g as f32) * t) as u8,
        b: (a.b as f32 + (b.b as f32 - a.b as f32) * t) as u8,
        a: (a.a as f32 + (b.a as f32 - a.a as f32) * t) as u8,
    }
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self {
            width: w,
            height: h,
            pixels: vec![0xFF15_171C; (w * h) as usize],
        }
    }

    pub fn as_slice(&self) -> &[u32] {
        &self.pixels
    }

    /// Vẽ nền Fluent Dark có chuyển sắc dọc nhẹ và quầng sáng mờ tinh tế góc trên phải.
    pub fn fill_fluent_backdrop(&mut self) {
        let w = self.width as f32;
        let h = self.height as f32;
        let glow_cx = w * 0.85;
        let glow_cy = -h * 0.1;
        let glow_r = w.max(h) * 0.85;

        for y in 0..self.height {
            let ty = y as f32 / h.max(1.0);
            let base = lerp_color(theme::BG_TOP, theme::BG_BOTTOM, ty);
            let base_px =
                (255u32 << 24) | ((base.r as u32) << 16) | ((base.g as u32) << 8) | (base.b as u32);
            let row_offset = (y * self.width) as usize;
            for x in 0..self.width {
                let dx = x as f32 - glow_cx;
                let dy = y as f32 - glow_cy;
                let dist = (dx * dx + dy * dy).sqrt();
                let glow_t = (1.0 - dist / glow_r).clamp(0.0, 1.0).powi(2);
                self.pixels[row_offset + x as usize] = blend_pixel(base_px, theme::BG_GLOW, glow_t);
            }
        }
    }

    /// Vẽ hình chữ nhật bo góc có khử răng cưa và viền mảnh 1px tùy chọn.
    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Rgba,
        border: Option<Rgba>,
    ) {
        let hw = w * 0.5;
        let hh = h * 0.5;
        let cx = x + hw;
        let cy = y + hh;

        let min_x = (x.floor() as i32 - 2).max(0);
        let max_x = ((x + w).ceil() as i32 + 2).min(self.width - 1);
        let min_y = (y.floor() as i32 - 2).max(0);
        let max_y = ((y + h).ceil() as i32 + 2).min(self.height - 1);

        for py in min_y..=max_y {
            let row_offset = (py * self.width) as usize;
            for px in min_x..=max_x {
                let d = rounded_rect_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw, hh, radius);
                let fill_cov = (0.5 - d).clamp(0.0, 1.0);
                let idx = row_offset + px as usize;
                if fill_cov > 0.0 {
                    self.pixels[idx] = blend_pixel(self.pixels[idx], fill, fill_cov);
                }
                if let Some(b_col) = border {
                    // Viền mảnh 1px nằm gọn sát mép trong thẻ
                    let edge_cov = (0.5 - (d + 0.5).abs()).clamp(0.0, 1.0);
                    if edge_cov > 0.0 {
                        self.pixels[idx] = blend_pixel(self.pixels[idx], b_col, edge_cov);
                    }
                }
            }
        }
    }

    /// Vẽ thanh bo tròn chuyển sắc ngang (dùng cho thanh trượt & thanh tiến trình).
    pub fn fill_rounded_gradient_h(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        start: Rgba,
        end: Rgba,
    ) {
        if w <= 0.5 || h <= 0.5 {
            return;
        }
        let hw = w * 0.5;
        let hh = h * 0.5;
        let cx = x + hw;
        let cy = y + hh;

        let min_x = (x.floor() as i32 - 1).max(0);
        let max_x = ((x + w).ceil() as i32 + 1).min(self.width - 1);
        let min_y = (y.floor() as i32 - 1).max(0);
        let max_y = ((y + h).ceil() as i32 + 1).min(self.height - 1);

        for py in min_y..=max_y {
            let row_offset = (py * self.width) as usize;
            for px in min_x..=max_x {
                let d = rounded_rect_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hw, hh, radius);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let t = ((px as f32 - x) / w.max(1.0)).clamp(0.0, 1.0);
                    let col = lerp_color(start, end, t);
                    let idx = row_offset + px as usize;
                    self.pixels[idx] = blend_pixel(self.pixels[idx], col, cov);
                }
            }
        }
    }

    /// Vẽ hình tròn khử răng cưa siêu mịn (nút kéo thanh trượt, nút gạt switch).
    pub fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, color: Rgba) {
        let min_x = ((cx - radius).floor() as i32 - 1).max(0);
        let max_x = ((cx + radius).ceil() as i32 + 1).min(self.width - 1);
        let min_y = ((cy - radius).floor() as i32 - 1).max(0);
        let max_y = ((cy + radius).ceil() as i32 + 1).min(self.height - 1);

        for py in min_y..=max_y {
            let row_offset = (py * self.width) as usize;
            for px in min_x..=max_x {
                let dx = px as f32 + 0.5 - cx;
                let dy = py as f32 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt() - radius;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let idx = row_offset + px as usize;
                    self.pixels[idx] = blend_pixel(self.pixels[idx], color, cov);
                }
            }
        }
    }

    /// Vẽ biểu tượng mặt trời nhỏ khử răng cưa (dùng cho tiêu đề BrightTray).
    pub fn draw_mini_sun(&mut self, cx: f32, cy: f32, scale_f: f32, color: Rgba) {
        self.fill_circle(cx, cy, 3.6 * scale_f, color);
        for i in 0..8 {
            let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
            let rx = cx + angle.cos() * 6.5 * scale_f;
            let ry = cy + angle.sin() * 6.5 * scale_f;
            self.fill_circle(rx, ry, 1.15 * scale_f, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{blend_pixel, rounded_rect_sdf, Canvas, Rgba};

    #[test]
    fn blend_pixel_opaque_replaces_destination() {
        let out = blend_pixel(0xFF00_0000, Rgba::rgb(10, 20, 30), 1.0);
        assert_eq!(out, 0xFF0A_141E);
    }

    #[test]
    fn blend_pixel_zero_coverage_preserves_destination() {
        let out = blend_pixel(0xFF11_2233, Rgba::rgb(255, 255, 255), 0.0);
        assert_eq!(out, 0xFF11_2233);
    }

    #[test]
    fn rounded_rect_sdf_inside_is_negative_outside_is_positive() {
        assert!(rounded_rect_sdf(50.0, 50.0, 50.0, 50.0, 20.0, 10.0, 4.0) < 0.0);
        assert!(rounded_rect_sdf(100.0, 50.0, 50.0, 50.0, 20.0, 10.0, 4.0) > 0.0);
    }

    #[test]
    fn canvas_renders_without_panic() {
        let mut c = Canvas::new(100, 60);
        c.fill_fluent_backdrop();
        c.fill_rounded_rect(8.0, 8.0, 84.0, 44.0, 10.0, Rgba::rgb(40, 44, 52), None);
        c.fill_circle(50.0, 30.0, 6.0, Rgba::rgb(255, 255, 255));
        assert_eq!(c.as_slice().len(), 6000);
    }
}
