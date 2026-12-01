//! Ayudas para fijar propiedades de los efectos de Direct2D (la API recibe bytes crudos).

use windows::Win32::Graphics::Direct2D::*;
use windows::core::Result;

fn set_raw<T: Copy>(effect: &ID2D1Effect, index: u32, kind: D2D1_PROPERTY_TYPE, value: &T) -> Result<()> {
    let bytes =
        unsafe { std::slice::from_raw_parts(value as *const T as *const u8, std::mem::size_of::<T>()) };
    unsafe { effect.SetValue(index, kind, bytes) }
}

pub fn set_f32(effect: &ID2D1Effect, index: u32, v: f32) -> Result<()> {
    set_raw(effect, index, D2D1_PROPERTY_TYPE_FLOAT, &v)
}

pub fn set_enum(effect: &ID2D1Effect, index: u32, v: i32) -> Result<()> {
    set_raw(effect, index, D2D1_PROPERTY_TYPE_ENUM, &(v as u32))
}

pub fn set_bool(effect: &ID2D1Effect, index: u32, v: bool) -> Result<()> {
    set_raw(effect, index, D2D1_PROPERTY_TYPE_BOOL, &(v as i32))
}

pub fn set_vec4(effect: &ID2D1Effect, index: u32, v: [f32; 4]) -> Result<()> {
    set_raw(effect, index, D2D1_PROPERTY_TYPE_VECTOR4, &v)
}

/// Matriz afín 3×2 como la espera D2D: [m11, m12, m21, m22, dx, dy].
pub fn set_matrix3x2(effect: &ID2D1Effect, index: u32, m: [f32; 6]) -> Result<()> {
    set_raw(effect, index, D2D1_PROPERTY_TYPE_MATRIX_3X2, &m)
}

/// Matriz de color 5×4 por filas: fila = canal de entrada (R, G, B, A, constante), columna = canal de salida.
pub fn set_matrix5x4(effect: &ID2D1Effect, index: u32, m: [f32; 20]) -> Result<()> {
    set_raw(effect, index, D2D1_PROPERTY_TYPE_MATRIX_5X4, &m)
}

/// Matriz de saturación (s = 1 sin cambios, > 1 colores más vivos) con aclarado aditivo `lift`.
/// Coeficientes de luminancia Rec. 709, los mismos de `feColorMatrix type="saturate"` de SVG.
pub fn saturation_matrix(s: f32, lift: f32) -> [f32; 20] {
    let (r, g, b) = (0.2126, 0.7152, 0.0722);
    [
        r + (1.0 - r) * s, r - r * s,         r - r * s,         0.0,
        g - g * s,         g + (1.0 - g) * s, g - g * s,         0.0,
        b - b * s,         b - b * s,         b + (1.0 - b) * s, 0.0,
        0.0,               0.0,               0.0,               1.0,
        lift,              lift,              lift,              0.0,
    ]
}

/// Deja solo el canal `channel` (0 = R, 1 = G, 2 = B) y un tercio del alfa: sumando las tres pasadas
/// (premultiplicadas, sin des-premultiplicar) se recupera la imagen completa.
pub fn channel_matrix(channel: usize) -> [f32; 20] {
    let mut m = [0.0; 20];
    m[channel * 4 + channel] = 1.0;
    m[3 * 4 + 3] = 1.0 / 3.0;
    m
}

pub fn set_raw_vec2(effect: &ID2D1Effect, index: u32, v: [f32; 2]) -> Result<()> {
    set_raw(effect, index, D2D1_PROPERTY_TYPE_VECTOR2, &v)
}
