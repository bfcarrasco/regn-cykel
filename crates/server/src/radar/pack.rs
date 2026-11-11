//! Radarpakken til browseren: billederne afrundes til kortets farvetrin (giver lange gentagne
//! mønstre, som brotli komprimerer langt bedre) og pakkes som bitcode + brotli.
use regn_core::api::{Motion, RadarFrame, RadarPack};
use regn_core::radar::{BINS, N, NODATA, RATE, Summed, bin_of};
use std::sync::LazyLock;

/// Repræsentativ rå byte pr. farvetrin (0 = tørt … 8 = kraftigst).
static BIN_BYTE: LazyLock<[u8; 9]> = LazyLock::new(|| {
    let raw_for = |rate: f32| ((10.0 * (200.0 * rate.powf(1.6)).log10() + 32.0) / 0.5).round().clamp(1.0, 254.0) as u8;
    std::array::from_fn(|bin| match bin {
        0 => 0,
        b if b == BINS.len() => raw_for(BINS[b - 1] * 1.4),
        // geometrisk midtpunkt af trinnet
        b => raw_for((BINS[b - 1] * BINS[b]).sqrt()),
    })
});

/// 3x3-udglatning (fjerner prikket finregn) + afrunding til farvetrin.
fn smooth_quantize(raw: &[u8]) -> Vec<u8> {
    let s = Summed::new(raw);
    let (rate, rep) = (&*RATE, &*BIN_BYTE);
    let mut out = vec![0u8; N * N];
    for y in 0..N {
        for x in 0..N {
            let i = y * N + x;
            out[i] = match raw[i] {
                NODATA => NODATA,
                // Ved kanten af dækningen kan nabolaget mangle data: brug så pixlen selv.
                v => rep[bin_of(s.mean_int(x, y, 1).unwrap_or(rate[v as usize]))],
            };
        }
    }
    out
}

/// Byg pakken af (tid, scan, crop) for de billeder browseren skal have.
pub fn encode<'a>(c0: i32, r0: i32, motion: Motion, frames: impl Iterator<Item = (i64, u8, &'a [u8])>, quality: i32) -> Vec<u8> {
    let pack = RadarPack { c0, r0, motion, frames: frames.map(|(t, scan, raw)| RadarFrame { t, scan, data: smooth_quantize(raw) }).collect() };
    let bin = bitcode::encode(&pack);
    let mut out = Vec::with_capacity(bin.len() / 8);
    let params = brotli::enc::BrotliEncoderParams { quality, lgwin: 24, ..Default::default() };
    brotli::BrotliCompress(&mut &bin[..], &mut out, &params).expect("brotli til Vec kan ikke fejle");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bin_bytes_land_in_their_own_bin() {
        for (bin, &byte) in BIN_BYTE.iter().enumerate() {
            assert_eq!(bin_of(RATE[byte as usize]), bin, "trin {bin} -> byte {byte}");
        }
    }

    #[test]
    fn quantize_keeps_gaps_and_wet_threshold() {
        let mut raw = vec![0u8; N * N];
        raw[..N * 100].fill(NODATA);
        raw[N * 200..N * 300].fill(110); // 23 dBZ ≈ 1 mm/t
        let q = smooth_quantize(&raw);
        assert_eq!(q[50 * N + 50], NODATA);
        assert_eq!(q[150 * N + 50], 0);
        assert_eq!(bin_of(RATE[q[250 * N + 50] as usize]), bin_of(RATE[110]));
        // en gyldig pixel helt op ad et hul uden data bliver ikke til skybrud
        assert_eq!(q[100 * N], 0);
        // RAIN_WET er en trin-grænse, så vådt/tørt overlever afrundingen
        assert!(BINS.contains(&regn_core::radar::RAIN_WET));
    }

    #[test]
    fn pack_roundtrip() {
        let raw = vec![0u8; N * N];
        let br = encode(7, -3, Motion::default(), [(600i64, 1u8, &raw[..])].into_iter(), 5);
        let mut bin = Vec::new();
        brotli::BrotliDecompress(&mut &br[..], &mut bin).unwrap();
        let pack: RadarPack = bitcode::decode(&bin).unwrap();
        assert_eq!((pack.c0, pack.r0, pack.frames.len(), pack.frames[0].t), (7, -3, 1, 600));
    }
}
