//! `region.txt` parsing — the polygons that shape each window.
//!
//! Faithful to Webamp's `regionParser`: each section provides `NumPoints` (a
//! comma-separated list of vertex counts, one per polygon) and `PointList` (a
//! flat list of coordinates separated by commas or spaces, paired into points).
//! Polygons with fewer than 3 vertices are dropped. Missing/empty `region.txt`
//! yields an empty [`Region`], and the caller falls back to a rectangular window.

use std::collections::HashMap;

use crate::ini;

/// A window-shape vertex in skin pixel space.
pub type Point = (i32, i32);
/// A closed polygon (list of vertices).
pub type Polygon = Vec<Point>;

/// Parsed window-shape polygons, keyed by lowercased section name
/// (e.g. `normal`, `equalizer`, `windowshade`).
#[derive(Debug, Default, Clone)]
pub struct Region {
    sections: HashMap<String, Vec<Polygon>>,
}

impl Region {
    /// Parse `region.txt` contents.
    pub fn parse(text: &str) -> Self {
        let mut sections = HashMap::new();
        for (name, props) in ini::parse(text) {
            let (Some(numpoints), Some(pointlist)) =
                (props.get("numpoints"), props.get("pointlist"))
            else {
                continue;
            };
            let counts: Vec<usize> = numpoints
                .split(',')
                .filter_map(|s| s.trim().parse::<usize>().ok())
                .collect();
            let coords: Vec<i32> = pointlist
                .split([',', ' '])
                .filter_map(|s| {
                    let s = s.trim();
                    (!s.is_empty()).then(|| s.parse::<i32>().ok()).flatten()
                })
                .collect();
            let points: Vec<Point> = coords.chunks_exact(2).map(|c| (c[0], c[1])).collect();

            let mut polygons = Vec::new();
            let mut idx = 0usize;
            for &n in &counts {
                let end = (idx + n).min(points.len());
                if n >= 3 && idx < points.len() {
                    polygons.push(points[idx..end].to_vec());
                }
                idx += n;
            }
            if !polygons.is_empty() {
                sections.insert(name, polygons);
            }
        }
        Self { sections }
    }

    /// Polygons for a section (e.g. `"normal"`), if present.
    pub fn section(&self, name: &str) -> Option<&[Polygon]> {
        self.sections.get(name).map(Vec::as_slice)
    }

    /// Whether any polygons were parsed.
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    /// Whether point `(x, y)` (skin pixel space) lies inside the window shape for
    /// `section`. A point is inside if it falls within **any** of the section's
    /// polygons (the shape is their union). If the section has no polygons (no
    /// `region.txt`, or it didn't define this window), everything is "inside" —
    /// the caller falls back to the full rectangular window.
    pub fn contains(&self, section: &str, x: f32, y: f32) -> bool {
        match self.section(section) {
            Some(polys) => polys.iter().any(|p| point_in_polygon(p, x, y)),
            None => true,
        }
    }

    /// Rasterize `section`'s polygons into a `w × h` coverage mask: one byte per
    /// pixel, `255` inside the shape and `0` outside (sampled at pixel centres).
    /// Returns `None` if the section has no polygons, so the caller can skip
    /// masking entirely (rectangular window).
    pub fn coverage_mask(&self, section: &str, w: u32, h: u32) -> Option<Vec<u8>> {
        let polys = self.section(section)?;
        let mut mask = vec![0u8; (w * h) as usize];
        for py in 0..h {
            for px in 0..w {
                let (cx, cy) = (px as f32 + 0.5, py as f32 + 0.5);
                if polys.iter().any(|p| point_in_polygon(p, cx, cy)) {
                    mask[(py * w + px) as usize] = 255;
                }
            }
        }
        Some(mask)
    }
}

/// Even-odd (ray-casting) point-in-polygon test in skin pixel space.
fn point_in_polygon(poly: &[Point], x: f32, y: f32) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (poly[i].0 as f32, poly[i].1 as f32);
        let (xj, yj) = (poly[j].0 as f32, poly[j].1 as f32);
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::Region;

    #[test]
    fn splits_points_across_polygons_by_count() {
        // Two polygons: a 4-vertex square and a 3-vertex triangle.
        let text = "[Normal]\n\
                    NumPoints=4,3\n\
                    PointList=0,0,10,0,10,10,0,10,20,20,30,20,25,30\n";
        let r = Region::parse(text);
        let polys = r.section("normal").unwrap();
        assert_eq!(polys.len(), 2);
        assert_eq!(polys[0], vec![(0, 0), (10, 0), (10, 10), (0, 10)]);
        assert_eq!(polys[1], vec![(20, 20), (30, 20), (25, 30)]);
    }

    #[test]
    fn drops_degenerate_polygons() {
        let text = "[Normal]\nNumPoints=2,4\nPointList=0,0,1,1,0,0,5,0,5,5,0,5\n";
        let r = Region::parse(text);
        // The 2-point polygon is dropped; only the square survives.
        assert_eq!(r.section("normal").unwrap().len(), 1);
    }

    #[test]
    fn empty_input_is_empty() {
        assert!(Region::parse("").is_empty());
    }

    #[test]
    fn contains_inside_and_outside_a_square() {
        let r = Region::parse("[Normal]\nNumPoints=4\nPointList=0,0,10,0,10,10,0,10\n");
        assert!(r.contains("normal", 5.0, 5.0), "centre is inside");
        assert!(
            !r.contains("normal", 15.0, 5.0),
            "right of the square is outside"
        );
        assert!(!r.contains("normal", -1.0, -1.0), "above-left is outside");
    }

    #[test]
    fn contains_is_union_of_polygons() {
        // Two disjoint squares: a point in either is inside; the gap is outside.
        let r = Region::parse(
            "[Normal]\nNumPoints=4,4\n\
             PointList=0,0,10,0,10,10,0,10,20,0,30,0,30,10,20,10\n",
        );
        assert!(r.contains("normal", 5.0, 5.0));
        assert!(r.contains("normal", 25.0, 5.0));
        assert!(
            !r.contains("normal", 15.0, 5.0),
            "the gap between is outside"
        );
    }

    #[test]
    fn missing_section_contains_everything() {
        // No region ⇒ rectangular fallback: every point is "inside".
        let r = Region::parse("");
        assert!(r.contains("normal", 1000.0, 1000.0));
    }

    #[test]
    fn coverage_mask_marks_inside_pixels() {
        let r = Region::parse("[Normal]\nNumPoints=4\nPointList=0,0,4,0,4,4,0,4\n");
        let mask = r.coverage_mask("normal", 8, 8).expect("section present");
        assert_eq!(mask.len(), 64);
        // Pixel centre (2.5, 2.5) is inside the 0..4 square; (6.5, 6.5) is outside.
        assert_eq!(mask[2 * 8 + 2], 255);
        assert_eq!(mask[6 * 8 + 6], 0);
        // Missing section ⇒ no mask.
        assert!(r.coverage_mask("equalizer", 8, 8).is_none());
    }
}
