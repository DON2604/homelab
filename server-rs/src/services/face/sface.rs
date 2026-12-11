//! SFace recognizer, reproducing OpenCV's `FaceRecognizerSF::alignCrop` and
//! `FaceRecognizerSF::feature`.

use std::path::Path;

use anyhow::ensure;
use ort::{environment::Environment, session::Session, value::Tensor};

use super::{Face, RgbFrame};

const ALIGNED_SIZE: usize = 112;
/// Faces per inference call; bounds the input tensor to about 5 MB.
const BATCH: usize = 32;

/// ArcFace 112x112 landmark template used by OpenCV.
const TEMPLATE: [[f64; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];
/// OpenCV hardcodes this rather than computing the template mean.
const TEMPLATE_MEAN: [f64; 2] = [56.0262, 71.9008];

pub struct SFace {
    session: Session,
}

impl SFace {
    pub fn new(env: &Environment, model_path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            session: super::build_session(env, model_path)?,
        })
    }

    /// 128-d embedding per face, unnormalized like OpenCV's output.
    pub fn embed(&mut self, img: &RgbFrame, faces: &[Face]) -> anyhow::Result<Vec<Vec<f32>>> {
        let plane = ALIGNED_SIZE * ALIGNED_SIZE;
        let mut embeddings = Vec::with_capacity(faces.len());
        for batch in faces.chunks(BATCH) {
            // RGB, scale 1, no mean subtraction, NCHW.
            let mut input = vec![0f32; batch.len() * 3 * plane];
            for (face, dst) in batch.iter().zip(input.chunks_exact_mut(3 * plane)) {
                let aligned = align_crop(img, &face.landmarks);
                let (r, gb) = dst.split_at_mut(plane);
                let (g, b) = gb.split_at_mut(plane);
                for (i, px) in aligned.as_chunks::<3>().0.iter().enumerate() {
                    r[i] = px[0] as f32;
                    g[i] = px[1] as f32;
                    b[i] = px[2] as f32;
                }
            }
            let shape = [batch.len(), 3, ALIGNED_SIZE, ALIGNED_SIZE];
            let outputs = self.session.run(ort::inputs![Tensor::from_array((shape, input))?])?;
            let (_, features) = outputs[0].try_extract_tensor::<f32>()?;
            let dim = features.len() / batch.len();
            ensure!(
                dim > 0 && dim * batch.len() == features.len(),
                "SFace returned {} values for {} faces",
                features.len(),
                batch.len()
            );
            embeddings.extend(features.chunks_exact(dim).map(<[f32]>::to_vec));
        }
        Ok(embeddings)
    }
}

/// Warps the face to the 112x112 template, returning interleaved RGB pixels.
fn align_crop(img: &RgbFrame, landmarks: &[[f32; 2]; 5]) -> Vec<u8> {
    let m = similarity_transform(landmarks);
    warp_affine(img, &invert_affine(&m), ALIGNED_SIZE, ALIGNED_SIZE)
}

/// Least-squares similarity transform (Umeyama, rotation + uniform scale +
/// translation) mapping `src` landmarks onto the template, as a 2x3 matrix.
/// Matches OpenCV's `getSimilarityTransformMatrix`, using the 2-D closed form
/// for the rotation instead of an explicit SVD.
fn similarity_transform(src: &[[f32; 2]; 5]) -> [[f64; 3]; 2] {
    let n = src.len() as f64;
    let src_mean = [
        src.iter().map(|p| p[0] as f64).sum::<f64>() / n,
        src.iter().map(|p| p[1] as f64).sum::<f64>() / n,
    ];

    // Cross-covariance A = mean(dst_i * src_i^T) and source variance.
    let (mut a00, mut a01, mut a10, mut a11, mut var) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (s, d) in src.iter().zip(TEMPLATE.iter()) {
        let sx = s[0] as f64 - src_mean[0];
        let sy = s[1] as f64 - src_mean[1];
        let dx = d[0] - TEMPLATE_MEAN[0];
        let dy = d[1] - TEMPLATE_MEAN[1];
        a00 += dx * sx;
        a01 += dx * sy;
        a10 += dy * sx;
        a11 += dy * sy;
        var += sx * sx + sy * sy;
    }
    let (a00, a01, a10, a11, var) = (a00 / n, a01 / n, a10 / n, a11 / n, var / n);

    // The optimal proper rotation has angle atan2(A10 - A01, A00 + A11) and
    // trace(D * S) = |(A00 + A11, A10 - A01)|.
    let a = a00 + a11;
    let b = a10 - a01;
    let norm = a.hypot(b);
    let (cos, sin) = if norm > 0.0 { (a / norm, b / norm) } else { (1.0, 0.0) };
    let scale = if var > 0.0 { norm / var } else { 1.0 };

    let r00 = scale * cos;
    let r01 = -scale * sin;
    let r10 = scale * sin;
    let r11 = scale * cos;
    [
        [r00, r01, TEMPLATE_MEAN[0] - (r00 * src_mean[0] + r01 * src_mean[1])],
        [r10, r11, TEMPLATE_MEAN[1] - (r10 * src_mean[0] + r11 * src_mean[1])],
    ]
}

