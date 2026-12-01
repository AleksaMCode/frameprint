//! Dominant colour of a stripe: k-means clustering in Oklab plus scoring.
//!
//! 1. Pixels are sampled from every frame of the stripe with a random-number
//!    generator seeded from the stripe's number, so each stripe gets the same
//!    samples on every run and machine. A reservoir keeps at most
//!    [`MAX_SAMPLES`] of them, so memory stays small however long the stripe.
//! 2. The samples are clustered with k-means++ in Oklab, where distances match
//!    how different colours look.
//! 3. Clusters closer than [`MERGE_DISTANCE`] are merged, so shades of one
//!    colour count as one.
//! 4. Each cluster is scored by its share of the pixels, raised for
//!    saturated colours and lowered for near-black and near-white ones, and
//!    the best cluster's colour is the stripe's colour.
//! 5. Steadiness: when the top two clusters score within
//!    [`STEADY_MARGIN`] of each other, the one closer to the previous
//!    stripe's colour wins, so neighbouring stripes do not flip between two
//!    almost equally good colours.
//!
//! Steps 1 to 3 depend only on the stripe itself and can run in parallel;
//! step 5 needs the previous stripe's choice and runs in order.
//!
//! Every step is deterministic: fixed seeds, sums in a fixed order, and
//! ties broken by the lowest index.

use rand_chacha::ChaCha8Rng;
use rand_core::{Rng, SeedableRng};

use crate::colour::{Oklab, Srgb8};

/// Default number of clusters.
pub const DEFAULT_K: usize = 5;
/// Fewest and most clusters allowed.
pub const K_RANGE: std::ops::RangeInclusive<usize> = 3..=8;
/// Default weight of saturation in the score (0 = largest cluster wins).
pub const DEFAULT_VIBRANCE: f64 = 1.0;
/// Pixels sampled from each frame.
pub const SAMPLES_PER_FRAME: usize = 100;
/// Most samples kept per stripe.
pub const MAX_SAMPLES: usize = 10_000;
/// Clusters closer than this (Oklab distance) are merged.
pub const MERGE_DISTANCE: f64 = 0.04;
/// Most k-means iterations.
const MAX_ITERATIONS: usize = 15;
/// When the runner-up scores within this fraction of the winner, the one
/// closer to the previous stripe's colour is chosen.
pub const STEADY_MARGIN: f64 = 0.10;
/// Clusters with a smaller share of the pixels never win.
const MIN_SHARE: f64 = 0.10;
/// Chroma counted as "very saturated" in the score.
const FULL_CHROMA: f64 = 0.2;
/// Score factor for near-black and near-white clusters.
const EXTREME_LIGHTNESS_PENALTY: f64 = 0.2;
/// Oklab lightness below which a cluster counts as near-black.
const DARK_LIMIT: f64 = 0.15;
/// Oklab lightness above which a cluster counts as near-white.
const BRIGHT_LIMIT: f64 = 0.95;
/// Seed all stripe seeds are derived from. Changing it changes every
/// dominant-colour barcode.
const GLOBAL_SEED: u64 = 0x6672_616d_6570_7269;

/// Settings for picking dominant colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Number of clusters, 3 to 8.
    pub k: usize,
    /// Weight of saturation in the score; 0 picks the largest cluster.
    pub vibrance: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            k: DEFAULT_K,
            vibrance: DEFAULT_VIBRANCE,
        }
    }
}

impl Settings {
    /// Checks that `k` is within [`K_RANGE`] and `vibrance` is a finite,
    /// non-negative number.
    ///
    /// # Errors
    ///
    /// A message saying which setting is invalid.
    pub fn validate(&self) -> Result<(), String> {
        if !K_RANGE.contains(&self.k) {
            return Err(format!(
                "k must be {} to {}, not {}",
                K_RANGE.start(),
                K_RANGE.end(),
                self.k
            ));
        }
        if !self.vibrance.is_finite() || self.vibrance < 0.0_f64 {
            return Err(format!(
                "vibrance must be a number of at least 0, not {}",
                self.vibrance
            ));
        }
        Ok(())
    }
}

/// The random-number generator for one stripe. Each stripe gets its own
/// stream, derived from the global seed and the stripe number, so results do
/// not depend on the order stripes are processed in.
pub fn stripe_rng(stripe: u32) -> ChaCha8Rng {
    ChaCha8Rng::seed_from_u64(mix(GLOBAL_SEED ^ mix(u64::from(stripe))))
}

