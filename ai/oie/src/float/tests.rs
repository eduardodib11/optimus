//! Cada nível contra o escalar, e o escalar contra a conta em `f64`.

use super::*;
use crate::Level;
use crate::kernels::tests::{Lcg, levels, scalar, weights_at};
use crate::quant::f16_to_f32;

/// Tolerância dos níveis SIMD contra o escalar (ADR 0084, item 2), relativa
/// ao valor ou, nas somas, à soma dos módulos das parcelas: oito vezes a
/// precisão do `f32`.
const TOLERANCE: f64 = 1.0e-6;

/// Tamanhos com e sem resto, dos laços de 32, de 8 e só de resto.
const SIZES: [usize; 9] = [1, 7, 8, 9, 31, 32, 33, 64, 1023];

#[track_caller]
fn near(got: f32, want: f64, size: f64, tolerance: f64) {
    let err = (f64::from(got) - want).abs();
    assert!(err <= size * tolerance, "{got} contra {want}: {err:e}");
}

/// Compara vetores valor a valor, com o erro relativo a cada um.
#[track_caller]
fn near_all(got: &[f32], want: impl Iterator<Item = f64>, tolerance: f64) {
    let mut n = 0;
    for (&g, w) in got.iter().zip(want) {
        near(g, w, w.abs() + 1.0e-30, tolerance);
        n += 1;
    }
    assert_eq!(n, got.len());
}

/// Roda `f` no escalar, conferido contra `exact`, e nos outros níveis,
/// conferidos contra o escalar.
fn compare(exact: &[f64], tolerance: f64, f: impl Fn(Kernels) -> Vec<f32>) {
    let want = f(scalar());
    near_all(&want, exact.iter().copied(), tolerance);
    for k in levels() {
        let got = f(k);
        near_all(&got, want.iter().map(|&v| f64::from(v)), TOLERANCE);
        if k.level() == Level::Sse2 {
            let bits = |v: &[f32]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&got), bits(&want), "SSE2 faz as contas do escalar");
        }
    }
}

fn halves(x: &[f32]) -> Vec<u8> {
    let mut out = vec![0; x.len() * 2];
    store_f16(x, &mut out).unwrap();
    out
}

fn bhalves(x: &[f32]) -> Vec<u8> {
    x.iter()
        .flat_map(|v| [v.to_le_bytes()[2], v.to_le_bytes()[3]])
        .collect()
}

/// Os valores de `x` depois de guardados em `F16` ou em `BF16`.
fn through_f16(x: &[f32]) -> Vec<f32> {
    x.iter().map(|&v| f16_to_f32(f32_to_f16(v))).collect()
}

fn through_bf16(x: &[f32]) -> Vec<f32> {
    x.iter()
        .map(|v| f32::from_bits(v.to_bits() & 0xffff_0000))
        .collect()
}

fn product(a: &[f32], b: &[f32]) -> (f64, f64) {
    let terms = a.iter().zip(b).map(|(&a, &b)| f64::from(a) * f64::from(b));
    terms.fold((0.0, 0.0), |(s, m), t| (s + t, m + t.abs()))
}

#[test]
fn produtos_escalares() {
    let mut rng = Lcg(1);
    for n in SIZES {
        let (a, b) = (rng.vec(n), rng.vec(n));
        let run = |k: Kernels| {
            let mut out = [0.0; 3];
            out[0] = k.dot(&a, &b).unwrap();
            k.mul_f16(&halves(&a), &b, &mut out[1..2]).unwrap();
            k.mul_bf16(&bhalves(&a), &b, &mut out[2..]).unwrap();
            out
        };
        let reference = run(scalar());
        let stored = [a.clone(), through_f16(&a), through_bf16(&a)];
        for (got, a) in reference.iter().zip(&stored) {
            let (sum, size) = product(a, &b);
            near(*got, sum, size, 2.0e-6);
        }
        for k in levels() {
            for ((got, want), a) in run(k).iter().zip(reference).zip(&stored) {
                near(*got, f64::from(want), product(a, &b).1, TOLERANCE);
            }
        }
    }
}

/// Matriz `F16` de várias linhas igual a uma linha de cada vez.
#[test]
fn linhas_f16_independentes() {
    let mut rng = Lcg(2);
    let (rows, x) = (halves(&rng.vec(5 * 41)), rng.vec(41));
    for k in levels() {
        let mut all = [0.0; 5];
        k.mul_f16(&rows, &x, &mut all).unwrap();
        for (row, want) in rows.chunks(82).zip(all) {
            let mut one = [0.0];
            k.mul_f16(row, &x, &mut one).unwrap();
            assert_eq!(one[0].to_bits(), want.to_bits());
        }
    }
}

