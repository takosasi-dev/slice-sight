//! squarified の treemap の配置(FR-13・E-5)。
//! 入力はサイズの並び、出力は矩形と「入力の何番目か」。面積はサイズに比例し、重ならず、枠を超えない。
//! MAX_TILES を超えた分は小さい順に「その他(N 件)」1枚にまとめる。座標は f64(画面で丸める)。

pub const MAX_TILES: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// 入力の番号
    Item(usize),
    /// まとめた件数
    Other(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub rect: Rect,
    pub slot: Slot,
    pub size: u64,
}

/// サイズ 0 の項目は出さない
pub fn layout(sizes: &[u64], area: Rect, max_tiles: usize) -> Vec<Tile> {
    let mut items: Vec<(u64, Slot)> = sizes.iter().enumerate().filter(|(_, s)| **s > 0).map(|(i, s)| (*s, Slot::Item(i))).collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.0));
    if max_tiles > 0 && items.len() > max_tiles {
        let rest = items.split_off(max_tiles - 1);
        items.push((rest.iter().map(|r| r.0).sum(), Slot::Other(rest.len())));
        items.sort_by_key(|i| std::cmp::Reverse(i.0));
    }
    let total: f64 = items.iter().map(|i| i.0 as f64).sum();
    if items.is_empty() || area.w <= 0.0 || area.h <= 0.0 {
        return Vec::new();
    }
    let scale = area.w * area.h / total;
    let a = |k: usize| items[k].0 as f64 * scale;
    let worst = |max: f64, min: f64, sum: f64, side: f64| (side * side * max / (sum * sum)).max(sum * sum / (side * side * min));
    let mut out = Vec::with_capacity(items.len());
    let mut r = area;
    let mut i = 0;
    while i < items.len() {
        let side = r.w.min(r.h);
        let mut sum = a(i);
        let mut j = i + 1;
        while j < items.len() && worst(a(i), a(j), sum + a(j), side) <= worst(a(i), a(j - 1), sum, side) {
            sum += a(j);
            j += 1;
        }
        let last = j == items.len();
        let vertical = r.w >= r.h;
        // 列の太さ。最後の列は残りを全部使う(誤差をためない)
        let len = if vertical { r.h } else { r.w };
        let thick = match (last, vertical) {
            (true, true) => r.w,
            (true, false) => r.h,
            _ => sum / len,
        };
        let mut pos = 0.0;
        for (k, &(size, slot)) in items.iter().enumerate().take(j).skip(i) {
            let step = if k + 1 == j { len - pos } else { a(k) / thick };
            let rect = if vertical { Rect { x: r.x, y: r.y + pos, w: thick, h: step } } else { Rect { x: r.x + pos, y: r.y, w: step, h: thick } };
            out.push(Tile { rect, slot, size });
            pos += step;
        }
        if vertical {
            r.x += thick;
            r.w = (r.w - thick).max(0.0);
        } else {
            r.y += thick;
            r.h = (r.h - thick).max(0.0);
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }
    }

    fn check(sizes: &[u64], area: Rect) {
        let tiles = layout(sizes, area, MAX_TILES);
        let nonzero = sizes.iter().filter(|s| **s > 0).count();
        assert_eq!(tiles.len(), nonzero);
        let total: f64 = sizes.iter().map(|s| *s as f64).sum();
        let a_total = area.w * area.h;
        let eps = 1e-9 * (area.w + area.h);
        let mut seen = vec![false; sizes.len()];
        for t in &tiles {
            let Slot::Item(i) = t.slot else { panic!("その他が出た") };
            assert!(!seen[i]);
            seen[i] = true;
            let want = sizes[i] as f64 / total;
            let got = t.rect.w * t.rect.h / a_total;
            assert!((got - want).abs() <= want * 0.001, "面積の比 {got} と {want}");
            assert!(t.rect.x >= area.x - eps && t.rect.y >= area.y - eps);
            assert!(t.rect.x + t.rect.w <= area.x + area.w + eps && t.rect.y + t.rect.h <= area.y + area.h + eps);
        }
        for (p, a) in tiles.iter().enumerate() {
            for b in &tiles[p + 1..] {
                let ox = (a.rect.x + a.rect.w).min(b.rect.x + b.rect.w) - a.rect.x.max(b.rect.x);
                let oy = (a.rect.y + a.rect.h).min(b.rect.y + b.rect.h) - a.rect.y.max(b.rect.y);
                assert!(ox <= eps || oy <= eps, "重なり {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn random_inputs_keep_ratio_no_overlap_inside() {
        for seed in 1..=12u64 {
            let mut g = Lcg(seed);
            let n = 1 + (g.next() % 300) as usize;
            // 桁の違う大きさ(1 B〜数 TB)と 0 を混ぜる
            let sizes: Vec<u64> = (0..n).map(|_| if g.next().is_multiple_of(17) { 0 } else { (1 + g.next() % 1000) << (g.next() % 32) }).collect();
            let area = Rect { x: 10.0, y: 20.0, w: 100.0 + (g.next() % 1500) as f64, h: 50.0 + (g.next() % 900) as f64 };
            check(&sizes, area);
        }
        check(&[5], Rect { x: 0.0, y: 0.0, w: 300.0, h: 10.0 });
        check(&[7, 7, 7, 7], Rect { x: 0.0, y: 0.0, w: 10.0, h: 400.0 });
        assert!(layout(&[0, 0], Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }, MAX_TILES).is_empty());
    }

    #[test]
    fn over_max_tiles_merges_smallest_into_other() {
        let sizes: Vec<u64> = (1..=2500).collect();
        let tiles = layout(&sizes, Rect { x: 0.0, y: 0.0, w: 1000.0, h: 700.0 }, MAX_TILES);
        assert_eq!(tiles.len(), MAX_TILES);
        let other: Vec<&Tile> = tiles.iter().filter(|t| matches!(t.slot, Slot::Other(_))).collect();
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].slot, Slot::Other(501));
        assert_eq!(other[0].size, (1..=501u64).sum::<u64>());
        // まとめた物は入力の小さい順の 501 件
        assert!(tiles.iter().all(|t| match t.slot {
            Slot::Item(i) => sizes[i] > 501,
            Slot::Other(_) => true,
        }));
    }
}