/// `SplitMix64` finaliser: spreads nearby inputs (stripe 0, 1, 2, ...) into
/// unrelated seeds.
fn mix(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// A random index below `n` (`n` > 0), using the high bits of a 64-bit draw.
fn below(rng: &mut ChaCha8Rng, n: usize) -> usize {
    let n = u64::try_from(n).unwrap_or(u64::MAX);
    let index = (u128::from(rng.next_u64()) * u128::from(n)) >> 64_u32;
    usize::try_from(index).unwrap_or(0)
}

/// A random number in `[0, 1)` with 53 bits of precision.
fn unit(rng: &mut ChaCha8Rng) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "a 53-bit integer converts to f64 exactly"
    )]
    let numerator = (rng.next_u64() >> 11_u32) as f64;
    numerator / 9_007_199_254_740_992.0_f64
}

/// Samples of one stripe's pixels, at most [`MAX_SAMPLES`].
#[derive(Debug, Clone)]
pub struct Sampler {
    rng: ChaCha8Rng,
    samples: Vec<Oklab>,
    seen: u64,
}

impl Sampler {
    /// An empty sampler for `stripe`.
    pub fn new(stripe: u32) -> Self {
        Self {
            rng: stripe_rng(stripe),
            samples: Vec::new(),
            seen: 0,
        }
    }

    /// Samples [`SAMPLES_PER_FRAME`] random pixels from `pixels` (all of them
    /// if there are fewer).
    pub fn add_pixels(&mut self, pixels: &[Srgb8]) {
        if pixels.len() <= SAMPLES_PER_FRAME {
            for &pixel in pixels {
                self.keep(pixel);
            }
            return;
        }
        for _ in 0..SAMPLES_PER_FRAME {
            let pixel = pixels[below(&mut self.rng, pixels.len())];
            self.keep(pixel);
        }
    }

    /// Reservoir sampling: every pixel offered so far has the same chance of
    /// being kept, and at most [`MAX_SAMPLES`] are.
    fn keep(&mut self, pixel: Srgb8) {
        self.seen += 1;
        if self.samples.len() < MAX_SAMPLES {
            self.samples.push(pixel.to_oklab());
            return;
        }
        let slot = below(
            &mut self.rng,
            usize::try_from(self.seen).unwrap_or(usize::MAX),
        );
        if let Some(sample) = self.samples.get_mut(slot) {
            *sample = pixel.to_oklab();
        }
    }

    /// The samples kept so far.
    pub fn samples(&self) -> &[Oklab] {
        &self.samples
    }

    /// The merged clusters of everything sampled (empty if nothing was).
    /// Depends only on this stripe, so stripes can be clustered in parallel.
    pub fn clusters(mut self, k: usize) -> Vec<Cluster> {
        merge(k_means(&self.samples, k, &mut self.rng))
    }

    /// The dominant colour of everything sampled, ignoring neighbouring
    /// stripes, or `None` if nothing was sampled.
    pub fn dominant(self, settings: Settings) -> Option<Srgb8> {
        let clusters = self.clusters(settings.k);
        best(&clusters, settings.vibrance).map(|cluster| cluster.centre.to_srgb8())
    }
}

/// A group of similar colours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cluster {
    /// Mean colour.
    pub centre: Oklab,
    /// Number of samples in it.
    pub count: usize,
}

/// Index of the centre nearest to `point`; ties go to the lowest index.
fn nearest(point: Oklab, centres: &[Oklab]) -> usize {
    let mut best = (0, f64::INFINITY);
    for (index, &centre) in centres.iter().enumerate() {
        let distance = squared(point, centre);
        if distance < best.1 {
            best = (index, distance);
        }
    }
    best.0
}

fn squared(a: Oklab, b: Oklab) -> f64 {
    let (dl, da, db) = (a.l - b.l, a.a - b.a, a.b - b.b);
    dl * dl + da * da + db * db
}

