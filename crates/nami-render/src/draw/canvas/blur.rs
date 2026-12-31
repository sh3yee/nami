//! Real-time pure-Rust frosted backdrop blur and Liquid Glass specular rim rendering.

use super::*;

/// Splits one `0xAARRGGBB` pixel into `(r, g, b)` channels.
#[inline(always)]
fn unpack_rgb(px: u32) -> (u32, u32, u32) {
    ((px >> 16) & 0xff, (px >> 8) & 0xff, px & 0xff)
}

/// Applies sRGB saturation scaling around Rec. 601 luma.
#[inline(always)]
fn saturate_rgb(r: u32, g: u32, b: u32, sat_q8: i32) -> (u32, u32, u32) {
    if sat_q8 == 256 {
        return (r, g, b);
    }
    let luma = ((77 * r + 150 * g + 29 * b + 128) >> 8) as i32;
    let scale = |c: u32| -> u32 {
        let v = luma + (((c as i32 - luma) * sat_q8 + 128) >> 8);
        v.clamp(0, 255) as u32
    };
    (scale(r), scale(g), scale(b))
}

/// Performs one horizontal sliding-window box blur pass on packed `0xFFRRGGBB` pixels.
fn box_blur_h(src: &[u32], dst: &mut [u32], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let win = (radius * 2 + 1) as u32;
    let inv = ((1u64 << 20) + u64::from(win / 2)) / u64::from(win);
    let last = w - 1;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut dst[y * w..(y + 1) * w];
        let (r0, g0, b0) = unpack_rgb(row[0]);
        let mut sr = r0 * (radius as u32 + 1);
        let mut sg = g0 * (radius as u32 + 1);
        let mut sb = b0 * (radius as u32 + 1);
        for i in 1..=radius {
            let (r, g, b) = unpack_rgb(row[i.min(last)]);
            sr += r;
            sg += g;
            sb += b;
        }
        for (x, dst_px) in out.iter_mut().enumerate() {
            let r = ((u64::from(sr) * inv + (1 << 19)) >> 20) as u32;
            let g = ((u64::from(sg) * inv + (1 << 19)) >> 20) as u32;
            let b = ((u64::from(sb) * inv + (1 << 19)) >> 20) as u32;
            *dst_px = 0xff00_0000 | (r << 16) | (g << 8) | b;

            let leave = x.saturating_sub(radius);
            let enter = (x + radius + 1).min(last);
            let (lr, lg, lb) = unpack_rgb(row[leave]);
            let (er, eg, eb) = unpack_rgb(row[enter]);
            sr = sr + er - lr;
            sg = sg + eg - lg;
            sb = sb + eb - lb;
        }
    }
}

/// Performs one row-major vertical sliding-window box blur pass on packed `0xFFRRGGBB` pixels,
/// keeping memory access sequential for L1 cache locality.
fn box_blur_v(src: &[u32], dst: &mut [u32], w: usize, h: usize, radius: usize) {
    if radius == 0 || w == 0 || h == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let win = (radius * 2 + 1) as u32;
    let inv = ((1u64 << 20) + u64::from(win / 2)) / u64::from(win);
    let last = h - 1;
    let mut acc_r = vec![0u32; w];
    let mut acc_g = vec![0u32; w];
    let mut acc_b = vec![0u32; w];

    let top = &src[..w];
    let init_weight = radius as u32 + 1;
    for x in 0..w {
        let (r0, g0, b0) = unpack_rgb(top[x]);
        acc_r[x] = r0 * init_weight;
        acc_g[x] = g0 * init_weight;
        acc_b[x] = b0 * init_weight;
    }
    for i in 1..=radius {
        let row = &src[i.min(last) * w..(i.min(last) + 1) * w];
        for x in 0..w {
            let (r, g, b) = unpack_rgb(row[x]);
            acc_r[x] += r;
            acc_g[x] += g;
            acc_b[x] += b;
        }
    }

    for y in 0..h {
        let out = &mut dst[y * w..(y + 1) * w];
        let leave_row = &src[y.saturating_sub(radius) * w..(y.saturating_sub(radius) + 1) * w];
        let enter_idx = (y + radius + 1).min(last);
        let enter_row = &src[enter_idx * w..(enter_idx + 1) * w];
        for x in 0..w {
            let r = ((u64::from(acc_r[x]) * inv + (1 << 19)) >> 20) as u32;
            let g = ((u64::from(acc_g[x]) * inv + (1 << 19)) >> 20) as u32;
            let b = ((u64::from(acc_b[x]) * inv + (1 << 19)) >> 20) as u32;
            out[x] = 0xff00_0000 | (r << 16) | (g << 8) | b;

            let (lr, lg, lb) = unpack_rgb(leave_row[x]);
            let (er, eg, eb) = unpack_rgb(enter_row[x]);
            acc_r[x] = acc_r[x] + er - lr;
            acc_g[x] = acc_g[x] + eg - lg;
            acc_b[x] = acc_b[x] + eb - lb;
        }
    }
}

