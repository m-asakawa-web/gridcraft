//! Callout shapes (吹き出し): DrawingML's preset callout geometries (`wedgeRectCallout`,
//! `wedgeRoundRectCallout`, `wedgeEllipseCallout`, and the line callouts `callout1..3`,
//! `borderCallout1..3`, `accentCallout1..3`, `accentBorderCallout1..3`) worked out from their
//! adjust values, as ECMA-376 Part 1 `presetShapeDefinitions.xml` defines them.
//!
//! Pure geometry in the shape's own box (`0..w`, `0..h`, y down); painters scale and place it.

use serde::{Deserialize, Serialize};

/// A callout's preset geometry name and its adjust values (`a:avLst/a:gd fmla="val N"`, in the
/// file's units: 1/100000 of the box), in order `adj1`, `adj2`, …; a value the file left out is
/// the preset's default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Callout {
    pub prst: String,
    pub adj: Vec<f64>,
}

/// The body a callout is drawn around.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CalloutBody {
    Rect,
    /// A rounded rectangle with this corner radius.
    RoundRect(f32),
    Ellipse,
}

/// A callout worked out for one box size.
#[derive(Clone, Debug, PartialEq)]
pub struct CalloutGeometry {
    pub body: CalloutBody,
    /// Whether the body has an outline (a `callout1` / `accentCallout1` has none).
    pub body_outline: bool,
    /// The wedge, for a wedge callout: two base points on the body's edge and the tip, in drawing
    /// order (base, tip, base).
    pub wedge: Option<[[f32; 2]; 3]>,
    /// The whole outline of a wedge callout, body and wedge as one closed path (for the stroke).
    pub outline: Vec<[f32; 2]>,
    /// The leader lines of a line callout (open polylines), and an accent bar.
    pub lines: Vec<Vec<[f32; 2]>>,
}

impl Callout {
    /// Whether `prst` names a callout preset this module draws.
    pub fn is_callout(prst: &str) -> bool {
        Self::defaults(prst).is_some()
    }