/// k-means++ starting centres: the first at random, each next one chosen
/// with probability proportional to its squared distance from the nearest
/// centre so far. Stops early if every point already is a centre.
fn initial_centres(points: &[Oklab], k: usize, rng: &mut ChaCha8Rng) -> Vec<Oklab> {
    let mut centres = vec![points[below(rng, points.len())]];
    let mut distances: Vec<f64> = points.iter().map(|&p| squared(p, centres[0])).collect();
    while centres.len() < k {
        let total: f64 = distances.iter().sum();
        if total <= 0.0_f64 {
            break;
        }
        let mut target = unit(rng) * total;
        let mut chosen = points.len() - 1;
        for (index, &distance) in distances.iter().enumerate() {
            if distance > 0.0_f64 && target < distance {
                chosen = index;
                break;
            }
            target -= distance;
        }
        let centre = points[chosen];
        centres.push(centre);
        for (distance, &point) in distances.iter_mut().zip(points) {
            *distance = distance.min(squared(point, centre));
        }
    }
    centres
}

/// Clusters `points` into at most `k` groups with k-means++ and at most 15
/// rounds of Lloyd's algorithm. Empty clusters are dropped; the result is
/// empty only if there are no points.
pub fn k_means(points: &[Oklab], k: usize, rng: &mut ChaCha8Rng) -> Vec<Cluster> {
    if points.is_empty() || k == 0 {
        return Vec::new();
    }
    let mut centres = initial_centres(points, k, rng);
    let mut assignment = vec![usize::MAX; points.len()];
    for _ in 0..MAX_ITERATIONS {
        let mut changed = false;
        for (slot, &point) in assignment.iter_mut().zip(points) {
            let index = nearest(point, &centres);
            if *slot != index {
                *slot = index;
                changed = true;
            }
        }
        if !changed {
            break;
        }
        centres = means(points, &assignment, &centres);
    }

    let mut counts = vec![0_usize; centres.len()];
    for &index in &assignment {
        counts[index] += 1;
    }
    centres
        .into_iter()
        .zip(counts)
        .filter(|&(_, count)| count > 0)
        .map(|(centre, count)| Cluster { centre, count })
        .collect()
}

/// Mean of each cluster's points, summed in point order. A cluster with no
/// points keeps its previous centre.
fn means(points: &[Oklab], assignment: &[usize], previous: &[Oklab]) -> Vec<Oklab> {
    let mut sums = vec![(0.0_f64, 0.0_f64, 0.0_f64, 0_u32); previous.len()];
    for (&point, &index) in points.iter().zip(assignment) {
        let sum = &mut sums[index];
        sum.0 += point.l;
        sum.1 += point.a;
        sum.2 += point.b;
        sum.3 += 1;
    }
    sums.iter()
        .zip(previous)
        .map(|(&(l, a, b, count), &old)| {
            if count == 0 {
                old
            } else {
                let n = f64::from(count);
                Oklab::new(l / n, a / n, b / n)
            }
        })
        .collect()
}

/// Repeatedly merges the closest pair of clusters while they are closer than
/// [`MERGE_DISTANCE`]. The merged centre is the count-weighted mean. Ties go
/// to the lowest indices.
pub fn merge(mut clusters: Vec<Cluster>) -> Vec<Cluster> {
    loop {
        let mut closest: Option<(usize, usize, f64)> = None;
        for first in 0..clusters.len() {
            for second in (first + 1)..clusters.len() {
                let distance = clusters[first].centre.distance(clusters[second].centre);
                if distance < MERGE_DISTANCE && closest.is_none_or(|(_, _, best)| distance < best) {
                    closest = Some((first, second, distance));
                }
            }
        }
        let Some((first, second, _)) = closest else {
            return clusters;
        };
        let absorbed = clusters.remove(second);
        let kept = clusters[first];
        let total = kept.count + absorbed.count;
        #[expect(
            clippy::cast_precision_loss,
            reason = "counts are at most MAX_SAMPLES, far below 2^53"
        )]
        let (kept_weight, absorbed_weight, total_weight) =
            (kept.count as f64, absorbed.count as f64, total as f64);
        let blend = |kept_value: f64, absorbed_value: f64| {
            (kept_value * kept_weight + absorbed_value * absorbed_weight) / total_weight
        };
        clusters[first] = Cluster {
            centre: Oklab::new(
                blend(kept.centre.l, absorbed.centre.l),
                blend(kept.centre.a, absorbed.centre.a),
                blend(kept.centre.b, absorbed.centre.b),
            ),
            count: total,
        };
    }
}

