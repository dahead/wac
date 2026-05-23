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
}