fn invert_affine(m: &[[f64; 3]; 2]) -> [[f64; 3]; 2] {
    let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    let det = if det != 0.0 { 1.0 / det } else { 0.0 };
    let a11 = m[1][1] * det;
    let a22 = m[0][0] * det;
    let a12 = -m[0][1] * det;
    let a21 = -m[1][0] * det;
    [
        [a11, a12, -a11 * m[0][2] - a12 * m[1][2]],
        [a21, a22, -a21 * m[0][2] - a22 * m[1][2]],
    ]
}

/// Bilinear `warpAffine` with a zero constant border, where `inv` maps
/// destination pixels to source coordinates. Source coordinates are
/// quantized to 1/32 pixel like OpenCV's fixed-point implementation.
fn warp_affine(img: &RgbFrame, inv: &[[f64; 3]; 2], out_w: usize, out_h: usize) -> Vec<u8> {
    const AB_SCALE: f64 = 1024.0;
    const ROUND_DELTA: i64 = 16;

    let fetch = |x: i64, y: i64, ch: usize| -> f32 {
        if x < 0 || y < 0 || x >= img.width as i64 || y >= img.height as i64 {
            0.0
        } else {
            img.data[(y as usize * img.width + x as usize) * 3 + ch] as f32
        }
    };

    let mut out = vec![0u8; out_w * out_h * 3];
    for dy in 0..out_h {
        let y = dy as f64;
        let x0 = ((inv[0][1] * y + inv[0][2]) * AB_SCALE).round_ties_even() as i64 + ROUND_DELTA;
        let y0 = ((inv[1][1] * y + inv[1][2]) * AB_SCALE).round_ties_even() as i64 + ROUND_DELTA;
        for dx in 0..out_w {
            let x = dx as f64;
            let fx = (x0 + (inv[0][0] * x * AB_SCALE).round_ties_even() as i64) >> 5;
            let fy = (y0 + (inv[1][0] * x * AB_SCALE).round_ties_even() as i64) >> 5;
            let (sx, sy) = (fx >> 5, fy >> 5);
            let ax = (fx & 31) as f32 / 32.0;
            let ay = (fy & 31) as f32 / 32.0;
            let w00 = (1.0 - ax) * (1.0 - ay);
            let w01 = ax * (1.0 - ay);
            let w10 = (1.0 - ax) * ay;
            let w11 = ax * ay;
            for ch in 0..3 {
                let v = fetch(sx, sy, ch) * w00
                    + fetch(sx + 1, sy, ch) * w01
                    + fetch(sx, sy + 1, ch) * w10
                    + fetch(sx + 1, sy + 1, ch) * w11;
                out[(dy * out_w + dx) * 3 + ch] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(m: &[[f64; 3]; 2], p: [f64; 2]) -> [f64; 2] {
        [
            m[0][0] * p[0] + m[0][1] * p[1] + m[0][2],
            m[1][0] * p[0] + m[1][1] * p[1] + m[1][2],
        ]
    }

    #[test]
    fn recovers_known_similarity_transform() {
        // Template rotated by 30 degrees, scaled 2.5x and shifted.
        let (s, t) = (2.5f64, 30f64.to_radians());
        let src: [[f32; 2]; 5] = TEMPLATE.map(|[x, y]| {
            [
                (s * (t.cos() * x - t.sin() * y) + 400.0) as f32,
                (s * (t.sin() * x + t.cos() * y) + 120.0) as f32,
            ]
        });
        let m = similarity_transform(&src);
        for (p, d) in src.iter().zip(TEMPLATE.iter()) {
            let mapped = apply(&m, [p[0] as f64, p[1] as f64]);
            // TEMPLATE_MEAN differs slightly from the true template mean.
            assert!((mapped[0] - d[0]).abs() < 0.05, "{mapped:?} vs {d:?}");
            assert!((mapped[1] - d[1]).abs() < 0.05, "{mapped:?} vs {d:?}");
        }
    }

    #[test]
    fn inverse_undoes_transform() {
        let m = [[1.2, -0.4, 10.0], [0.4, 1.2, -5.0]];
        let inv = invert_affine(&m);
        let p = apply(&inv, apply(&m, [3.0, 7.0]));
        assert!((p[0] - 3.0).abs() < 1e-9 && (p[1] - 7.0).abs() < 1e-9);
    }

    #[test]
    fn identity_warp_copies_pixels() {
        let img = RgbFrame {
            width: 4,
            height: 3,
            data: (0..36).map(|v| v as u8 * 7).collect(),
        };
        let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        assert_eq!(warp_affine(&img, &identity, 4, 3), img.data);
    }
}
