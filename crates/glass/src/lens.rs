//! Óptica del material, en Rust puro (sin Windows) para poder probarla con `cargo test`.
//!
//! Modelo físico: la pieza es una losa de vidrio (índice de refracción `ior`) cuyo borde, visto de
//! perfil, es un cuarto de círculo convexo de ancho `bezel`. Un rayo que mira la pantalla de frente
//! atraviesa la superficie inclinada del borde y, por la ley de Snell, se desvía hacia el centro: cada
//! punto del bisel muestra el fondo que está un poco más adentro. En la zona plana no hay desvío.
//!
//! Para el arco circular la inclinación tiene una forma cerrada sencilla: si `u` es la distancia
//! normalizada al centro del arco (1 en el canto, 0 donde empieza la zona plana), el ángulo de la
//! superficie cumple `sin(α) = u`.
//!
//! Salidas:
//! - [`displacement_map`]: campo de desplazamiento listo para el efecto DisplacementMap de Direct2D;
//! - [`rim_mask`]: brillo especular del borde (luz direccional + reflejo del lado opuesto);
//! - [`coverage_mask`]: silueta con antialias (para la sombra).

/// Distancia con signo al borde de un rectángulo redondeado centrado en el origen (negativa dentro)
/// y la normal exterior aproximada en ese punto.
pub fn rounded_rect_sdf(x: f32, y: f32, half_w: f32, half_h: f32, radius: f32) -> (f32, [f32; 2]) {
    let r = radius.min(half_w).min(half_h).max(0.0);
    let qx = x.abs() - (half_w - r);
    let qy = y.abs() - (half_h - r);
    let (d, nx, ny) = if qx > 0.0 && qy > 0.0 {
        let len = (qx * qx + qy * qy).sqrt();
        (len - r, qx / len, qy / len)
    } else if qx > qy {
        (qx - r, 1.0, 0.0)
    } else {
        (qy - r, 0.0, 1.0)
    };
    (d, [nx * x.signum(), ny * y.signum()])
}

/// Desvío lateral (sin normalizar) de un rayo frontal en el bisel; `t` = 0 en el canto, 1 en la zona plana.
fn raw_bend(t: f32, ior: f32) -> f32 {
    let u = (1.0 - t).clamp(0.0, 1.0);
    let tilt = u.asin(); // inclinación de la superficie del arco
    let inside = (tilt.sin() / ior).asin(); // ángulo del rayo ya dentro del vidrio
    (tilt - inside).tan()
}

/// Desvío normalizado a 0..1 (1 en el canto).
pub fn bend(t: f32, ior: f32) -> f32 {
    if t >= 1.0 {
        return 0.0;
    }
    raw_bend(t.max(0.0), ior) / raw_bend(0.0, ior)
}

/// Parámetros de la lente del borde, en píxeles físicos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    /// Ancho de la franja curva del borde.
    pub bezel: f32,
    /// Desplazamiento máximo (en el canto).
    pub max_shift: f32,
    /// Índice de refracción (vidrio común ≈ 1,5).
    pub ior: f32,
}

/// Campo de desplazamiento codificado como lo lee el efecto DisplacementMap de Direct2D:
/// `salida(x, y) = entrada(x + scale·(R − 0,5), y + scale·(G − 0,5))`. RGBA premultiplicado con A = 1.
pub struct DisplacementField {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub rgba: Vec<[f32; 4]>,
}

impl DisplacementField {
    /// Desplazamiento decodificado (en píxeles) del píxel (x, y).
    pub fn shift_at(&self, x: u32, y: u32) -> [f32; 2] {
        let p = self.rgba[(y * self.width + x) as usize];
        [(p[0] - 0.5) * self.scale, (p[1] - 0.5) * self.scale]
    }
}

/// Escala con la que se codifica el desplazamiento (margen para que R y G queden dentro de 0..1).
pub fn encode_scale(lens: &Lens) -> f32 {
    2.0 * lens.max_shift.max(0.5) + 2.0
}