#[test]
fn soma_escalada_produto_e_escala() {
    let mut rng = Lcg(3);
    for n in SIZES {
        // Sem sinais trocados, para o erro relativo valer na soma.
        let y: Vec<f32> = rng.vec(n).iter().map(|v| v.abs() + 0.1).collect();
        let x: Vec<f32> = rng.vec(n).iter().map(|v| v.abs()).collect();
        let with = |x: &[f32], f: &dyn Fn(f64, f64) -> f64| -> Vec<f64> {
            let pairs = y.iter().zip(x);
            pairs
                .map(|(&y, &x)| f(f64::from(y), f64::from(x)))
                .collect()
        };
        let check = |exact: Vec<f64>, tolerance: f64, f: &dyn Fn(Kernels, &mut [f32])| {
            compare(&exact, tolerance, |k| {
                let mut y = y.clone();
                f(k, &mut y);
                y
            });
        };
        let sum = |y: f64, x: f64| y + 0.75 * x;
        check(with(&x, &sum), 2.0e-7, &|k, y| k.axpy(y, 0.75, &x).unwrap());
        check(with(&through_f16(&x), &sum), 2.0e-7, &|k, y| {
            k.axpy_f16(y, 0.75, &halves(&x)).unwrap();
        });
        check(with(&x, &|y, x| y * x), 1.0e-7, &|k, y| {
            k.mul_assign(y, &x).unwrap();
        });
        check(with(&x, &|y, _| y * 1.5), 1.0e-7, &|k, y| k.scale(y, 1.5));
    }
}

#[test]
fn rotacao_e_a_do_numero_complexo() {
    let mut rng = Lcg(4);
    for n in [2, 6, 8, 14, 64] {
        let x = rng.vec(n);
        let turn: Vec<f32> = (0..n / 2)
            .flat_map(|_| {
                let (sin, cos) = (rng.unit() * 3.0).sin_cos();
                [cos, sin]
            })
            .collect();
        let mut want = x.clone();
        scalar().rotate(&mut want, &turn).unwrap();
        for (i, (w, t)) in want.chunks(2).zip(turn.chunks(2)).enumerate() {
            let [re, im, cos, sin] = [x[2 * i], x[2 * i + 1], t[0], t[1]].map(f64::from);
            near(w[0], re * cos - im * sin, 1.0, 2.0e-7);
            near(w[1], im * cos + re * sin, 1.0, 2.0e-7);
        }
        for k in levels() {
            let mut got = x.clone();
            k.rotate(&mut got, &turn).unwrap();
            for (g, w) in got.iter().zip(&want) {
                near(*g, f64::from(*w), 1.0, TOLERANCE);
            }
        }
    }
}

#[test]
fn silu_na_faixa_toda() {
    let x: Vec<f32> = (-4000..=4000i16).map(|i| f32::from(i) / 50.0).collect();
    let exact: Vec<f64> = x
        .iter()
        .map(|&x| f64::from(x) / (1.0 + (-f64::from(x)).exp()))
        .collect();
    compare(&exact, 1.0e-6, |k| {
        let mut x = x.clone();
        k.silu(&mut x);
        x
    });
    for k in levels() {
        // Longe de zero: nada de infinito nem NaN.
        let mut far = [-1.0e30, -200.0, 200.0, 1.0e30];
        k.silu(&mut far);
        assert!(far[0].abs() < 1.0e-6 && far[1].abs() < 1.0e-30, "{far:?}");
        assert_eq!(far[2..], [200.0, 1.0e30]);
    }
}

#[test]
fn softmax_soma_um_e_zera_os_mascarados() {
    let mut rng = Lcg(6);
    for n in SIZES {
        let x: Vec<f32> = rng.vec(n).iter().map(|v| v * 20.0 + 300.0).collect();
        let sum: f64 = x.iter().map(|&x| (f64::from(x) - 300.0).exp()).sum();
        let exact: Vec<f64> = x
            .iter()
            .map(|&x| (f64::from(x) - 300.0).exp() / sum)
            .collect();
        compare(&exact, 4.0e-6, |k| {
            let mut x = x.clone();
            k.softmax(&mut x);
            x
        });
    }
    for k in levels() {
        let mut x = [f32::NEG_INFINITY; 21];
        (x[3], x[20]) = (5.0, 5.0);
        k.softmax(&mut x);
        for (i, p) in x.into_iter().enumerate() {
            let want: f32 = if i == 3 || i == 20 { 0.5 } else { 0.0 };
            assert_eq!(p.to_bits(), want.to_bits(), "{i} {:?}", k.level());
        }
        for bad in [f32::NAN, f32::INFINITY] {
            let mut x = [1.0; 13];
            x[4] = bad;
            k.softmax(&mut x);
            assert!(x.iter().any(|p| p.is_nan()), "{x:?}");
        }
        k.softmax(&mut []);
    }
}

