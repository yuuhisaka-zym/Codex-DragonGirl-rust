//! Match the controls around the Codex model selector without OCR. Port of
//! Codex-DragonGirl v1.10.7's composer-anchor.js, using physical pixel units.
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const SCALES: [f64; 20] = [
    1., 0.9, 1.1, 0.8, 1.25, 0.7, 1.4, 1.6, 1.8, 2., 2.25, 2.5, 0.85, 0.75, 0.65, 0.6, 0.95, 1.15,
    2.8, 3.,
];
const MIC: [&[u8; 17]; 19] = [
    b"                 ",
    b"                 ",
    b"                 ",
    b"      *##:       ",
    b"     :*.:**      ",
    b"     #.  .#.     ",
    b"    .#    #.     ",
    b"    .#    #.     ",
    b"    .#    #.     ",
    b"    .#.   #.     ",
    b"     #:  :# .    ",
    b"  .#..####. #:   ",
    b"   :*  :.  *:    ",
    b"    *#:..***     ",
    b"     ::##*.      ",
    b"       ::        ",
    b"       ::        ",
    b"                 ",
    b"                 ",
];

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct Anchor {
    pub left: i32,
    pub right: i32,
    pub y: i32,
    pub scale: f64,
    pub dark: bool,
}

#[derive(Clone, Copy)]
struct Mic {
    x: i32,
    y: i32,
    scale: f64,
    score: f64,
    bg: i32,
}

#[derive(Clone, Copy)]
struct Hit {
    mic: Mic,
    anchor: Anchor,
}

impl Mic {
    fn same(self, other: Self) -> bool {
        (self.x - other.x).abs() as f64 <= 5. * self.scale
            && (self.y - other.y).abs() as f64 <= 5. * self.scale
            && (self.scale - other.scale).abs() <= 0.12
    }
}

// Match Math.round at negative half-pixels as well as positive ones.
fn px(value: f64) -> i32 {
    (value + 0.5).floor() as i32
}

// Calculate offsets once per scale. The two narrow stroke checks skip blank
// areas before doing the full normalised correlation, including in dark mode.
struct Template {
    offsets: [(i32, i32); 17 * 19],
    sum: i32,
    energy: i32,
    scale: f64,
    stroke: [i32; 6],
}

impl Template {
    fn new(width: i32, scale: f64) -> Self {
        let offset = |x: i32, y: i32| px(x as f64 * scale) + px(y as f64 * scale) * width;
        let mut sum = 0;
        let mut squares = 0;
        let offsets = std::array::from_fn(|i| {
            let (x, y) = (i % 17, i / 17);
            let mark = MIC[y][x];
            let weight = b" .:+*#@".iter().position(|m| *m == mark).unwrap() as i32;
            sum += weight;
            squares += weight * weight;
            (offset(x as i32 - 8, y as i32 - 9), weight)
        });
        let energy = offsets.len() as i32 * squares - sum * sum;
        let stroke = [
            offset(8, -7),
            offset(0, -6),
            offset(0, -7),
            offset(0, 4),
            offset(0, 5),
            offset(0, -1),
        ];
        Self {
            offsets,
            sum,
            energy,
            scale,
            stroke,
        }
    }

    // Caller clips centres to leave >= 10 scaled pixels on all four sides.
    #[inline]
    fn at(&self, image: &Image, x: i32, y: i32) -> Option<Mic> {
        let pos = y * image.w + x;
        let read = |offset: i32| image.pixels[(pos + offset) as usize] as i32;
        let [corner, top, cap, base, bottom, center] = self.stroke;
        let bg = read(corner);
        let contrast = |offset| (read(offset) - bg).abs();
        if contrast(top).max(contrast(cap)) < 34
            || contrast(base).max(contrast(bottom)) < 24
            || contrast(center) > 42
        {
            return None;
        }
        let (mut sum, mut squares, mut cross) = (0, 0, 0);
        for &(offset, weight) in &self.offsets {
            let v = read(offset);
            sum += v;
            squares += v * v;
            cross += v * weight;
        }
        let n = self.offsets.len() as f64;
        let energy = n * squares as f64 - (sum as f64).powi(2);
        let score = (n * cross as f64 - sum as f64 * self.sum as f64).abs()
            / (energy * self.energy as f64).sqrt();
        let scale = self.scale;
        let minimum = if scale < 0.8 { 0.59 } else { 0.64 };
        (score >= minimum).then_some(Mic {
            x,
            y,
            scale,
            score,
            bg,
        })
    }
}

