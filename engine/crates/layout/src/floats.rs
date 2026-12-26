//! Float placement inside one block formatting context. Rects are margin boxes in BFC coordinates.
use anvil_types::Rect;

#[derive(Debug, Default)]
pub(crate) struct FloatCtx { pub left: Vec<Rect>, pub right: Vec<Rect>, /** no float may sit above an earlier one */ floor: f32 }

fn overlaps(r: &Rect, y: f32, h: f32) -> bool { r.y < y + h.max(0.01) && r.y + r.h > y && r.h > 0.0 }

impl FloatCtx {
    pub fn is_empty(&self) -> bool { self.left.is_empty() && self.right.is_empty() }
    /// Free horizontal span [x0, x1] for a band starting at y with height h.
    pub fn band(&self, y: f32, h: f32, x0: f32, x1: f32) -> (f32, f32) {
        let l = self.left.iter().filter(|r| overlaps(r, y, h)).map(|r| r.x + r.w).fold(x0, f32::max);
        let r = self.right.iter().filter(|r| overlaps(r, y, h)).map(|r| r.x).fold(x1, f32::min);
        (l, r.max(l))
    }
    /// The next y below `y` where the band could change.
    fn next_edge(&self, y: f32, h: f32) -> Option<f32> {
        self.left.iter().chain(&self.right).filter(|r| overlaps(r, y, h)).map(|r| r.y + r.h).filter(|b| *b > y).fold(None, |a: Option<f32>, b| Some(a.map_or(b, |a| a.min(b))))
    }
    /// Finds room for a w x h float at or below y_min and records it. Returns its margin-box origin.
    pub fn place(&mut self, w: f32, h: f32, y_min: f32, x0: f32, x1: f32, left: bool) -> (f32, f32) {
        let mut y = y_min.max(self.floor);
        for _ in 0..10_000 {
            let (l, r) = self.band(y, h, x0, x1);
            let clear = l <= x0 && r >= x1;
            if r - l >= w - 0.01 || clear {
                let x = if left { l } else { r - w };
                let rect = Rect::new(x, y, w, h);
                if left { self.left.push(rect) } else { self.right.push(rect) }
                self.floor = y;
                return (x, y);
            }
            match self.next_edge(y, h) { Some(n) => y = n, None => break }
        }
        let x = if left { x0 } else { x1 - w };
        if left { self.left.push(Rect::new(x, y, w, h)) } else { self.right.push(Rect::new(x, y, w, h)) }
        (x, y)
    }
    pub fn clear_y(&self, left: bool, right: bool) -> f32 {
        let a = if left { self.left.iter().map(|r| r.y + r.h).fold(f32::NEG_INFINITY, f32::max) } else { f32::NEG_INFINITY };
        let b = if right { self.right.iter().map(|r| r.y + r.h).fold(f32::NEG_INFINITY, f32::max) } else { f32::NEG_INFINITY };
        a.max(b)
    }
    pub fn bottom(&self) -> f32 { self.clear_y(true, true) }
}