/// The score of `cluster` among clusters with `total` samples: its share,
/// raised for saturated colours and lowered for near-black or near-white
/// ones.
pub fn score(cluster: &Cluster, total: usize, vibrance: f64) -> f64 {
    #[expect(
        clippy::cast_precision_loss,
        reason = "counts are at most MAX_SAMPLES, far below 2^53"
    )]
    let share = cluster.count as f64 / total.max(1) as f64;
    let saturation = 1.0_f64 + vibrance * cluster.centre.chroma() / FULL_CHROMA;
    let lightness = cluster.centre.l;
    let penalty = if lightness < DARK_LIMIT || lightness > BRIGHT_LIMIT {
        EXTREME_LIGHTNESS_PENALTY
    } else {
        1.0_f64
    };
    share * saturation * penalty
}

/// The winning cluster: the highest score among clusters with at least 10%
/// of the samples (or among all, if none has that much). Ties go to the
/// lowest index.
pub fn best(clusters: &[Cluster], vibrance: f64) -> Option<&Cluster> {
    ranked(clusters, vibrance)
        .first()
        .map(|&(cluster, _)| cluster)
}

/// Like [`best`], but when the runner-up scores within [`STEADY_MARGIN`] of
/// the winner, the one of the two closer to `previous` (the colour chosen
/// for the stripe before) is picked. Without a previous colour, or with a
/// clear winner, this is [`best`].
pub fn choose(clusters: &[Cluster], vibrance: f64, previous: Option<Oklab>) -> Option<&Cluster> {
    let ranking = ranked(clusters, vibrance);
    let (winner, winner_score) = *ranking.first()?;
    let (Some(previous), Some(&(runner_up, runner_up_score))) = (previous, ranking.get(1)) else {
        return Some(winner);
    };
    if runner_up_score < winner_score * (1.0_f64 - STEADY_MARGIN) {
        return Some(winner);
    }
    if runner_up.centre.distance(previous) < winner.centre.distance(previous) {
        Some(runner_up)
    } else {
        Some(winner)
    }
}

/// Clusters eligible to win (at least 10% of the samples, or all if none
/// has that much) with their scores, best first. Equal scores keep their
/// original order, so ties go to the lowest index.
fn ranked(clusters: &[Cluster], vibrance: f64) -> Vec<(&Cluster, f64)> {
    let total: usize = clusters.iter().map(|c| c.count).sum();
    let big_enough = |c: &&Cluster| {
        #[expect(
            clippy::cast_precision_loss,
            reason = "counts are at most MAX_SAMPLES, far below 2^53"
        )]
        let share = c.count as f64 / total.max(1) as f64;
        share >= MIN_SHARE
    };
    let candidates: Vec<&Cluster> = if clusters.iter().any(|c| big_enough(&c)) {
        clusters.iter().filter(big_enough).collect()
    } else {
        clusters.iter().collect()
    };
    let mut scored: Vec<(&Cluster, f64)> = candidates
        .into_iter()
        .map(|cluster| (cluster, score(cluster, total, vibrance)))
        .collect();
    // Stable sort, highest score first; `total_cmp` orders every float.
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored
}

#[cfg(test)]
#[expect(
    clippy::default_numeric_fallback,
    reason = "test values; every number is used as f64 or usize"
)]
mod tests {
    use super::*;

    const RED: Srgb8 = Srgb8::new(255, 0, 0);
    const GREY: Srgb8 = Srgb8::new(128, 128, 128);
    const BLUE: Srgb8 = Srgb8::new(0, 0, 255);
    const BLACK: Srgb8 = Srgb8::new(0, 0, 0);

    fn cluster(colour: Srgb8, count: usize) -> Cluster {
        Cluster {
            centre: colour.to_oklab(),
            count,
        }
    }

    fn dominant(pixels: &[Srgb8], vibrance: f64) -> Option<Srgb8> {
        let mut sampler = Sampler::new(0);
        for frame in pixels.chunks(500) {
            sampler.add_pixels(frame);
        }
        sampler.dominant(Settings { k: 5, vibrance })
    }

    /// `count` copies of each colour, interleaved.
    fn mix_of(parts: &[(Srgb8, usize)]) -> Vec<Srgb8> {
        let mut pixels = Vec::new();
        let longest = parts.iter().map(|&(_, n)| n).max().unwrap_or(0);
        for i in 0..longest {
            for &(colour, count) in parts {
                if i < count {
                    pixels.push(colour);
                }
            }
        }
        pixels
    }