struct Image<'a> {
    pixels: &'a [u8],
    w: i32,
    h: i32,
}

impl Image<'_> {
    fn diff(&self, x: i32, y: i32, bg: i32) -> i32 {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            (self.pixels[(y * self.w + x) as usize] as i32 - bg).abs()
        } else {
            1000
        }
    }

    fn ink(&self, x1: f64, x2: f64, y: i32, half: f64, bg: i32, threshold: i32) -> i32 {
        let mut count = 0;
        let span = half.floor() as i32;
        for row in (y - span).max(0)..=(y + span).min(self.h - 1) {
            for col in (x1.ceil() as i32).max(0)..=(x2.floor() as i32).min(self.w - 1) {
                count += i32::from(self.diff(col, row, bg) > threshold);
            }
        }
        count
    }

    fn has_button(&self, m: Mic) -> bool {
        let s = m.scale;
        let directions: [_; 12] = directions(s);
        for x in m.x + px(25. * s)..=m.x + (48. * s) as i32 {
            for y in m.y + px(-2. * s)..=m.y + (2. * s) as i32 {
                let (mut inside, mut outside) = (0, 0);
                for (dx, dy) in directions {
                    inside += i32::from(self.diff(x + px(dx * 9.), y + px(dy * 9.), m.bg) > 12);
                    outside += i32::from(self.diff(x + px(dx * 17.), y + px(dy * 17.), m.bg) > 20);
                }
                if inside >= 9 && outside <= 4 {
                    return true;
                }
            }
        }
        false
    }

    // A distant ring in an unrelated toolbar must not match across a gap.
    fn model_center(&self, x: i32, y: i32, m: Mic) -> Option<i32> {
        let s = m.scale;
        let left = x + (15. * s).ceil() as i32;
        let right = m.x - (9. * s).ceil() as i32;
        let mut prev = x;
        let mut columns = 0;
        for col in left..=right {
            if self.ink(col as f64, col as f64, y, 7. * s, m.bg, 35) < px(s / 2.).max(1) {
                continue;
            }
            let limit = if columns == 0 { 39. } else { 42. };
            if (col - prev) as f64 > limit * s {
                return None;
            }
            prev = col;
            columns += 1;
        }
        if (m.x - prev) as f64 > 52. * s || (columns as f64) < 7. * s {
            return None;
        }
        let span = (10. * s).ceil() as i32;
        let minimum = px((right - left) as f64 * 0.018).clamp(2, 8);
        let mut top = None;
        let mut bottom = y;
        for row in y - span..=y + span {
            if self.ink(left as f64, right as f64, row, 0., m.bg, 35) >= minimum {
                top.get_or_insert(row);
                bottom = row;
            }
        }
        if let Some(top) = top {
            if (4. * s..=18. * s).contains(&((bottom - top + 1) as f64)) {
                return Some((top + bottom + 2) / 2);
            }
        }
        Some(y)
    }

    fn ring_score(&self, x: i32, y: i32, m: Mic, angles: &[(f64, f64); 16]) -> Option<i32> {
        if self.diff(x, y, m.bg) > 15 {
            return None;
        }
        let (mut hits, mut outside, mut contrast) = (0, 0, 0);
        for (i, &(dx, dy)) in angles.iter().enumerate() {
            let at = |r: f64| self.diff(x + px(dx * r), y + px(dy * r), m.bg);
            if at(2.1) > 20 {
                return None;
            }
            let strength = at(4.6).max(at(5.4)).max(at(6.1));
            hits += i32::from(strength >= 6);
            contrast += strength.min(35);
            outside += i32::from(at(8.) > 17);
            if outside > 3 || i as i32 + 1 - hits > 4 {
                return None;
            }
        }
        let s = m.scale;
        let allowance = px(s * s * 2.).max(1);
        let x = x as f64;
        if contrast < 120
            || self.ink(x - 11. * s, x - 8. * s, y, 5. * s, m.bg, 20) > allowance
            || self.ink(x + 8. * s, x + 13. * s, y, 5. * s, m.bg, 20) > allowance
        {
            return None;
        }
        Some(contrast + hits * 8 - outside * 12)
    }

    // Some builds hide the context ring entirely. In that layout require all
    // three remaining cues: a sharp mic, a separate round action button and a
    // continuous single line of text with whitespace above, below and left.
    fn bare_model(&self, m: Mic) -> Option<(i32, i32, i32)> {
        if m.score < 0.75 || !self.has_button(m) {
            return None;
        }
        let s = m.scale;
        let mut near = None;
        let mut far = 0;
        let mut columns = 0;
        let mut margin_ink = 0;
        for dx in px(10. * s)..=px(420. * s).min(m.x) {
            let col = (m.x - dx) as f64;
            if self.ink(col, col, m.y, 7. * s, m.bg, 25) == 0 {
                if dx - far > px(52. * s) {
                    break;
                }
                continue;
            }
            if dx - far > px(20. * s) && near.is_some() {
                break;
            }
            near.get_or_insert(dx);
            far = dx;
            columns += 1;
            for row in [m.y - px(11. * s), m.y + px(11. * s)] {
                margin_ink += self.ink(col, col, row, s, m.bg, 25);
            }
        }
        let near = near?;
        if !(px(22. * s)..=px(50. * s)).contains(&near)
            || !(px(50. * s)..=px(340. * s)).contains(&(far - near))
            || columns < px(28. * s)
            || margin_ink > px(4. * s * s)
        {
            return None;
        }
        let start = m.x - far;
        if start < px(95. * s)
            || self.ink(
                (start - px(90. * s)) as f64,
                (start - px(3. * s)) as f64,
                m.y,
                7. * s,
                m.bg,
                18,
            ) > px(s * s)
        {
            return None;
        }
        let x = start - (15. * s).ceil() as i32;
        self.model_center(x, m.y, m).map(|center| (x, m.y, center))
    }

    fn validate(&self, m: Mic, prior: Option<Hit>) -> Option<Hit> {
        let s = m.scale;
        let previous = prior.filter(|hit| m.same(hit.mic));
        if (previous.is_none() || m.score < 0.82) && !self.has_button(m) {
            return None;
        }
        let angles = directions(s);
        let start = (m.x as f64 - 520. * s).max(9. * s).ceil() as i32;
        let mut best = None;
        let mut score = 0;
        for x in (start..=m.x + px(-36. * s)).rev() {
            for row in m.y + px(-2. * s)..=m.y + (2. * s) as i32 {
                let Some(mut rank) = self.ring_score(x, row, m, &angles) else {
                    continue;
                };
                if previous.is_some_and(|hit| {
                    ((x - hit.anchor.right) as f64 - 11. * hit.anchor.scale).abs() <= 6. * s
                }) {
                    rank += 1000;
                }
                if rank > score {
                    if let Some(center) = self.model_center(x, row, m) {
                        score = rank;
                        best = Some((x, row, center));
                    }
                }
            }
        }
        let (x, row, y) = best.or_else(|| self.bare_model(m))?;
        let right = x - (11. * s).ceil() as i32;
        if right <= 1 {
            return None;
        }
        let mut left = (right - (440. * s).ceil() as i32).max(0);
        for col in (left + 1..=right - 2).rev() {
            if self.ink(col as f64, col as f64, row, 7. * s, m.bg, 22) >= px(s).max(1) {
                left = (col + (9. * s).ceil() as i32).min(right - 1);
                break;
            }
        }
        Some(Hit {
            mic: m,
            anchor: Anchor {
                left,
                right,
                y,
                scale: s,
                dark: m.bg < 128,
            },
        })
    }

    fn search(&self, s: f64, near: Option<Mic>, prior: Option<Hit>) -> Option<Hit> {
        let t = Template::new(self.w, s);
        let margin = (10. * s).ceil() as i32;
        let (x1, x2, y1, y2) = if let Some(m) = near {
            (m.x - 4, m.x + 4, m.y - 4, m.y + 4)
        } else {
            (
                self.w * 24 / 100,
                self.w - margin,
                self.h - (105. * s).ceil() as i32,
                self.h - (11. * s).ceil() as i32,
            )
        };
        let mut candidates = Vec::<Mic>::new();
        for y in y1.max(margin)..=y2.min(self.h - margin) {
            for x in x1.max(margin)..=x2.min(self.w - margin) {
                let Some(m) = t.at(self, x, y) else { continue };
                if let Some(i) = candidates
                    .iter()
                    .position(|c| (c.x - x).abs() <= 4 && (c.y - y).abs() <= 4)
                {
                    if candidates[i].score >= m.score {
                        continue;
                    }
                    candidates.remove(i);
                }
                let i = candidates.partition_point(|c| c.score >= m.score);
                candidates.insert(i, m);
                candidates.truncate(6);
            }
        }
        candidates.into_iter().find_map(|m| self.validate(m, prior))
    }

    fn detect(&self, prior: Option<Hit>) -> Option<Hit> {
        if let Some(old) = prior {
            if let Some(hit) = self.search(old.mic.scale, Some(old.mic), prior) {
                return Some(hit);
            }
        }
        let mut best: Option<Hit> = None;
        for scale in SCALES {
            if let Some(hit) = self.search(scale, None, prior) {
                if best.is_none_or(|old| old.mic.score < hit.mic.score) {
                    best = Some(hit);
                }
                if hit.mic.score >= 0.94 {
                    break;
                }
            }
        }
        best
    }
}