    /// The preset's default adjust values, or `None` for a preset that is not a callout.
    fn defaults(prst: &str) -> Option<&'static [f64]> {
        const WEDGE: &[f64] = &[-20833.0, 62500.0];
        const WEDGE_ROUND: &[f64] = &[-20833.0, 62500.0, 16667.0];
        const LINE1: &[f64] = &[18750.0, -8333.0, 112500.0, -38333.0];
        const LINE2: &[f64] = &[18750.0, -8333.0, 18750.0, -16667.0, 112500.0, -46667.0];
        const LINE3: &[f64] = &[18750.0, -8333.0, 18750.0, -16667.0, 100000.0, -16667.0, 112963.0, -8333.0];
        Some(match prst {
            "wedgeRectCallout" | "wedgeEllipseCallout" => WEDGE,
            "wedgeRoundRectCallout" => WEDGE_ROUND,
            "callout1" | "borderCallout1" | "accentCallout1" | "accentBorderCallout1" => LINE1,
            "callout2" | "borderCallout2" | "accentCallout2" | "accentBorderCallout2" => LINE2,
            "callout3" | "borderCallout3" | "accentCallout3" | "accentBorderCallout3" => LINE3,
            _ => return None,
        })
    }

    /// Adjust value `i` (0-based) as a fraction (the file's value / 100000), the preset's
    /// default when the file left it out. A non-finite value reads as the default too.
    fn adj(&self, i: usize) -> f32 {
        let def = Self::defaults(&self.prst).and_then(|d| d.get(i).copied()).unwrap_or(0.0);
        let v = self.adj.get(i).copied().filter(|v| v.is_finite()).unwrap_or(def);
        // A hostile value is kept within a hundred boxes of the shape.
        (v / 100000.0).clamp(-100.0, 100.0) as f32
    }

    /// The callout in a `w` × `h` box; `None` when `prst` is not a callout.
    pub fn geometry(&self, w: f32, h: f32) -> Option<CalloutGeometry> {
        Self::defaults(&self.prst)?;
        let (w, h) = (w.max(0.0), h.max(0.0));
        let p = self.prst.as_str();
        if p.starts_with("wedge") {
            return Some(self.wedge(w, h));
        }
        // Line callouts: the adjust values come in (y, x) pairs, fractions of h and w.
        let pairs = match p.chars().last() {
            Some('1') => 2,
            Some('2') => 3,
            _ => 4,
        };
        let pts: Vec<[f32; 2]> = (0..pairs).map(|k| [self.adj(2 * k + 1) * w, self.adj(2 * k) * h]).collect();
        let mut lines = vec![pts];
        if p.starts_with("accent") {
            // The accent bar: a vertical line where the leader starts.
            let x = self.adj(1) * w;
            lines.push(vec![[x, 0.0], [x, h]]);
        }
        let body_outline = p.starts_with("border") || p.starts_with("accentBorder");
        Some(CalloutGeometry { body: CalloutBody::Rect, body_outline, wedge: None, outline: rect_points(w, h), lines })
    }

    fn wedge(&self, w: f32, h: f32) -> CalloutGeometry {
        let (hc, vc) = (w / 2.0, h / 2.0);
        let dx_pos = w * self.adj(0);
        let dy_pos = h * self.adj(1);
        let tip = [hc + dx_pos, vc + dy_pos];
        if self.prst == "wedgeEllipseCallout" {
            return ellipse_wedge(w, h, dx_pos, dy_pos, tip);
        }
        let radius = if self.prst == "wedgeRoundRectCallout" { w.min(h) * self.adj(2).clamp(0.0, 0.5) } else { 0.0 };
        // presetShapeDefinitions: the wedge leaves the side the tip lies beyond (top or bottom when
        // |dyPos| > |dxPos·h/w|, else left or right), between 2/12 and 5/12 of that side, or
        // between 7/12 and 10/12 when the tip lies on the far half.
        let dq = if w > 0.0 { dx_pos * h / w } else { 0.0 };
        let vertical = dy_pos.abs() - dq.abs() > 0.0;
        let (xg1, xg2) = if dx_pos > 0.0 { (7.0, 10.0) } else { (2.0, 5.0) };
        let (yg1, yg2) = if dy_pos > 0.0 { (7.0, 10.0) } else { (2.0, 5.0) };
        let (x1, x2) = (w * xg1 / 12.0, w * xg2 / 12.0);
        let (y1, y2) = (h * yg1 / 12.0, h * yg2 / 12.0);
        let tip_inside = tip[0] >= 0.0 && tip[0] <= w && tip[1] >= 0.0 && tip[1] <= h;
        let body = if radius > 0.0 { CalloutBody::RoundRect(radius) } else { CalloutBody::Rect };
        let body_pts = |r: f32| -> Vec<[f32; 2]> { if r > 0.0 { round_rect_points(w, h, r) } else { rect_points(w, h) } };
        if tip_inside {
            return CalloutGeometry { body, body_outline: true, wedge: None, outline: body_pts(radius), lines: Vec::new() };
        }
        // The outline clockwise from the top-left corner, the wedge spliced into its side.
        let r = radius;
        let mut out: Vec<[f32; 2]> = Vec::new();
        let corner = |out: &mut Vec<[f32; 2]>, cx: f32, cy: f32, from_deg: f32| {
            if r > 0.0 {
                for i in 0..=8 {
                    let a = (from_deg + i as f32 * 90.0 / 8.0).to_radians();
                    out.push([cx + r * a.cos(), cy + r * a.sin()]);
                }
            }
        };
        let (wedge, base) = if vertical {
            if dy_pos < 0.0 { ([[x1, 0.0], tip, [x2, 0.0]], 0) } else { ([[x2, h], tip, [x1, h]], 2) }
        } else if dx_pos < 0.0 {
            ([[0.0, y2], tip, [0.0, y1]], 3)
        } else {
            ([[w, y1], tip, [w, y2]], 1)
        };
        // Top side.
        if r > 0.0 {
            corner(&mut out, r, r, 180.0);
        } else {
            out.push([0.0, 0.0]);
        }
        if base == 0 {
            out.extend(wedge);
        }
        if r > 0.0 {
            corner(&mut out, w - r, r, 270.0);
        } else {
            out.push([w, 0.0]);
        }
        if base == 1 {
            out.extend(wedge);
        }
        if r > 0.0 {
            corner(&mut out, w - r, h - r, 0.0);
        } else {
            out.push([w, h]);
        }
        if base == 2 {
            out.extend(wedge);
        }
        if r > 0.0 {
            corner(&mut out, r, h - r, 90.0);
        } else {
            out.push([0.0, h]);
        }
        if base == 3 {
            out.extend(wedge);
        }
        CalloutGeometry { body, body_outline: true, wedge: Some(wedge), outline: out, lines: Vec::new() }
    }
}

fn rect_points(w: f32, h: f32) -> Vec<[f32; 2]> {
    vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
}