    #[test]
    fn mix_is_splitmix64() {
        // Published SplitMix64 reference: the first output from state 0.
        assert_eq!(mix(0), 0xe220_a839_7b1d_cdaf);
        assert_ne!(mix(0), mix(1));
    }

    #[test]
    fn stripe_seeds_never_change() {
        // Recorded once from this implementation. If any of these change,
        // every dominant-colour barcode changes with them: a change of
        // GLOBAL_SEED, `mix`, or the rand_chacha stream must be deliberate,
        // and the golden files regenerated with it.
        let first: Vec<u64> = (0..4).map(|s| stripe_rng(s).next_u64()).collect();
        assert_eq!(
            first,
            [
                0x5fdb_002f_a9b7_97d9,
                0xbd20_e418_4d49_7a15,
                0xb270_291f_4171_d261,
                0xc157_7730_f175_7b8b,
            ]
        );
    }

    #[test]
    fn stripe_seeds_are_distinct() {
        let mut values: Vec<u64> = (0..1000).map(|s| stripe_rng(s).next_u64()).collect();
        values.sort_unstable();
        values.dedup();
        assert_eq!(values.len(), 1000);
    }

    #[test]
    fn below_and_unit_stay_in_range() {
        let mut rng = stripe_rng(7);
        for n in [1, 2, 3, 10, 1000] {
            for _ in 0..200 {
                assert!(below(&mut rng, n) < n);
            }
        }
        for _ in 0..1000 {
            let value = unit(&mut rng);
            assert!((0.0..1.0).contains(&value), "{value}");
        }
    }

    #[test]
    fn small_frames_are_kept_whole_and_large_ones_sampled() {
        let mut sampler = Sampler::new(0);
        sampler.add_pixels(&[RED; 40]);
        assert_eq!(sampler.samples().len(), 40);
        sampler.add_pixels(&[BLUE; 2304]);
        assert_eq!(sampler.samples().len(), 40 + SAMPLES_PER_FRAME);
    }

    #[test]
    fn reservoir_never_exceeds_its_limit() {
        let mut sampler = Sampler::new(3);
        for _ in 0..300 {
            sampler.add_pixels(&[GREY; 2304]);
        }
        assert_eq!(sampler.samples().len(), MAX_SAMPLES);
        assert_eq!(sampler.seen, 300 * 100);
    }

    #[test]
    fn reservoir_keeps_later_pixels_too() {
        // 30,000 red samples then 30,000 blue: about half the kept samples
        // should be blue.
        let mut sampler = Sampler::new(1);
        for _ in 0..300 {
            sampler.add_pixels(&[RED; 2304]);
        }
        for _ in 0..300 {
            sampler.add_pixels(&[BLUE; 2304]);
        }
        let blue = BLUE.to_oklab();
        let blues = sampler.samples().iter().filter(|&&s| s == blue).count();
        assert!((4000..6000).contains(&blues), "{blues}");
    }

    #[test]
    fn k_means_finds_well_separated_groups() {
        let points: Vec<Oklab> = mix_of(&[(RED, 300), (BLUE, 200), (GREY, 100)])
            .into_iter()
            .map(Srgb8::to_oklab)
            .collect();
        let mut clusters = merge(k_means(&points, 5, &mut stripe_rng(0)));
        clusters.sort_by_key(|c| std::cmp::Reverse(c.count));
        let found: Vec<(Srgb8, usize)> = clusters
            .iter()
            .map(|c| (c.centre.to_srgb8(), c.count))
            .collect();
        assert_eq!(found, [(RED, 300), (BLUE, 200), (GREY, 100)]);
    }

    #[test]
    fn identical_points_make_one_cluster() {
        let points = vec![RED.to_oklab(); 50];
        let clusters = k_means(&points, 5, &mut stripe_rng(0));
        assert_eq!(clusters.len(), 1);
        assert_eq!(clusters[0].count, 50);
        assert_eq!(clusters[0].centre.to_srgb8(), RED);
    }

    #[test]
    fn no_points_no_clusters() {
        assert_eq!(k_means(&[], 5, &mut stripe_rng(0)), Vec::new());
        assert_eq!(
            k_means(&[RED.to_oklab()], 0, &mut stripe_rng(0)),
            Vec::new()
        );
        assert_eq!(Sampler::new(0).dominant(Settings::default()), None);
    }