impl Canvas<'_> {
    /// Blurs the live canvas pixels behind rounded rectangle `area`, boosts saturation,
    /// and composites translucent `tint` (`0xAARRGGBB`) inside the antialiased rounded mask.
    pub fn backdrop_blur(
        &mut self,
        area: IRect,
        radius: f32,
        blur_radius: f32,
        saturation: f32,
        tint: u32,
        clip: IRect,
    ) {
        let Some(v) = self.visible(area, clip) else {
            return;
        };
        let limit = ((area.x1 - area.x0).min(area.y1 - area.y0) as f32 / 2.0).max(0.0);
        let r = radius.clamp(0.0, limit);
        let blur_px = blur_radius.clamp(0.0, 96.0);
        if blur_px < 0.75 {
            self.rounded_rect(area, [r; 4], tint, clip, None);
            return;
        }

        // Expand source sampling window so edges blur cleanly against surrounding canvas pixels.
        let pad = (blur_px.ceil() as i32).min(48);
        let src_x0 = (v.x0 - pad).max(0);
        let src_y0 = (v.y0 - pad).max(0);
        let src_x1 = (v.x1 + pad).min(self.width as i32);
        let src_y1 = (v.y1 + pad).min(self.height as i32);
        let src_w = (src_x1 - src_x0) as usize;
        let src_h = (src_y1 - src_y0) as usize;
        if src_w == 0 || src_h == 0 {
            return;
        }

        // Adaptive 4x / 2x box downsampling keeps large HiDPI frosted backdrops buttery at 60-120fps.
        let ds: usize = if blur_px >= 9.0 && src_w >= 16 && src_h >= 16 {
            4
        } else if blur_px >= 3.5 && src_w >= 8 && src_h >= 8 {
            2
        } else {
            1
        };
        let (bw, bh, mut buf_a) = if ds == 4 {
            let bw = src_w.div_ceil(4);
            let bh = src_h.div_ceil(4);
            let mut grid = vec![0u32; bw * bh];
            for by in 0..bh {
                let y0 = (src_y0 as usize + by * 4).min(self.height - 1);
                let y1 = (y0 + 2).min(src_y1 as usize - 1);
                let row0 = &self.px[y0 * self.stride..];
                let row1 = &self.px[y1 * self.stride..];
                for bx in 0..bw {
                    let x0 = (src_x0 as usize + bx * 4).min(self.width - 1);
                    let x1 = (x0 + 2).min(src_x1 as usize - 1);
                    let (r00, g00, b00) = unpack_rgb(row0[x0]);
                    let (r10, g10, b10) = unpack_rgb(row0[x1]);
                    let (r01, g01, b01) = unpack_rgb(row1[x0]);
                    let (r11, g11, b11) = unpack_rgb(row1[x1]);
                    let r = (r00 + r10 + r01 + r11 + 2) >> 2;
                    let g = (g00 + g10 + g01 + g11 + 2) >> 2;
                    let b = (b00 + b10 + b01 + b11 + 2) >> 2;
                    grid[by * bw + bx] = 0xff00_0000 | (r << 16) | (g << 8) | b;
                }
            }
            (bw, bh, grid)
        } else if ds == 2 {
            let bw = src_w.div_ceil(2);
            let bh = src_h.div_ceil(2);
            let mut grid = vec![0u32; bw * bh];
            for by in 0..bh {
                let y0 = (src_y0 as usize + by * 2).min(self.height - 1);
                let y1 = (y0 + 1).min(src_y1 as usize - 1);
                let row0 = &self.px[y0 * self.stride..];
                let row1 = &self.px[y1 * self.stride..];
                for bx in 0..bw {
                    let x0 = (src_x0 as usize + bx * 2).min(self.width - 1);
                    let x1 = (x0 + 1).min(src_x1 as usize - 1);
                    let (r00, g00, b00) = unpack_rgb(row0[x0]);
                    let (r10, g10, b10) = unpack_rgb(row0[x1]);
                    let (r01, g01, b01) = unpack_rgb(row1[x0]);
                    let (r11, g11, b11) = unpack_rgb(row1[x1]);
                    let r = (r00 + r10 + r01 + r11 + 2) >> 2;
                    let g = (g00 + g10 + g01 + g11 + 2) >> 2;
                    let b = (b00 + b10 + b01 + b11 + 2) >> 2;
                    grid[by * bw + bx] = 0xff00_0000 | (r << 16) | (g << 8) | b;
                }
            }
            (bw, bh, grid)
        } else {
            let mut grid = vec![0u32; src_w * src_h];
            for sy in 0..src_h {
                let src_row = (src_y0 as usize + sy) * self.stride + src_x0 as usize;
                grid[sy * src_w..(sy + 1) * src_w]
                    .copy_from_slice(&self.px[src_row..src_row + src_w]);
            }
            (src_w, src_h, grid)
        };

        let mut buf_b = vec![0u32; bw * bh];
        // Three box blur passes approximate a smooth Gaussian with radius ≈ blur_px.
        let eff_sigma = blur_px / ds as f32;
        let pass_r = ((eff_sigma * 0.58).round() as usize).clamp(1, 36);
        for _ in 0..3 {
            box_blur_h(&buf_a, &mut buf_b, bw, bh, pass_r);
            box_blur_v(&buf_b, &mut buf_a, bw, bh, pass_r);
        }

        let sat_q8 = (saturation.clamp(0.0, 3.0) * 256.0).round() as i32;
        if sat_q8 != 256 {
            for px in &mut buf_a {
                let (cr, cg, cb) = unpack_rgb(*px);
                let (sr, sg, sb) = saturate_rgb(cr, cg, cb, sat_q8);
                *px = 0xff00_0000 | (sr << 16) | (sg << 8) | sb;
            }
        }

        let tint_a = (tint >> 24) & 0xff;
        let tint_rb = tint & 0x00ff_00ff;
        let tint_g = (tint >> 8) & 0xff;

        // Pre-apply tint directly onto the small blurred buffer so the full-resolution upsample loop
        // avoids redundant per-pixel tint blending.
        if tint_a >= 255 {
            let opaque_tint = tint | 0xff00_0000;
            buf_a.fill(opaque_tint);
        } else if tint_a > 0 {
            for px in &mut buf_a {
                *px = mix_pre(*px, tint_rb, tint_g, tint_a);
            }
        }

        // Precompute horizontal bilinear lookup table once for the visible span.
        let vis_w = (v.x1 - v.x0) as usize;
        let inv_ds = 1.0 / ds as f32;
        let x_lut: Vec<(usize, usize, u32)> = if ds > 1 {
            let max_x = (bw - 1) as f32;
            (0..vis_w)
                .map(|i| {
                    let fx = ((v.x0 + i as i32 - src_x0) as f32 * inv_ds).clamp(0.0, max_x);
                    let x0 = fx.floor() as usize;
                    let x1 = (x0 + 1).min(bw - 1);
                    let tx = ((fx - x0 as f32) * 256.0 + 0.5) as u32;
                    (x0, x1, tx)
                })
                .collect()
        } else {
            Vec::new()
        };

        let r_ceil = r.ceil() as i32;
        let max_y = (bh - 1) as f32;
        let stride = self.stride;
        let total_rows = (v.y1 - v.y0) as usize;
        let x_start = v.x0 as usize;
        let buf_ref = &buf_a;
        let x_lut_ref = &x_lut;

        let run_band = |dst_band: &mut [u32], band_y0: i32| {
            let rows = dst_band.len() / stride;
            for local_y in 0..rows {
                let y = band_y0 + local_y as i32;
                let py = y as f32 + 0.5;
                let (solid0, solid1) =
                    if r <= 0.5 || (y >= area.y0 + r_ceil && y < area.y1 - r_ceil) {
                        (v.x0, v.x1)
                    } else {
                        (
                            (area.x0 + r_ceil).clamp(v.x0, v.x1),
                            (area.x1 - r_ceil).clamp(v.x0, v.x1),
                        )
                    };
                let row = &mut dst_band[local_y * stride + x_start..][..vis_w];

                if ds > 1 {
                    let fy = ((y - src_y0) as f32 * inv_ds).clamp(0.0, max_y);
                    let y0 = fy.floor() as usize;
                    let y1 = (y0 + 1).min(bh - 1);
                    let ty = ((fy - y0 as f32) * 256.0 + 0.5) as u32;
                    let row0 = &buf_ref[y0 * bw..(y0 + 1) * bw];
                    let row1 = &buf_ref[y1 * bw..(y1 + 1) * bw];

                    let s0 = (solid0 - v.x0) as usize;
                    let s1 = (solid1 - v.x0) as usize;

                    // Fast path: interior solid pixels (cov == 255), zero float math.
                    for i in s0..s1 {
                        let (x0, x1, tx) = x_lut_ref[i];
                        let top = lerp(row0[x0], row0[x1], tx);
                        let bot = lerp(row1[x0], row1[x1], tx);
                        row[i] = lerp(top, bot, ty);
                    }

                    // Rounded corner edge pixels only.
                    for i in (0..s0).chain(s1..vis_w) {
                        let px = (v.x0 + i as i32) as f32 + 0.5;
                        let d = rounded_distance(area, r, px, py);
                        let cov = ((0.5 - d).clamp(0.0, 1.0) * 255.0) as u32;
                        if cov == 0 {
                            continue;
                        }
                        let (x0, x1, tx) = x_lut_ref[i];
                        let top = lerp(row0[x0], row0[x1], tx);
                        let bot = lerp(row1[x0], row1[x1], tx);
                        let sample = lerp(top, bot, ty);
                        row[i] = if cov >= 255 {
                            sample
                        } else {
                            mix(row[i], sample, cov)
                        };
                    }
                } else {
                    let src_row = &buf_ref[(y - src_y0) as usize * bw..];
                    let x_off = (v.x0 - src_x0) as usize;
                    let s0 = (solid0 - v.x0) as usize;
                    let s1 = (solid1 - v.x0) as usize;
                    row[s0..s1].copy_from_slice(&src_row[x_off + s0..x_off + s1]);
                    for i in (0..s0).chain(s1..vis_w) {
                        let px = (v.x0 + i as i32) as f32 + 0.5;
                        let d = rounded_distance(area, r, px, py);
                        let cov = ((0.5 - d).clamp(0.0, 1.0) * 255.0) as u32;
                        if cov == 0 {
                            continue;
                        }
                        let sample = src_row[x_off + i];
                        row[i] = if cov >= 255 {
                            sample
                        } else {
                            mix(row[i], sample, cov)
                        };
                    }
                }
            }
        };

        let dst_all = &mut self.px[v.y0 as usize * stride..v.y1 as usize * stride];
        #[cfg(not(target_arch = "wasm32"))]
        {
            if total_rows * vis_w >= 250_000 && total_rows >= 32 {
                let threads =
                    std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 6));
                let chunk_rows = total_rows.div_ceil(threads);
                let chunk_len = chunk_rows * stride;
                std::thread::scope(|scope| {
                    for (idx, band) in dst_all.chunks_mut(chunk_len).enumerate() {
                        let band_y0 = v.y0 + (idx * chunk_rows) as i32;
                        scope.spawn(move || run_band(band, band_y0));
                    }
                });
                return;
            }
        }
        run_band(dst_all, v.y0);
    }

    /// Paints antialiased Liquid Glass edges around rounded rectangle `area`:
    /// - a crisp outer hairline border (`outer_border`),
    /// - an inner 1px specular sheen ring (`inner_border`),
    /// - a bright top-edge specular rim glint (`rim_color`, matching `inset 0 1px 0`).
    #[allow(clippy::too_many_arguments)]
    pub fn glass_rim(
        &mut self,
        area: IRect,
        radius: f32,
        scale: f32,
        rim_color: u32,
        inner_border: u32,
        outer_border: u32,
        clip: IRect,
    ) {
        let rim_a = (rim_color >> 24) & 0xff;
        let inner_a = (inner_border >> 24) & 0xff;
        let outer_a = (outer_border >> 24) & 0xff;
        if rim_a == 0 && inner_a == 0 && outer_a == 0 {
            return;
        }
        let limit = ((area.x1 - area.x0).min(area.y1 - area.y0) as f32 / 2.0).max(0.0);
        let r = radius.clamp(0.0, limit);
        let outer_w = (0.75 * scale).max(1.0);
        let inner_w = (1.0 * scale).max(1.0);
        let expand = outer_w.ceil() as i32 + 1;
        let expanded = IRect {
            x0: area.x0 - expand,
            y0: area.y0 - expand,
            x1: area.x1 + expand,
            y1: area.y1 + expand,
        };
        let Some(v) = self.visible(expanded, clip) else {
            return;
        };

        let band = (inner_w.ceil() as i32 + r.ceil() as i32 + 2).max(4);
        let inner_top = area.y0 + band;
        let inner_bot = area.y1 - band;
        let inner_left = area.x0 + band;
        let inner_right = area.x1 - band;
        let top_glint_span = (inner_w + 0.5).max(1.25);

        for y in v.y0..v.y1 {
            let py = y as f32 + 0.5;
            let row = self.span(y, v.x0, v.x1);
            let skip_middle = y >= inner_top && y < inner_bot && inner_left < inner_right;
            let mut x = v.x0;
            while x < v.x1 {
                if skip_middle && x == inner_left {
                    x = inner_right;
                    continue;
                }
                let px = x as f32 + 0.5;
                let d = rounded_distance(area, r, px, py);
                let slot = &mut row[(x - v.x0) as usize];

                // 1. Inner 1px border (`-inner_w .. 0.0`).
                if inner_a > 0 && d < 0.5 && d > -(inner_w + 0.5) {
                    let in_cov = (0.5 - d).clamp(0.0, 1.0);
                    let hole_cov = (d + inner_w + 0.5).clamp(0.0, 1.0);
                    let cov = ((in_cov * hole_cov) * 255.0) as u32;
                    if cov > 0 {
                        *slot = blend(*slot, inner_border, cov);
                    }
                }

                // 2. Top-edge specular rim (`inset 0 1px 0`), fading cleanly around top corners.
                let dy_top = py - area.y0 as f32;
                if rim_a > 0 && d < 0.5 && dy_top >= 0.0 && dy_top < (r.max(top_glint_span) + 1.0) {
                    let in_cov = (0.5 - d).clamp(0.0, 1.0);
                    // Highlight follows the top inner arc: strongest along the flat top edge,
                    // tapering gently down the upper rounded corners.
                    let rim_band = (d + top_glint_span + 0.5).clamp(0.0, 1.0);
                    let corner_fade = if dy_top <= top_glint_span {
                        1.0
                    } else if r > top_glint_span {
                        (1.0 - (dy_top - top_glint_span) / (r * 0.75).max(1.0)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let cov = ((in_cov * rim_band * corner_fade) * 255.0) as u32;
                    if cov > 0 {
                        *slot = blend(*slot, rim_color, cov);
                    }
                }

                // 3. Outer hairline border (`0.0 .. outer_w`).
                if outer_a > 0 && d > -0.5 && d < outer_w + 0.5 {
                    let outside_cov = (d + 0.5).clamp(0.0, 1.0);
                    let edge_cov = (outer_w + 0.5 - d).clamp(0.0, 1.0);
                    let cov = ((outside_cov * edge_cov) * 255.0) as u32;
                    if cov > 0 {
                        *slot = blend(*slot, outer_border, cov);
                    }
                }

                x += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Color, GlassSpec, Rect, Renderer};

    #[test]
    fn backdrop_blur_smooths_sharp_edge_and_preserves_outside_pixels() {
        let mut renderer =
            Renderer::offscreen(120.0, 80.0, 1.0, Color::hex(0x101010), None, None).unwrap();
        renderer.draw(|frame| {
            // Left half bright red, right half bright blue -> sharp seam at x=60.
            frame.rect(Rect::new(0.0, 0.0, 60.0, 80.0), Color::hex(0xff2020));
            frame.rect(Rect::new(60.0, 0.0, 60.0, 80.0), Color::hex(0x2060ff));
            frame.backdrop_blur(
                Rect::new(30.0, 16.0, 60.0, 48.0),
                10.0,
                12.0,
                1.2,
                Color::hex(0xffffff).alpha(0.15),
                frame.bounds(),
            );
        });
        let img = renderer.image().unwrap();
        let pixel = |x: usize, y: usize| -> (u8, u8, u8) {
            let p = img.pixels[y * img.width as usize + x];
            (
                ((p >> 16) & 0xff) as u8,
                ((p >> 8) & 0xff) as u8,
                (p & 0xff) as u8,
            )
        };

        // Outside the glass rectangle must stay untouched crisp red / blue.
        assert_eq!(pixel(10, 10), (0xff, 0x20, 0x20));
        assert_eq!(pixel(110, 10), (0x20, 0x60, 0xff));
        // Rounded corner outside pixel (30, 16) should remain pure red.
        assert_eq!(pixel(30, 16), (0xff, 0x20, 0x20));

        // Near the blurred seam inside the glass card, red and blue must mix smoothly.
        let seam_left = pixel(59, 40);
        let seam_right = pixel(61, 40);
        assert!(
            seam_left.2 > 80 && seam_right.0 > 80,
            "expected blurred seam mixing, got left={seam_left:?} right={seam_right:?}"
        );
    }

    #[test]
    fn glass_surface_renders_distinct_standard_and_liquid_glass_modes() {
        let render_with = |spec: GlassSpec| -> Vec<u32> {
            let mut renderer =
                Renderer::offscreen(160.0, 100.0, 2.0, Color::hex(0xf6f6f8), None, None).unwrap();
            renderer.draw(|frame| {
                frame.rect(Rect::new(0.0, 0.0, 160.0, 50.0), Color::hex(0x007aff));
                frame.rect(Rect::new(0.0, 50.0, 160.0, 50.0), Color::hex(0xffffff));
                frame.glass_surface(
                    Rect::new(24.0, 20.0, 112.0, 60.0),
                    12.0,
                    spec,
                    frame.bounds(),
                );
            });
            renderer.image().unwrap().pixels.clone()
        };

        let glass = render_with(GlassSpec::sheet(false));
        let standard = render_with(GlassSpec::standard(
            false,
            Color::hex(0xffffff),
            Color::hex(0x000000).alpha(0.10),
        ));
        assert_ne!(glass, standard);

        // In liquid glass mode, the center seam picks up blurred blue tint; in standard mode it's pure opaque white.
        let center_idx = 100 * 320 + 160;
        let sp = standard[center_idx];
        assert_eq!(sp & 0x00ff_ffff, 0x00ff_ffff);
        let gp = glass[center_idx];
        let (gr, gb) = ((gp >> 16) & 0xff, gp & 0xff);
        assert!(
            gb > gr,
            "expected glass center to transmit bluish backdrop tint, got r={gr} b={gb}"
        );
    }

    #[test]
    fn large_radius_backdrop_blur_uses_quad_downsample_cleanly() {
        let mut renderer =
            Renderer::offscreen(240.0, 140.0, 2.0, Color::hex(0xffffff), None, None).unwrap();
        renderer.draw(|frame| {
            frame.rect(Rect::new(0.0, 0.0, 120.0, 140.0), Color::hex(0xff3030));
            frame.rect(Rect::new(120.0, 0.0, 120.0, 140.0), Color::hex(0x2060ff));
            frame.backdrop_blur(
                Rect::new(20.0, 20.0, 200.0, 100.0),
                12.0,
                16.0,
                1.15,
                Color::hex(0x000000).alpha(0.18),
                frame.bounds(),
            );
        });
        let img = renderer.image().unwrap();
        let stride = img.width as usize;
        let pixel = |x: usize, y: usize| {
            let p = img.pixels[y * stride + x];
            (
                ((p >> 16) & 0xff) as u8,
                ((p >> 8) & 0xff) as u8,
                (p & 0xff) as u8,
            )
        };
        // Unblurred margin outside the blurred rect stays crisp.
        assert_eq!(pixel(10, 10), (0xff, 0x30, 0x30));
        assert_eq!(pixel(460, 10), (0x20, 0x60, 0xff));
        // Across the center seam (x = 240 px at 2x scale), red and blue blend cleanly.
        let seam = pixel(240, 140);
        assert!(
            seam.0 > 70 && seam.2 > 70,
            "expected large-radius 4x blur seam mixing, got {seam:?}"
        );
    }

    #[test]
    fn restore_blended_tinted_interpolates_and_tints_cleanly() {
        let mut renderer =
            Renderer::offscreen(120.0, 80.0, 2.0, Color::hex(0x000000), None, None).unwrap();
        let mut clean = crate::Snapshot::default();
        let mut blurred = crate::Snapshot::default();
        renderer.draw(|frame| {
            let bounds = frame.bounds();
            frame.rect(bounds, Color::hex(0xff0000));
            frame.snapshot_into(bounds, &mut clean);
            frame.rect(bounds, Color::hex(0x0000ff));
            frame.snapshot_into(bounds, &mut blurred);
            frame.restore_blended_tinted(&clean, &blurred, 0.5, Color::hex(0x000000).alpha(0.5));
        });
        let img = renderer.image().unwrap();
        let p = img.pixels[0];
        let (r, g, b) = (
            ((p >> 16) & 0xff) as i32,
            ((p >> 8) & 0xff) as i32,
            (p & 0xff) as i32,
        );
        // 50% red + 50% blue = (128, 0, 128), darkened 50% toward black = ~(64, 0, 64).
        assert!(
            (r - 64).abs() <= 4 && g <= 2 && (b - 64).abs() <= 4,
            "got ({r}, {g}, {b})"
        );
        clean.release();
        blurred.release();
        assert!(!clean.covers(Rect::new(0.0, 0.0, 120.0, 80.0), 2.0));
    }
}