fn round_rect_points(w: f32, h: f32, r: f32) -> Vec<[f32; 2]> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut out = Vec::with_capacity(36);
    for (cx, cy, from) in [(r, r, 180.0f32), (w - r, r, 270.0), (w - r, h - r, 0.0), (r, h - r, 90.0)] {
        for i in 0..=8 {
            let a = (from + i as f32 * 90.0 / 8.0).to_radians();
            out.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    out
}

/// `wedgeEllipseCallout`: the wedge's base sits on the ellipse 11° either side of the direction of
/// the tip (`stAng = pang + 660000`, `enAng = pang − 660000` in the preset).
fn ellipse_wedge(w: f32, h: f32, dx_pos: f32, dy_pos: f32, tip: [f32; 2]) -> CalloutGeometry {
    let (wd2, hd2) = (w / 2.0, h / 2.0);
    let on = |a: f32| [wd2 + wd2 * a.cos(), hd2 + hd2 * a.sin()];
    let inside = wd2 > 0.0 && hd2 > 0.0 && (dx_pos / wd2).powi(2) + (dy_pos / hd2).powi(2) <= 1.0;
    let ellipse = |from: f32, sweep: f32| -> Vec<[f32; 2]> { (0..=64).map(|i| on(from + sweep * i as f32 / 64.0)).collect() };
    if inside {
        return CalloutGeometry {
            body: CalloutBody::Ellipse,
            body_outline: true,
            wedge: None,
            outline: ellipse(0.0, std::f32::consts::TAU),
            lines: Vec::new(),
        };
    }
    // The tip's direction in the circle the ellipse is stretched from.
    let pang = (dy_pos * w).atan2(dx_pos * h);
    let d = 11f32.to_radians();
    let (st, en) = (pang + d, pang - d);
    let mut outline = ellipse(st, std::f32::consts::TAU - 2.0 * d);
    outline.push(tip);
    CalloutGeometry { body: CalloutBody::Ellipse, body_outline: true, wedge: Some([on(en), tip, on(st)]), outline, lines: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(prst: &str, adj: &[f64]) -> Callout {
        Callout { prst: prst.into(), adj: adj.to_vec() }
    }

    #[test]
    fn the_tip_of_a_wedge_is_where_the_adjust_values_put_it() {
        // 「業務単位」 in 記入例.xlsx: adj1 -65179, adj2 -132597 on an 88 × 27 box: up and to the left.
        let g = c("wedgeRectCallout", &[-65179.0, -132597.0]).geometry(88.0, 27.0).unwrap();
        let w = g.wedge.unwrap();
        assert!((w[1][0] - (44.0 - 0.65179 * 88.0)).abs() < 0.01);
        assert!((w[1][1] - (13.5 - 1.32597 * 27.0)).abs() < 0.01);
        // |dyPos| (35.8) > |dxPos·h/w| (17.6): it leaves the top side, on the left half.
        assert_eq!(w[0], [88.0 * 2.0 / 12.0, 0.0]);
        assert_eq!(w[2], [88.0 * 5.0 / 12.0, 0.0]);
        assert_eq!(g.outline.len(), 7, "four corners and the wedge");
        assert!(g.outline.contains(&w[1]));
    }

    #[test]
    fn a_wedge_toward_the_right_leaves_the_right_side() {
        let g = c("wedgeRectCallout", &[95344.0, -10000.0]).geometry(100.0, 30.0).unwrap();
        let w = g.wedge.unwrap();
        assert_eq!(w[0], [100.0, 30.0 * 2.0 / 12.0]);
        assert_eq!(w[2], [100.0, 30.0 * 5.0 / 12.0]);
    }

    #[test]
    fn defaults_fill_in_missing_adjust_values() {
        let g = c("wedgeRectCallout", &[]).geometry(120.0, 60.0).unwrap();
        // Default: adj1 -20833, adj2 62500 → below the box, on the left.
        let t = g.wedge.unwrap()[1];
        assert!((t[0] - (60.0 - 0.20833 * 120.0)).abs() < 0.01 && (t[1] - (30.0 + 0.625 * 60.0)).abs() < 0.01);
    }

    #[test]
    fn a_tip_inside_the_box_draws_no_wedge() {
        let g = c("wedgeRectCallout", &[0.0, 0.0]).geometry(100.0, 50.0).unwrap();
        assert!(g.wedge.is_none());
        assert_eq!(g.outline.len(), 4);
    }

    #[test]
    fn round_and_ellipse_wedges() {
        let g = c("wedgeRoundRectCallout", &[-20833.0, 62500.0, 16667.0]).geometry(120.0, 60.0).unwrap();
        assert!(matches!(g.body, CalloutBody::RoundRect(r) if (r - 10.0).abs() < 0.01));
        assert!(g.wedge.is_some());
        let e = c("wedgeEllipseCallout", &[-20833.0, 62500.0]).geometry(120.0, 60.0).unwrap();
        assert_eq!(e.body, CalloutBody::Ellipse);
        assert_eq!(e.outline.last().copied(), Some(e.wedge.unwrap()[1]));
    }

    #[test]
    fn line_callouts_have_leader_lines() {
        let g = c("borderCallout1", &[]).geometry(100.0, 40.0).unwrap();
        assert!(g.body_outline && g.wedge.is_none());
        assert_eq!(g.lines[0], vec![[-8.333, 7.5], [-38.333, 45.0]]);
        let g = c("accentCallout2", &[]).geometry(100.0, 40.0).unwrap();
        assert!(!g.body_outline);
        assert_eq!(g.lines.len(), 2);
        assert_eq!(g.lines[0].len(), 3);
    }

    #[test]
    fn other_presets_are_not_callouts() {
        assert!(!Callout::is_callout("rect"));
        assert!(c("ellipse", &[]).geometry(10.0, 10.0).is_none());
        assert!(Callout::is_callout("borderCallout3"));
    }
}