    #[test]
    fn near_duplicate_clusters_merge_by_weight() {
        let a = cluster(Srgb8::new(200, 40, 40), 300);
        let b = cluster(Srgb8::new(204, 42, 40), 100);
        let c = cluster(BLUE, 50);
        let merged = merge(vec![a, b, c]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].count, 400);
        let expected = (a.centre.l * 300.0 + b.centre.l * 100.0) / 400.0;
        assert!((merged[0].centre.l - expected).abs() < 1e-12);
        assert_eq!(merged[1], c);
    }

    #[test]
    fn distant_clusters_do_not_merge() {
        let clusters = vec![cluster(RED, 1), cluster(BLUE, 1), cluster(GREY, 1)];
        assert_eq!(merge(clusters.clone()), clusters);
    }

    #[test]
    fn saturation_can_beat_size() {
        // 60% grey, 40% red: red's chroma (about 0.26) more than doubles its
        // score, so it wins at the default vibrance...
        let pixels = mix_of(&[(GREY, 600), (RED, 400)]);
        assert_eq!(dominant(&pixels, 1.0), Some(RED));
        // ...and the larger grey wins when saturation is ignored.
        assert_eq!(dominant(&pixels, 0.0), Some(GREY));
    }

    #[test]
    fn near_black_is_penalised() {
        // 70% black bars, 30% blue picture: black's score is cut to a fifth.
        let pixels = mix_of(&[(BLACK, 700), (BLUE, 300)]);
        assert_eq!(dominant(&pixels, 1.0), Some(BLUE));
    }

    #[test]
    fn an_all_black_stripe_stays_black() {
        assert_eq!(dominant(&[BLACK; 1000], 1.0), Some(BLACK));
    }

    #[test]
    fn small_clusters_never_win() {
        // 5% pure red against 95% grey: red is far more saturated but below
        // the 10% minimum share.
        let pixels = mix_of(&[(GREY, 950), (RED, 50)]);
        assert_eq!(dominant(&pixels, 2.0), Some(GREY));
    }

    /// Published Oklch chroma of pure sRGB red.
    const RED_CHROMA: f64 = 0.257_683;

    #[test]
    fn score_parts() {
        let grey = cluster(GREY, 50);
        assert!((score(&grey, 100, 1.0) - 0.5).abs() < 1e-6);
        let red = cluster(RED, 50);
        let red_score = score(&red, 100, 1.0);
        // Share 0.5, raised by chroma / 0.2: 0.5 + 0.5 × chroma / 0.2.
        let expected = 0.5 + 0.5 * RED_CHROMA / 0.2;
        assert!((red_score - expected).abs() < 1e-5, "{red_score}");
        assert!((score(&red, 100, 0.0) - 0.5).abs() < 1e-12);
        let black = cluster(BLACK, 50);
        assert!((score(&black, 100, 1.0) - 0.1).abs() < 1e-12);
        let white = cluster(Srgb8::new(255, 255, 255), 50);
        assert!((score(&white, 100, 1.0) - 0.1).abs() < 1e-6);
    }

    #[test]
    fn best_falls_back_to_all_clusters_when_none_is_big_enough() {
        let clusters: Vec<Cluster> = (0..20)
            .map(|i| cluster(Srgb8::new(i * 12, 50, 50), 1))
            .collect();
        assert!(best(&clusters, 1.0).is_some());
        assert!(best(&[], 1.0).is_none());
    }

    #[test]
    fn same_pixels_give_identical_results() {
        let pixels = mix_of(&[(GREY, 300), (RED, 250), (BLUE, 200), (BLACK, 100)]);
        let run = || {
            let mut sampler = Sampler::new(42);
            for frame in pixels.chunks(97) {
                sampler.add_pixels(frame);
            }
            let rng_state = sampler.rng.clone().next_u64();
            let kept_points = sampler.samples().to_vec();
            let clusters = merge(k_means(&kept_points, 5, &mut sampler.rng));
            (
                rng_state,
                clusters
                    .iter()
                    .map(|c| {
                        (
                            c.centre.l.to_bits(),
                            c.centre.a.to_bits(),
                            c.centre.b.to_bits(),
                            c.count,
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(run(), run());
    }

    const LIGHT_GREY: Srgb8 = Srgb8::new(170, 170, 170);

    #[test]
    fn steadiness_follows_the_previous_colour_when_scores_are_close() {
        // 52% grey, 48% light grey: no chroma, so the scores are the shares,
        // within 10% of each other.
        let clusters = [cluster(GREY, 52), cluster(LIGHT_GREY, 48)];
        assert_eq!(best(&clusters, 1.0), Some(&clusters[0]));
        assert_eq!(choose(&clusters, 1.0, None), Some(&clusters[0]));
        assert_eq!(
            choose(&clusters, 1.0, Some(GREY.to_oklab())),
            Some(&clusters[0])
        );
        assert_eq!(
            choose(&clusters, 1.0, Some(LIGHT_GREY.to_oklab())),
            Some(&clusters[1])
        );
        // Previous colour close to the light grey but not equal to it.
        assert_eq!(
            choose(&clusters, 1.0, Some(Srgb8::new(175, 175, 175).to_oklab())),
            Some(&clusters[1])
        );
    }

    #[test]
    fn steadiness_never_overrides_a_clear_winner() {
        // 60% against 40%: the runner-up is a third behind.
        let clusters = [cluster(GREY, 60), cluster(LIGHT_GREY, 40)];
        assert_eq!(
            choose(&clusters, 1.0, Some(LIGHT_GREY.to_oklab())),
            Some(&clusters[0])
        );
        // Exactly at the margin still counts as close: 0.9 of the winner.
        let at_margin = [cluster(GREY, 100), cluster(LIGHT_GREY, 90)];
        assert_eq!(
            choose(&at_margin, 1.0, Some(LIGHT_GREY.to_oklab())),
            Some(&at_margin[1])
        );
    }

    #[test]
    fn steadiness_with_one_or_no_cluster() {
        let one = [cluster(RED, 10)];
        assert_eq!(choose(&one, 1.0, Some(BLUE.to_oklab())), Some(&one[0]));
        assert_eq!(choose(&[], 1.0, Some(BLUE.to_oklab())), None);
    }

    #[test]
    fn ranking_is_best_first_and_stable() {
        let clusters = [
            cluster(GREY, 30),
            cluster(LIGHT_GREY, 40),
            cluster(Srgb8::new(60, 60, 60), 30),
        ];
        let order: Vec<usize> = ranked(&clusters, 1.0)
            .iter()
            .map(|(c, _)| clusters.iter().position(|x| x == *c).unwrap())
            .collect();
        assert_eq!(order, [1, 0, 2]);
    }

    #[test]
    fn clusters_and_dominant_agree() {
        let pixels = mix_of(&[(GREY, 600), (RED, 400)]);
        let fill = |sampler: &mut Sampler| {
            for frame in pixels.chunks(500) {
                sampler.add_pixels(frame);
            }
        };
        let mut a = Sampler::new(5);
        fill(&mut a);
        let mut b = Sampler::new(5);
        fill(&mut b);
        let clusters = a.clusters(5);
        assert_eq!(
            best(&clusters, 1.0).map(|c| c.centre.to_srgb8()),
            b.dominant(Settings::default())
        );
    }

    #[test]
    fn default_settings() {
        let settings = Settings::default();
        assert_eq!(settings.k, 5);
        assert!((settings.vibrance - 1.0).abs() < f64::EPSILON);
        assert!(K_RANGE.contains(&settings.k));
        assert_eq!(settings.validate(), Ok(()));
    }

    #[test]
    fn k_must_be_in_range() {
        for k in [3, 5, 8] {
            let settings = Settings { k, vibrance: 1.0 };
            assert_eq!(settings.validate(), Ok(()), "k = {k}");
        }
        for k in [0, 1, 2, 9, usize::MAX] {
            let err = Settings { k, vibrance: 1.0 }.validate().unwrap_err();
            assert_eq!(err, format!("k must be 3 to 8, not {k}"));
        }
    }

    #[test]
    fn vibrance_must_be_finite_and_not_negative() {
        for vibrance in [0.0, 1.0, 2.0, 10.0] {
            assert_eq!(Settings { k: 5, vibrance }.validate(), Ok(()), "{vibrance}");
        }
        for vibrance in [-0.1, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let err = Settings { k: 5, vibrance }.validate().unwrap_err();
            assert!(err.starts_with("vibrance must be"), "{vibrance}: {err}");
        }
    }
}