#[test]
#[allow(clippy::cast_precision_loss, reason = "tamanhos pequenos")]
fn norma_rms() {
    let mut rng = Lcg(8);
    for n in SIZES {
        let x = rng.vec(n);
        let mean = product(&x, &x).0 / n as f64;
        let exact: Vec<f64> = x
            .iter()
            .map(|&x| f64::from(x) / (mean + 1.0e-5).sqrt())
            .collect();
        compare(&exact, 2.0e-6, |k| {
            let mut x = x.clone();
            k.rms_norm(&mut x, 1.0e-5);
            x
        });
    }
}

#[test]
fn tamanhos_diferentes_sao_recusados() {
    let k = Kernels::detect();
    let (mut y, x) = ([0.0; 3], [0.0; 4]);
    assert_eq!(k.dot(&y, &x), Err(ShapeError));
    assert_eq!(k.axpy(&mut y, 1.0, &x), Err(ShapeError));
    assert_eq!(k.axpy_f16(&mut y, 1.0, &[0; 5]), Err(ShapeError));
    assert_eq!(k.mul_assign(&mut y, &x), Err(ShapeError));
    assert_eq!(k.rotate(&mut y, &x), Err(ShapeError));
    assert_eq!(k.rotate(&mut y, &x[..3]), Err(ShapeError));
    assert_eq!(k.mul_f16(&[0; 23], &x, &mut y), Err(ShapeError));
    assert_eq!(k.mul_bf16(&[], &[], &mut y), Err(ShapeError));
    assert_eq!(store_f16(&x, &mut [0; 7]), Err(ShapeError));
}

/// Blocos `Q8_0` com as escalas no lugar e inteiros ao acaso.
#[test]
fn soma_escalada_de_q8_0() {
    let mut rng = Lcg(9);
    for blocks in [1, 2, 4, 7] {
        let x = weights_at(5, blocks, 34, 0, 1);
        let y: Vec<f32> = rng.vec(32 * blocks);
        let values: Vec<f64> = x
            .chunks(34)
            .flat_map(|b| {
                let d = f64::from(f16_to_f32(u16::from_le_bytes([b[0], b[1]])));
                b[2..].iter().map(move |&q| d * f64::from(q.cast_signed()))
            })
            .collect();
        let exact: Vec<f64> = y
            .iter()
            .zip(&values)
            .map(|(&y, &x)| f64::from(y) + 0.75 * x)
            .collect();
        compare_abs(&exact, &|k, out| k.axpy_q80(out, 0.75, &x).unwrap(), &y);
    }
    let k = Kernels::detect();
    assert_eq!(k.axpy_q80(&mut [0.0; 33], 1.0, &[0; 34]), Err(ShapeError));
    assert_eq!(k.axpy_q80(&mut [0.0; 32], 1.0, &[0; 33]), Err(ShapeError));
    assert_eq!(k.axpy_q80(&mut [0.0; 64], 1.0, &[0; 34]), Err(ShapeError));
}

/// Como [`compare`], com o erro medido sobre as parcelas: a soma pode dar
/// perto de zero.
fn compare_abs(exact: &[f64], f: &dyn Fn(Kernels, &mut [f32]), y: &[f32]) {
    let run = |k: Kernels| {
        let mut out = y.to_vec();
        f(k, &mut out);
        out
    };
    let want = run(scalar());
    for (i, (&w, &e)) in want.iter().zip(exact).enumerate() {
        near(w, e, f64::from(y[i]).abs() + e.abs() + 1.0, 2.0e-7);
    }
    for k in levels() {
        let got = run(k);
        for (&g, &w) in got.iter().zip(&want) {
            near(g, f64::from(w), f64::from(w).abs() + 1.0, TOLERANCE);
        }
        if k.level() == Level::Sse2 {
            assert!(
                got.iter()
                    .zip(&want)
                    .all(|(g, w)| g.to_bits() == w.to_bits())
            );
        }
    }
}
