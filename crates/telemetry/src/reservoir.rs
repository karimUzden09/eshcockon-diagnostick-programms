//! Comparison of three historical methods for display, not an approved rating curve.
use std::sync::LazyLock;

// Unit7.pas, volum: elevation (m) and surface area (m²) in both builds.
const NODES: [(f64, f64); 14] = [
    (1166.3, 0.),
    (1167., 34_700.),
    (1168., 37_000.),
    (1169., 39_500.),
    (1170., 42_100.),
    (1175., 53_100.),
    (1180., 91_500.),
    (1185., 124_200.),
    (1190., 161_000.),
    (1195., 212_000.),
    (1200., 273_000.),
    (1205., 334_000.),
    (1210., 394_000.),
    (1212., 419_000.),
];

// Use only the DOCX column at runtime. The other two columns are reference
// results from independent regression calculations.
static DOC_2017: LazyLock<[f64; 431]> = LazyLock::new(|| {
    let mut rows = include_str!("../reference/volume.csv").lines().skip(1);
    let table = std::array::from_fn(|i| {
        let mut fields = rows.next().expect("missing 2017 row").split(',');
        let level: f64 = fields
            .next()
            .expect("level")
            .parse()
            .expect("numeric level");
        assert_eq!(level, (11_700 + i) as f64 / 10.);
        fields
            .nth(2)
            .expect("doc2017_m3")
            .parse()
            .expect("numeric volume")
    });
    assert!(rows.next().is_none());
    table
});

/// Returns [build A, build B, table 2017] in m³ for an unrounded elevation in m.
/// The legacy formulas use f64 and truncate to whole m³. They do not emulate x87.
///
/// # Panics
/// If the elevation falls outside the 2017 table (1170–1213 m) or is NaN.
pub fn reservoir_estimates(level: f64) -> [f64; 3] {
    assert!((1170.0..=1213.0).contains(&level));
    let position = level * 10. - 11_700.;
    let left = DOC_2017[position.floor() as usize];
    let right = DOC_2017[position.ceil() as usize];
    let doc = left + position.fract() * (right - left);

    // Both builds cap the level at 1212 m. At a node, keep the segment
    // ending at that node, as the Pascal loop exits on level <= h[i].
    let level = level.min(NODES[13].0);
    let i = NODES.partition_point(|&(h, _)| h < level);
    let complete: f64 = NODES[..i]
        .windows(2)
        .map(|pair| {
            let (h0, w0) = pair[0];
            let (h1, w1) = pair[1];
            (w0 + w1) * (h1 - h0) / 2.
        })
        .sum();
    let volume = |j: usize| {
        let (h0, w0) = NODES[j - 1];
        let (h1, w1) = NODES[j];
        let half_width = (w1.sqrt() - w0.sqrt()) / 2.;
        let slope = ((h1 - h0) / half_width).tan();
        let side = w0.sqrt() + (level - h0) / slope * 2.;
        let last = (w0 + side * side) * (level - h0) / 2.;
        (complete + last).max(0.).trunc()
    };
    // A deliberately reproduces the overlap with the last complete segment.
    // B uses the segment containing the level.
    [volume(i - 1), volume(i), doc]
}