fn directions<const N: usize>(scale: f64) -> [(f64, f64); N] {
    std::array::from_fn(|i| {
        let (sin, cos) = (i as f64 * std::f64::consts::TAU / N as f64).sin_cos();
        (cos * scale, sin * scale)
    })
}

#[derive(Default)]
pub(super) struct Detector {
    last: Option<(Hit, Instant)>,
    pending: Option<(Hit, Instant)>,
    missed: Option<u64>,
}

impl Detector {
    pub fn find(&mut self, pixels: &[u8], width: i32, height: i32) -> Option<Anchor> {
        use std::hash::{DefaultHasher, Hasher};
        if width < 240 || !pixels.len().is_multiple_of(width as usize) {
            return None;
        }
        let h = (pixels.len() / width as usize) as i32;
        if !(40..=height).contains(&h) {
            return None;
        }
        // When Codex has no composer, don't rescan twenty scales for each
        // identical frame. A digest is sufficient, with no extra image copy.
        let mut hasher = DefaultHasher::new();
        hasher.write(pixels);
        let fingerprint = hasher.finish();
        let image = Image {
            pixels,
            w: width,
            h,
        };
        let hit = if self.missed == Some(fingerprint) {
            None
        } else {
            image.detect(self.last.map(|(old, _)| old))
        };
        self.missed = if hit.is_none() {
            Some(fingerprint)
        } else {
            None
        };
        let mut anchor = self.smooth(hit, Instant::now())?;
        anchor.y += height - h;
        Some(anchor)
    }