pub fn displacement_map(width: u32, height: u32, radius: f32, lens: &Lens) -> DisplacementField {
    let scale = encode_scale(lens);
    let (hw, hh) = (width as f32 / 2.0, height as f32 / 2.0);
    let bezel = lens.bezel.max(1.0);

    // tabla del perfil: evita 4 funciones trigonométricas por píxel
    const N: usize = 512;
    let table: Vec<f32> = (0..=N).map(|i| bend(i as f32 / N as f32, lens.ior)).collect();
    let profile = |t: f32| -> f32 {
        if t >= 1.0 {
            return 0.0;
        }
        let f = t.max(0.0) * N as f32;
        let i = (f as usize).min(N - 1);
        table[i] + (table[i + 1] - table[i]) * (f - i as f32)
    };

    let mut rgba = Vec::with_capacity((width * height) as usize);
    for j in 0..height {
        for i in 0..width {
            let x = i as f32 + 0.5 - hw;
            let y = j as f32 + 0.5 - hh;
            let (d, n) = rounded_rect_sdf(x, y, hw, hh, radius);
            let depth = -d; // cuánto adentro de la pieza
            let (mut dx, mut dy) = (0.0, 0.0);
            if depth > 0.0 {
                let shift = lens.max_shift * profile(depth / bezel);
                // el rayo se dobla hacia el centro: leer el fondo hacia adentro (contra la normal exterior)
                dx = -n[0] * shift;
                dy = -n[1] * shift;
            }
            rgba.push([0.5 + dx / scale, 0.5 + dy / scale, 0.0, 1.0]);
        }
    }
    DisplacementField { width, height, scale, rgba }
}

/// Máscara de un canal (alfa 0..1) del tamaño de la pieza.
pub struct Mask {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<f32>,
}

/// Silueta de la pieza con antialias de 1 px.
pub fn coverage_mask(width: u32, height: u32, radius: f32) -> Mask {
    let (hw, hh) = (width as f32 / 2.0, height as f32 / 2.0);
    let mut alpha = Vec::with_capacity((width * height) as usize);
    for j in 0..height {
        for i in 0..width {
            let (d, _) = rounded_rect_sdf(i as f32 + 0.5 - hw, j as f32 + 0.5 - hh, hw, hh, radius);
            alpha.push((0.5 - d).clamp(0.0, 1.0));
        }
    }
    Mask { width, height, alpha }
}

/// Brillo del borde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rim {
    /// Dirección hacia la que viaja la luz (de la fuente a la pieza), no hace falta normalizarla.
    /// (0.35, 1.0) = luz que viene de arriba, un poco desde la izquierda.
    pub light: [f32; 2],
    /// Escala de píxeles (DPI / 96): el filo mide ~1 px lógico.
    pub px: f32,
    /// Hasta dónde entra el resplandor suave, en píxeles físicos.
    pub glow: f32,
    /// Intensidad general (0..1).
    pub strength: f32,
}

