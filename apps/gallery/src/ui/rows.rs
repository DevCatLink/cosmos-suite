//! Rows of the photo grid and the scroll maths for "reopen where you left it".
//! No Windows or app types here, so the tests run on any machine.

pub enum RowKind { Header(usize), Tiles(usize, usize) }
pub struct Row { pub y: f32, pub h: f32, pub kind: RowKind }

/// Index (into the view) of the first photo in the top row on screen, for a grid scrolled to `y`.
/// None at the very top. A row that is more than half scrolled away doesn't count: a restored row
/// sits exactly at the edge, and must not hand over to the row above it on every start.
pub fn top_photo(rows: &[Row], y: f32, cell: f32) -> Option<usize> {
    if y <= cell / 2.0 { return None; }
    let first = rows.partition_point(|r| r.y + r.h <= y + cell / 2.0);
    rows[first..].iter().find_map(|r| match r.kind { RowKind::Tiles(s, _) => Some(s), _ => None })
}

/// Scroll offset that puts photo `pos` in the top row (with its date header, if that is right above).
pub fn offset_of(rows: &[Row], pos: usize) -> Option<f32> {
    let i = rows.iter().position(|r| matches!(r.kind, RowKind::Tiles(s, e) if (s..e).contains(&pos)))?;
    let i = if i > 0 && matches!(rows[i - 1].kind, RowKind::Header(_)) { i - 1 } else { i };
    Some(rows[i].y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Same shape as the grid's layout: header (48), rows of `cols` tiles with a 4 px gap, 8 px between days.
    fn rows(days: &[usize], cols: usize, cell: f32) -> Vec<Row> {
        let (mut v, mut y, mut s) = (Vec::new(), 0.0, 0);
        for (g, n) in days.iter().enumerate() {
            v.push(Row { y, h: 48.0, kind: RowKind::Header(g) });
            y += 48.0;
            let end = s + n;
            while s < end { let e = (s + cols).min(end); v.push(Row { y, h: cell + 4.0, kind: RowKind::Tiles(s, e) }); y += cell + 4.0; s = e; }
            y += 8.0;
        }
        v
    }

    #[test]
    fn restored_row_stays_put_over_many_starts() {
        for cell in [90.0, 151.0, 280.0] {
            let r = rows(&[3, 40, 1, 100, 7], 6, cell);
            for pos in 0..151 {
                let y = offset_of(&r, pos).unwrap();
                let Some(top) = top_photo(&r, y, cell) else { assert!(pos < 6); continue };
                assert_eq!(offset_of(&r, top).unwrap(), y, "photo {pos}, tile {cell}");
            }
        }
    }

    #[test]
    fn top_of_the_gallery_is_not_an_anchor() {
        let r = rows(&[40], 6, 150.0);
        assert_eq!(top_photo(&r, 0.0, 150.0), None);
        assert_eq!(offset_of(&r, 999), None);
        assert_eq!(top_photo(&r, 1e6, 150.0), None);
    }
}