    // Hold briefly through transient occlusion. A toolbar jumping across the
    // window needs two consistent observations before we move the counter.
    fn smooth(&mut self, hit: Option<Hit>, now: Instant) -> Option<Anchor> {
        let Some(mut current) = hit else {
            self.pending = None;
            if self
                .last
                .is_some_and(|(_, when)| now.duration_since(when) > super::GRACE)
            {
                self.last = None;
            }
            return self.last.map(|(old, _)| old.anchor);
        };
        if let Some((old, _)) = self.last {
            let a = &mut current.anchor;
            let delta = |b: Anchor| (b.right - a.right).abs().max((b.y - a.y).abs()) as f64;
            if delta(old.anchor) > 20. * a.scale
                && !self.pending.is_some_and(|(p, t)| {
                    now.duration_since(t) <= Duration::from_secs(5)
                        && delta(p.anchor) <= 5. * a.scale
                })
            {
                self.pending = Some((current, now));
                return None;
            }
            if delta(old.anchor) <= 2.5 * a.scale && old.mic.same(current.mic) {
                a.right = old.anchor.right;
                a.y = old.anchor.y;
                a.scale = old.anchor.scale;
                if (a.left - old.anchor.left).abs() as f64 <= 3. * a.scale {
                    a.left = old.anchor.left;
                }
            }
        }
        self.pending = None;
        self.last = Some((current, now));
        Some(current.anchor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Antialiased controls with no real conversation pixels or host dependency.
    fn toolbar(s: f64, dark: bool, model: f64, ring: bool, button: bool) -> (Vec<u8>, i32, i32) {
        let (w, h) = (px(1040. * s), px(125. * s));
        let (bg, fg) = if dark { (32, 230) } else { (255, 25) };
        let mut data = vec![bg; (w * h) as usize];
        let mut draw =
            |x: f64, y: f64, width: f64, height: f64, ink: u8, shape: &dyn Fn(f64, f64) -> bool| {
                for row in (y * s) as i32..((y + height) * s).ceil() as i32 {
                    for col in (x * s) as i32..((x + width) * s).ceil() as i32 {
                        let mut hits = 0.;
                        for a in [0.125, 0.375, 0.625, 0.875] {
                            for b in [0.125, 0.375, 0.625, 0.875] {
                                if shape((col as f64 + a) / s, (row as f64 + b) / s) {
                                    hits += 1.;
                                }
                            }
                        }
                        let pixel = &mut data[(row * w + col) as usize];
                        *pixel =
                            px(*pixel as f64 + (ink as f64 - *pixel as f64) * hits / 16.) as u8;
                    }
                }
            };
        draw(941., 78., 18., 18., fg, &|x, y| {
            let (dx, dy) = (x - 949.5, y - 87.);
            let near = dy - dy.clamp(-3.5, -0.5);
            (dx.hypot(near) - 2.8).abs() < 0.65
                || (dy >= 1.4 && ((dx / 5.5).hypot((dy - 1.4) / 4.2) - 1.).abs() < 0.13)
                || (dx.abs() < 0.55 && (5.0..=7.5).contains(&dy))
        });
        let center = 907. - model;
        if ring {
            draw(
                center - 7.,
                80.,
                14.,
                14.,
                if dark { bg + 30 } else { bg - 22 },
                &|x, y| ((x - center).hypot(y - 87.) - 5.5).abs() < 0.9,
            );
        }
        if button {
            draw(971., 72., 30., 30., if dark { 200 } else { 75 }, &|x, y| {
                (x - 986.).hypot(y - 87.) < 14.
            });
        }
        let mut start = center + 21.;
        while start < 932. {
            draw(start, 82., 4., 10., fg, &|x, y| {
                x < start + 1.2 || (y - 87.).abs() > 3.2
            });
            start += 7.;
        }
        (data, w, h)
    }

    #[test]
    fn tracks_model_at_different_scales_and_themes() {
        for (s, dark, model) in [
            (0.8, true, 90.),
            (1., false, 200.),
            (1.5, true, 120.),
            (2., false, 90.),
        ] {
            let (data, w, h) = toolbar(s, dark, model, true, true);
            let mut detector = Detector::default();
            let a = detector
                .find(&data, w, h + 400)
                .unwrap_or_else(|| panic!("scale {s}"));
            assert_eq!(a.dark, dark);
            assert!((a.scale - s).abs() <= 0.15 * s, "{a:?}");
            assert!(
                (a.right - px((896. - model) * s)).abs() <= px(6. * s),
                "{a:?}"
            );
            assert!((a.y - 400 - px(87. * s)).abs() <= px(3. * s), "{a:?}");
            assert_eq!(detector.find(&data, w, h + 400).unwrap().right, a.right);
        }
    }

    #[test]
    fn ringless_toolbar_requires_model_and_clear_margins() {
        let (mut data, w, h) = toolbar(1., true, 125., false, true);
        // This layout ends the model text about 32px before the microphone.
        for row in data.chunks_mut(w as usize) {
            row[916..940].fill(32);
        }
        let hit = Detector::default().find(&data, w, h).unwrap();
        assert!((770..=783).contains(&hit.right), "{hit:?}");
        for row in data.chunks_mut(w as usize) {
            row[765..770].fill(230);
        }
        assert!(Detector::default().find(&data, w, h).is_none());
    }

    #[test]
    fn no_guessing_at_blank_or_partial_toolbars() {
        let mut detector = Detector::default();
        assert!(detector.find(&[0; 240 * 64], 240, 500).is_none());
        for (ring, button) in [(true, false), (false, true)] {
            let (data, w, h) = toolbar(1., false, 90., ring, button);
            assert!(detector.find(&data, w, h).is_none());
        }
    }

    #[test]
    fn reject_one_frame_jump_and_retire_stale_position() {
        let mut detector = Detector::default();
        let (data, w, h) = toolbar(1., false, 90., true, true);
        let a = detector.find(&data, w, h).unwrap();
        let (moved, _, _) = toolbar(1., false, 220., true, true);
        assert!(detector.find(&moved, w, h).is_none());
        let b = detector.find(&moved, w, h).unwrap();
        assert!(b.right < a.right - 100);
        let now = Instant::now();
        assert_eq!(detector.smooth(None, now).unwrap().right, b.right);
        assert!(detector
            .smooth(None, now + Duration::from_secs(3))
            .is_none());
    }
}