pub fn rim_mask(width: u32, height: u32, radius: f32, rim: &Rim) -> Mask {
    let (hw, hh) = (width as f32 / 2.0, height as f32 / 2.0);
    let len = (rim.light[0] * rim.light[0] + rim.light[1] * rim.light[1]).sqrt().max(1e-6);
    let (lx, ly) = (rim.light[0] / len, rim.light[1] / len);
    let line_w = 0.9 * rim.px.max(0.5);
    let glow = rim.glow.max(1.0);
    let mut alpha = Vec::with_capacity((width * height) as usize);
    for j in 0..height {
        for i in 0..width {
            let (d, n) = rounded_rect_sdf(i as f32 + 0.5 - hw, j as f32 + 0.5 - hh, hw, hh, radius);
            let coverage = (0.5 - d).clamp(0.0, 1.0);
            let depth = (-d).max(0.0);
            if coverage <= 0.0 || depth > glow + 2.0 * line_w {
                alpha.push(0.0);
                continue;
            }
            // filo nítido en el canto + resplandor que cae rápido hacia adentro
            let line = (-(depth / line_w).powi(2)).exp();
            let soft = (1.0 - depth / glow).max(0.0).powi(3);
            // la cara que mira a la luz brilla; la opuesta devuelve un reflejo más débil
            let facing = -(n[0] * lx + n[1] * ly);
            let lit = facing.max(0.0).powf(1.6);
            let back = (-facing).max(0.0).powf(1.6) * 0.55;
            let light = 0.22 + 0.78 * lit + back;
            let a = coverage * (0.85 * line + 0.30 * soft) * light * rim.strength;
            alpha.push(a.clamp(0.0, 1.0));
        }
    }
    Mask { width, height, alpha }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENS: Lens = Lens { bezel: 20.0, max_shift: 24.0, ior: 1.5 };

    #[test]
    fn sdf_signs() {
        assert!(rounded_rect_sdf(0.0, 0.0, 50.0, 20.0, 10.0).0 < 0.0);
        assert!(rounded_rect_sdf(60.0, 0.0, 50.0, 20.0, 10.0).0 > 0.0);
        // esquina redondeada: el vértice del rectángulo queda fuera
        assert!(rounded_rect_sdf(49.9, 19.9, 50.0, 20.0, 10.0).0 > 0.0);
        let (d, n) = rounded_rect_sdf(-49.0, 0.0, 50.0, 20.0, 10.0);
        assert!((d + 1.0).abs() < 1e-4);
        assert_eq!(n, [-1.0, 0.0]);
    }

    #[test]
    fn bend_profile_is_monotonic_from_edge_to_flat() {
        assert!((bend(0.0, 1.5) - 1.0).abs() < 1e-6);
        assert_eq!(bend(1.0, 1.5), 0.0);
        let mut prev = f32::MAX;
        for i in 0..=100 {
            let b = bend(i as f32 / 100.0, 1.5);
            assert!(b <= prev + 1e-6, "no decrece en t={}", i);
            prev = b;
        }
        // cae rápido: a mitad del bisel queda bastante menos de la mitad
        assert!(bend(0.5, 1.5) < 0.3);
    }

    #[test]
    fn center_has_no_shift_and_edges_pull_inward() {
        let f = displacement_map(200, 80, 30.0, &LENS);
        let c = f.shift_at(100, 40);
        assert!(c[0].abs() < 1e-3 && c[1].abs() < 1e-3);
        let left = f.shift_at(0, 40); // borde izquierdo: lee hacia la derecha
        assert!(left[0] > 10.0 && left[1].abs() < 1e-3);
        let top = f.shift_at(100, 0); // borde superior: lee hacia abajo
        assert!(top[1] > 10.0);
        let right = f.shift_at(199, 40);
        assert!(right[0] < -10.0);
    }

    #[test]
    fn encoded_values_stay_in_unit_range() {
        let f = displacement_map(64, 64, 32.0, &LENS);
        for p in &f.rgba {
            assert!((0.0..=1.0).contains(&p[0]) && (0.0..=1.0).contains(&p[1]));
        }
    }

    /// Recorta un mapa alto como lo hace `material::Tall`: mitad superior de arriba, inferior de abajo.
    fn cut<T: Copy>(tall: &[T], w: usize, tall_h: usize, h: usize) -> Vec<T> {
        let top = h / 2;
        let bottom = h - top;
        let mut out = tall[..top * w].to_vec();
        out.extend_from_slice(&tall[(tall_h - bottom) * w..tall_h * w]);
        out
    }

    #[test]
    fn tall_maps_cut_to_any_height_exactly() {
        let (w, tall_h, radius) = (96u32, 300u32, 22.0);
        let rim = Rim { light: [0.35, 1.0], px: 1.0, glow: 5.0, strength: 0.9 };
        let tall_map = displacement_map(w, tall_h, radius, &LENS);
        let tall_rim = rim_mask(w, tall_h, radius, &rim);
        let tall_cov = coverage_mask(w, tall_h, radius);
        for h in [44u32, 45, 60, 61, 77, 128, 299] {
            let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
            let direct = displacement_map(w, h, radius, &LENS);
            let c = cut(&tall_map.rgba, w as usize, tall_h as usize, h as usize);
            assert!(c.iter().zip(&direct.rgba).all(|(a, b)| a.iter().zip(b).all(|(x, y)| close(*x, *y))), "refracción h={h}");
            let direct = rim_mask(w, h, radius, &rim);
            let c = cut(&tall_rim.alpha, w as usize, tall_h as usize, h as usize);
            assert!(c.iter().zip(&direct.alpha).all(|(a, b)| close(*a, *b)), "brillo h={h}");
            let direct = coverage_mask(w, h, radius);
            let c = cut(&tall_cov.alpha, w as usize, tall_h as usize, h as usize);
            assert!(c.iter().zip(&direct.alpha).all(|(a, b)| close(*a, *b)), "silueta h={h}");
        }
    }

    #[test]
    fn rim_is_brighter_on_lit_side() {
        let rim = Rim { light: [0.0, 1.0], px: 1.0, glow: 6.0, strength: 1.0 };
        let m = rim_mask(100, 60, 20.0, &rim);
        let top = m.alpha[50]; // fila 0, columna 50: mira hacia la luz (que viene de arriba)
        let side = m.alpha[30 * 100]; // borde izquierdo, a media altura
        let center = m.alpha[30 * 100 + 50];
        assert!(top > side, "arriba {top} vs lado {side}");
        assert_eq!(center, 0.0);
    }
}
