// SPDX-License-Identifier: AGPL-3.0-only
//! The glyph provider the scene build calls: `apoth-font` rasterises, `apoth-render`'s atlas
//! places, uploads are queued here and flushed to the renderer after the scene update.
//! Render thread only. One glyph per cell; a multi-scalar cluster is shaped as a whole
//! (T-06 §5) and composed into one image for its cell (UNICODE-03), ligatures across cells
//! still not fused.
//! Misses rasterise inline under the T-07 §4 budget (16 glyphs or 1 ms per frame, echo rows
//! exempt); the rest answer `Pending` and are retried next frame. The T-00 §4.2 worker pool
//! that would take them is not built yet (M11 gap).
//!
//! Atlas pages are never evicted piecemeal: scene rows bake page coordinates when built and
//! unchanged rows are not looked up again, so a silently reused page would show other
//! glyphs' texels. A full atlas clears everything and raises `flushed`, and the render
//! thread rebuilds every row.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use apoth_font::builtin::{SpriteCache, SpriteParams, is_sprite};
use apoth_font::config::Style;
use apoth_font::metrics::CellMetrics;
use apoth_font::raster::{ColorBitmap, GlyphBitmap, GlyphCache, RasterParams, Rasterizer};
use apoth_font::shape::{ClusterGlyph, RowShaper};
use apoth_font::system::FontSystem;
use apoth_render::atlas::{Atlas, AtlasError, MissBudget};
use apoth_render::renderer::Renderer;
use apoth_render::scene::{AtlasGlyph, GlyphLookup, GlyphProvider, GlyphRequest, Half};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct AKey {
    face: u64,
    glyph: u32,
    half: u8,
    kind: u8,
}

const KIND_OUTLINE: u8 = 0;
const KIND_SPRITE: u8 = 1;
const KIND_TOFU: u8 = 2;
const KIND_COLOR: u8 = 3;
/// A multi-scalar cluster drawn as one composed image; `glyph` is its interned id.
const KIND_CLUSTER: u8 = 4;
/// Distinct clusters kept per atlas generation; output past this draws its first scalar.
const MAX_CLUSTERS: usize = 8192;

/// One shaped glyph of a cluster, placed in cell space (`y` is the top row, down positive).
struct Part<'a> {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    data: &'a [u8],
}

/// A cluster image in cell space: origin `x, y` relative to the cell origin.
struct Canvas {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    data: Vec<u8>,
}

/// Composites `parts` clipped to columns `[0, span)` into one image. `channels` is 1 for
/// coverage and 4 for premultiplied RGBA; the last channel is alpha. Overlaps use "over".
fn compose(parts: &[Part<'_>], span: i32, channels: usize) -> Option<Canvas> {
    let mut bounds: Option<(i32, i32, i32, i32)> = None;
    for p in parts {
        let x0 = p.x.max(0);
        let x1 = (p.x + p.w as i32).min(span);
        if x1 <= x0 || p.h == 0 {
            continue;
        }
        let y1 = p.y + p.h as i32;
        let b = bounds.get_or_insert((x0, p.y, x1, y1));
        b.0 = b.0.min(x0);
        b.1 = b.1.min(p.y);
        b.2 = b.2.max(x1);
        b.3 = b.3.max(y1);
    }
    let (x0, y0, x1, y1) = bounds?;
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut data = vec![0u8; w * h * channels];
    for p in parts {
        let pw = p.w as usize;
        for row in 0..p.h as usize {
            let oy = p.y + row as i32 - y0;
            if oy < 0 || oy >= h as i32 {
                continue;
            }
            for col in 0..pw {
                let cx = p.x + col as i32;
                if cx < x0 || cx >= x1 {
                    continue;
                }
                let src = &p.data[(row * pw + col) * channels..][..channels];
                let ox = (cx - x0) as usize;
                let dst = &mut data[(oy as usize * w + ox) * channels..][..channels];
                let inv = 255 - u32::from(src[channels - 1]);
                for (d, s) in dst.iter_mut().zip(src) {
                    *d = (u32::from(*s) + (u32::from(*d) * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    }
    Some(Canvas {
        x: x0,
        y: y0,
        w: w as u32,
        h: h as u32,
        data,
    })
}

struct Upload {
    color: bool,
    page: u16,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    data: Vec<u8>,
}

pub(crate) struct Glyphs {
    pub(crate) fonts: FontSystem,
    rast: Rasterizer,
    cache: GlyphCache,
    sprites: SpriteCache,
    mask: Atlas<AKey>,
    color: Atlas<AKey>,
    ready: HashMap<AKey, GlyphLookup>,
    /// (code point, style, half) to the resolved key and answer, for cluster-free requests.
    front: HashMap<u64, (AKey, GlyphLookup)>,
    /// Shaper for multi-scalar clusters, its scratch glyph list, and the interned cluster ids
    /// (key: flags then the scalars). Cleared with the atlas, since the ids key `ready`.
    shaper: RowShaper,
    pieces: Vec<ClusterGlyph>,
    cluster_ids: HashMap<Vec<u32>, u32>,
    cluster_key: Vec<u32>,
    /// Clusters no face covers, to the first-scalar key that stands in for each.
    stand_ins: HashMap<AKey, AKey>,
    metrics: CellMetrics,
    px: f32,
    params: RasterParams,
    builtin: bool,
    uploads: Vec<Upload>,
    /// An atlas ran out of room: everything was cleared, rows must be rebuilt.
    pub(crate) flushed: bool,
    /// Set for the last rebuild pass: a full atlas draws the glyph blank instead of clearing
    /// again, so the pass cannot invalidate rows it already built.
    pub(crate) degraded: bool,
    budget: MissBudget,
}

impl std::fmt::Debug for Glyphs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Glyphs")
            .field("cached", &self.ready.len())
            .finish_non_exhaustive()
    }
}

pub(crate) const PAGE: u32 = 1024;
pub(crate) const MASK_PAGES: usize = 4;
pub(crate) const COLOR_PAGES: usize = 2;

impl Glyphs {
    pub(crate) fn new(fonts: FontSystem, metrics: CellMetrics, px: f32) -> Glyphs {
        let (hinting, thicken, builtin) = {
            let c = fonts.config();
            (c.hinting, c.thicken, c.builtin_glyphs)
        };
        Glyphs {
            fonts,
            rast: Rasterizer::new(),
            cache: GlyphCache::new(),
            sprites: SpriteCache::new(),
            mask: Atlas::new(PAGE, MASK_PAGES),
            color: Atlas::new(PAGE, COLOR_PAGES),
            ready: HashMap::new(),
            front: HashMap::new(),
            shaper: RowShaper::new(),
            pieces: Vec::new(),
            cluster_ids: HashMap::new(),
            cluster_key: Vec::new(),
            stand_ins: HashMap::new(),
            metrics,
            px,
            params: RasterParams::grid(px, hinting, thicken),
            builtin,
            uploads: Vec::new(),
            flushed: false,
            degraded: false,
            budget: MissBudget::new(16, Duration::from_millis(1)),
        }
    }

    pub(crate) fn metrics(&self) -> CellMetrics {
        self.metrics
    }

    /// New pixel size (scale change): metrics from the font system, all caches dropped.
    /// Returns false when the font system gives no metrics.
    pub(crate) fn set_px(&mut self, px: f32) -> bool {
        let Some(m) = self.fonts.cell_metrics(px) else {
            return false;
        };
        let (hinting, thicken) = {
            let c = self.fonts.config();
            (c.hinting, c.thicken)
        };
        self.metrics = m;
        self.px = px;
        self.params = RasterParams::grid(px, hinting, thicken);
        self.reset();
        true
    }

    /// Drop atlas contents (device rebuild, scale change).
    pub(crate) fn reset(&mut self) {
        self.mask.clear();
        self.color.clear();
        self.ready.clear();
        self.front.clear();
        self.cluster_ids.clear();
        self.stand_ins.clear();
        self.uploads.clear();
        self.sprites = SpriteCache::new();
        self.flushed = true;
    }

    pub(crate) fn begin_frame(&mut self) {
        self.mask.begin_frame();
        self.color.begin_frame();
        self.budget.reset();
    }

    /// Send queued texels to the renderer's atlas textures.
    pub(crate) fn flush(&mut self, r: &Renderer) {
        for u in self.uploads.drain(..) {
            if u.color {
                r.upload_color(u.page, u.x, u.y, u.w, u.h, &u.data);
            } else {
                r.upload_mask(u.page, u.x, u.y, u.w, u.h, &u.data);
            }
        }
    }

    fn resident(&mut self, key: &AKey, color: bool) -> bool {
        if color {
            self.color.get(key).is_some()
        } else {
            self.mask.get(key).is_some()
        }
    }

    fn place(
        &mut self,
        key: AKey,
        w: u32,
        h: u32,
        color: bool,
    ) -> Result<apoth_render::atlas::Placement, AtlasError> {
        let atlas = if color {
            &mut self.color
        } else {
            &mut self.mask
        };
        // `oldest_in_flight` 0: no page is ever a victim; a full atlas reports `Full`.
        atlas.insert(key, w, h, 0)
    }

    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        key: AKey,
        w: u32,
        h: u32,
        data: Vec<u8>,
        color: bool,
        dx: i32,
        dy: i32,
        builtin: bool,
    ) -> GlyphLookup {
        if w == 0 || h == 0 {
            return GlyphLookup::Blank;
        }
        if let Some(r @ GlyphLookup::Ready(_)) = self.ready.get(&key).copied()
            && self.resident(&key, color)
        {
            return r;
        }
        match self.place(key, w, h, color) {
            Ok(p) => {
                self.uploads.push(Upload {
                    color,
                    page: p.page,
                    x: u32::from(p.x),
                    y: u32::from(p.y),
                    w,
                    h,
                    data,
                });
                let g = GlyphLookup::Ready(AtlasGlyph {
                    page: p.page,
                    x: p.x,
                    y: p.y,
                    w: p.w,
                    h: p.h,
                    dx: dx.clamp(-32768, 32767) as i16,
                    dy: dy.clamp(-32768, 32767) as i16,
                    color,
                    builtin,
                });
                self.ready.insert(key, g);
                g
            }
            Err(AtlasError::TooLarge) => GlyphLookup::Blank,
            Err(AtlasError::Full) if self.degraded => GlyphLookup::Blank,
            Err(AtlasError::Full) => {
                self.reset();
                GlyphLookup::Pending
            }
        }
    }

    fn sprite(&mut self, cp: u32, tofu: bool) -> GlyphLookup {
        let (cw, ch) = (self.metrics.width as u32, self.metrics.height as u32);
        let key = AKey {
            face: 0,
            glyph: cp,
            half: 0,
            kind: if tofu { KIND_TOFU } else { KIND_SPRITE },
        };
        let bm = if tofu {
            Some(self.sprites.tofu(cp, cw, ch))
        } else {
            self.sprites.get(cp, &SpriteParams::new(cw, ch))
        };
        match bm {
            Some(b) => self.put(key, b.width, b.height, b.data.clone(), false, 0, 0, true),
            None => GlyphLookup::Blank,
        }
    }

    fn outline(&mut self, bm: &GlyphBitmap, key: AKey) -> GlyphLookup {
        if bm.is_blank() {
            return GlyphLookup::Blank;
        }
        let dy = self.metrics.ascent_from_top() - bm.top;
        self.put(
            key,
            bm.width,
            bm.height,
            bm.data.clone(),
            false,
            bm.left,
            dy,
            false,
        )
    }

    fn resolve_new(&mut self, req: &GlyphRequest<'_>) -> (AKey, GlyphLookup) {
        let cp = req.cp;
        let mut text = String::new();
        if req.cluster.is_empty() {
            text.extend(char::from_u32(cp));
        } else {
            text.extend(req.cluster.iter().filter_map(|c| char::from_u32(*c)));
        }
        let blank = AKey {
            face: 0,
            glyph: cp,
            half: 0,
            kind: KIND_TOFU,
        };
        if text.is_empty()
            || cp == 0
            || cp == 0x20
            || char::from_u32(cp).is_some_and(char::is_control)
        {
            return (blank, GlyphLookup::Blank);
        }
        if self.builtin && req.cluster.len() <= 1 && is_sprite(cp) {
            let key = AKey {
                face: 0,
                glyph: cp,
                half: 0,
                kind: KIND_SPRITE,
            };
            return (key, self.sprite(cp, false));
        }
        let style = Style::from_flags(req.bold, req.italic);
        let resolved = self.fonts.resolve(style, &text);
        let Some(inst) = resolved.face else {
            return (blank, self.sprite(cp, true));
        };
        let Some(gid) = inst.face().glyph_for(cp) else {
            return (blank, self.sprite(cp, true));
        };
        let half = match req.half {
            Half::Whole => 0u8,
            Half::Left => 1,
            Half::Right => 2,
        };
        let cw = self.metrics.width;
        if inst.face().color().drawable() {
            let key = AKey {
                face: inst.key(),
                glyph: gid,
                half,
                kind: KIND_COLOR,
            };
            if req.half == Half::Right {
                return (key, GlyphLookup::Blank);
            }
            let Some(bm) = self
                .cache
                .color(&mut self.rast, &inst, gid, self.px, [255; 4])
            else {
                return (key, GlyphLookup::Blank);
            };
            let dy = self.metrics.ascent_from_top() - bm.top;
            let r = self.put(
                key,
                bm.width,
                bm.height,
                bm.data.clone(),
                true,
                bm.left,
                dy,
                false,
            );
            return (key, r);
        }
        let key = AKey {
            face: inst.key(),
            glyph: gid,
            half,
            kind: KIND_OUTLINE,
        };
        let Some(bm) = self.cache.gray(&mut self.rast, &inst, gid, &self.params) else {
            return (key, GlyphLookup::Blank);
        };
        let r = match req.half {
            Half::Whole => self.outline(&bm, key),
            Half::Left => self.outline(&bm.slice(0, cw), key),
            Half::Right => self.outline(&bm.slice(cw, 2 * cw), key),
        };
        (key, r)
    }

    /// A cluster of two or more scalars (UNICODE-03): cached by its scalars, shaped as a whole
    /// (T-06 §5) and drawn as one image clipped to the cell width the grid assigned. A cluster
    /// no single face covers, or that shapes to notdef, falls back to the first scalar's tofu.
    fn lookup_cluster(&mut self, req: &GlyphRequest<'_>) -> GlyphLookup {
        let half = match req.half {
            Half::Whole => 0u8,
            Half::Left => 1,
            Half::Right => 2,
        };
        let flags = u32::from(req.bold) | (u32::from(req.italic) << 1) | (u32::from(half) << 2);
        self.cluster_key.clear();
        self.cluster_key.push(flags);
        self.cluster_key.extend_from_slice(req.cluster);
        let known = self.cluster_ids.get(self.cluster_key.as_slice()).copied();
        let id = match known {
            Some(id) => id,
            None => {
                let id = self.cluster_ids.len();
                if id >= MAX_CLUSTERS {
                    return self.resolve_new(req).1;
                }
                let id = id as u32;
                self.cluster_ids.insert(self.cluster_key.clone(), id);
                id
            }
        };
        let key = AKey {
            face: 0,
            glyph: id,
            half,
            kind: KIND_CLUSTER,
        };
        let shown = self.stand_ins.get(&key).copied().unwrap_or(key);
        if let Some(r @ GlyphLookup::Ready(g)) = self.ready.get(&shown).copied()
            && self.resident(&shown, g.color)
        {
            return r;
        }
        if !self.budget.allow(req.echo) {
            return GlyphLookup::Pending;
        }
        let t = Instant::now();
        let r = self.resolve_cluster(req, key);
        if matches!(r, GlyphLookup::Ready(_)) {
            self.budget.record(t.elapsed());
        }
        r
    }

    fn stand_in(&mut self, req: &GlyphRequest<'_>, key: AKey) -> GlyphLookup {
        let (first, r) = self.resolve_new(req);
        self.stand_ins.insert(key, first);
        r
    }

    fn resolve_cluster(&mut self, req: &GlyphRequest<'_>, key: AKey) -> GlyphLookup {
        let cp = req.cp;
        if cp == 0 || cp == 0x20 || char::from_u32(cp).is_some_and(char::is_control) {
            return self.stand_in(req, key);
        }
        let mut text = String::new();
        text.extend(req.cluster.iter().filter_map(|c| char::from_u32(*c)));
        let style = Style::from_flags(req.bold, req.italic);
        if self.fonts.resolve(style, &text).partial {
            return self.stand_in(req, key);
        }
        let Some(inst) =
            self.shaper
                .shape_cluster(&mut self.fonts, self.px, &text, style, &mut self.pieces)
        else {
            return self.stand_in(req, key);
        };
        if self.pieces.iter().any(|p| p.glyph_id == 0) {
            return self.stand_in(req, key);
        }
        if self.pieces.is_empty() {
            return GlyphLookup::Blank;
        }
        let cw = self.metrics.width;
        let ascent = self.metrics.ascent_from_top();
        let span = if req.half == Half::Whole { cw } else { 2 * cw };
        if inst.face().color().drawable() {
            if req.half == Half::Right {
                return GlyphLookup::Blank;
            }
            let mut colors: Vec<(Arc<ColorBitmap>, ClusterGlyph)> = Vec::new();
            for p in &self.pieces {
                if let Some(bm) =
                    self.cache
                        .color(&mut self.rast, &inst, p.glyph_id, self.px, [255; 4])
                {
                    colors.push((bm, *p));
                }
            }
            let parts: Vec<Part<'_>> = colors
                .iter()
                .map(|(bm, p)| Part {
                    x: bm.left + p.x,
                    y: ascent - (bm.top + p.y),
                    w: bm.width,
                    h: bm.height,
                    data: &bm.data,
                })
                .collect();
            let Some(c) = compose(&parts, span, 4) else {
                return GlyphLookup::Blank;
            };
            return self.put(key, c.w, c.h, c.data, true, c.x, c.y, false);
        }
        let mut masks: Vec<(Arc<GlyphBitmap>, ClusterGlyph)> = Vec::new();
        for p in &self.pieces {
            if let Some(bm) = self
                .cache
                .gray(&mut self.rast, &inst, p.glyph_id, &self.params)
            {
                masks.push((bm, *p));
            }
        }
        let parts: Vec<Part<'_>> = masks
            .iter()
            .map(|(bm, p)| Part {
                x: bm.left + p.x,
                y: ascent - (bm.top + p.y),
                w: bm.width,
                h: bm.height,
                data: &bm.data,
            })
            .collect();
        let Some(c) = compose(&parts, span, 1) else {
            return GlyphLookup::Blank;
        };
        let whole = GlyphBitmap {
            left: c.x,
            top: ascent - c.y,
            width: c.w,
            height: c.h,
            data: c.data,
        };
        match req.half {
            Half::Whole => self.outline(&whole, key),
            Half::Left => self.outline(&whole.slice(0, cw), key),
            Half::Right => self.outline(&whole.slice(cw, 2 * cw), key),
        }
    }
}

impl GlyphProvider for Glyphs {
    fn lookup(&mut self, req: &GlyphRequest<'_>) -> GlyphLookup {
        if req.cluster.len() > 1 {
            return self.lookup_cluster(req);
        }
        let half = match req.half {
            Half::Whole => 0u64,
            Half::Left => 1,
            Half::Right => 2,
        };
        let fkey = u64::from(req.cp)
            | (u64::from(req.bold) << 32)
            | (u64::from(req.italic) << 33)
            | (half << 34);
        let front = req.cluster.is_empty();
        if front && let Some((key, r)) = self.front.get(&fkey).copied() {
            match r {
                GlyphLookup::Ready(g) if self.resident(&key, g.color) => return r,
                GlyphLookup::Ready(_) => {
                    self.front.remove(&fkey);
                }
                _ => return r,
            }
        }
        if !self.budget.allow(req.echo) {
            return GlyphLookup::Pending;
        }
        let t = Instant::now();
        let (key, r) = self.resolve_new(req);
        if matches!(r, GlyphLookup::Ready(_)) {
            self.budget.record(t.elapsed());
        }
        if front && r != GlyphLookup::Pending {
            self.front.insert(fkey, (key, r));
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use apoth_font::config::FontConfig;
    use apoth_font::discovery::FontIndex;
    use apoth_font::system::EmbeddedFont;
    use std::sync::Arc;

    fn glyphs() -> Glyphs {
        let embedded = EmbeddedFont {
            name: "FiraMono-Medium.ttf".into(),
            data: Arc::from(
                &include_bytes!("../../apoth-font/tests/fixtures/FiraMono-Medium.ttf")[..],
            ),
        };
        let mut fs = FontSystem::new(FontIndex::default(), vec![embedded], FontConfig::default());
        let px = fs.config().pixel_size(1.0);
        let m = fs.cell_metrics(px).expect("metrics");
        Glyphs::new(fs, m, px)
    }

    fn req(cp: u32, echo: bool) -> GlyphRequest<'static> {
        GlyphRequest {
            cp,
            cluster: &[],
            bold: false,
            italic: false,
            half: Half::Whole,
            echo,
        }
    }

    #[test]
    fn misses_beyond_the_budget_are_pending_and_resolve_next_frame() {
        let mut g = glyphs();
        g.begin_frame();
        let mut pending = 0;
        for cp in 0x41..0x41 + 40u32 {
            if g.lookup(&req(cp, false)) == GlyphLookup::Pending {
                pending += 1;
            }
        }
        assert!(pending > 0, "40 distinct glyphs exceed 16 per frame");
        // Echo rows are exempt.
        assert!(matches!(g.lookup(&req(0x7a, true)), GlyphLookup::Ready(_)));
        g.begin_frame();
        let again = (0x41..0x41 + 40u32)
            .filter(|cp| g.lookup(&req(*cp, false)) == GlyphLookup::Pending)
            .count();
        assert!(again < pending, "the next frame makes progress");
    }

    /// The shipped faces (JetBrains Mono first): no host font and no test fixture.
    fn shipped_glyphs() -> Glyphs {
        let mut fs = FontSystem::new(
            FontIndex::default(),
            apoth_font::embedded::embedded_fonts(),
            FontConfig::default(),
        );
        let px = fs.config().pixel_size(1.0);
        let m = fs.cell_metrics(px).expect("metrics");
        Glyphs::new(fs, m, px)
    }

    fn cluster(cluster: &'static [u32], half: Half) -> GlyphRequest<'static> {
        GlyphRequest {
            cp: cluster[0],
            cluster,
            bold: false,
            italic: false,
            half,
            echo: true,
        }
    }

    /// Coverage (or alpha-weighted) total of the last uploaded glyph.
    fn last_ink(g: &Glyphs) -> u64 {
        g.uploads
            .last()
            .map_or(0, |u| u.data.iter().map(|&b| u64::from(b)).sum())
    }

    fn ready_height(l: GlyphLookup) -> u16 {
        match l {
            GlyphLookup::Ready(a) => a.h,
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    #[test]
    fn combining_mark_is_composed_onto_its_base() {
        const E_ACUTE: &[u32] = &[0x65, 0x301];
        let mut g = shipped_glyphs();
        g.begin_frame();
        let base = g.lookup(&cluster(&[0x65], Half::Whole));
        let base_ink = last_ink(&g);
        let composed = g.lookup(&cluster(E_ACUTE, Half::Whole));
        let composed_ink = last_ink(&g);
        assert!(
            composed_ink > base_ink,
            "the mark adds ink: {composed_ink} vs {base_ink}"
        );
        assert!(
            ready_height(composed) > ready_height(base),
            "the accent rises above the x-height of the base"
        );
    }

    #[test]
    fn uncovered_sequences_fall_back_to_one_tofu_cell() {
        // No shipped face covers these, so each draws the single-cell tofu of its first
        // scalar (FONTS-12), never a run of per-scalar glyphs.
        const FLAG_US: &[u32] = &[0x1F1FA, 0x1F1F8];
        const THUMBS_MEDIUM: &[u32] = &[0x1F44D, 0x1F3FD];
        const FAMILY: &[u32] = &[0x1F468, 0x200D, 0x1F469, 0x200D, 0x1F467];
        const KEYCAP_ONE: &[u32] = &[0x31, 0xFE0F, 0x20E3];
        let mut g = shipped_glyphs();
        g.begin_frame();
        for seq in [FLAG_US, THUMBS_MEDIUM, FAMILY, KEYCAP_ONE] {
            let r = g.lookup(&cluster(seq, Half::Whole));
            assert!(matches!(r, GlyphLookup::Ready(_)), "{seq:x?}: {r:?}");
        }
        // A wide cluster is sliced per cell from the same composed image.
        let left = g.lookup(&cluster(FLAG_US, Half::Left));
        let right = g.lookup(&cluster(FLAG_US, Half::Right));
        assert!(!matches!(left, GlyphLookup::Pending));
        assert!(!matches!(right, GlyphLookup::Pending));
    }

    #[test]
    fn full_atlas_clears_once_and_degraded_draws_blank() {
        let mut g = glyphs();
        let key = |n: u32| AKey {
            face: 1,
            glyph: n,
            half: 0,
            kind: KIND_OUTLINE,
        };
        // 1024x1024 pages, 4 of them: big bitmaps fill it with no eviction.
        let big = 500;
        let mut n = 0;
        while !g.flushed {
            let r = g.put(
                key(n),
                big,
                big,
                vec![0; (big * big) as usize],
                false,
                0,
                0,
                false,
            );
            assert!(n < 64, "atlas must fill");
            if r == GlyphLookup::Pending {
                break;
            }
            n += 1;
        }
        assert!(g.flushed, "a full atlas clears everything and says so");
        assert!(g.ready.is_empty());
        g.flushed = false;
        g.degraded = true;
        let mut blank = false;
        for i in 100..140 {
            if g.put(
                key(i),
                big,
                big,
                vec![0; (big * big) as usize],
                false,
                0,
                0,
                false,
            ) == GlyphLookup::Blank
            {
                blank = true;
                break;
            }
        }
        assert!(blank, "degraded: full means blank");
        assert!(!g.flushed, "degraded never clears again");
    }
}
