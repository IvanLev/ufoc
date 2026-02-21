// foc.rs

/// Clarke transform: 3-phase currents → 2-phase stationary frame
/// Assumes i_a + i_b + i_c = 0
#[inline]
pub fn clarke(i_a: f32, i_b: f32, i_c: f32) -> (f32, f32) {
    let i_alpha = i_a;
    let i_beta = (i_a + 2.0 * i_b) * (1.0 / libm::sqrtf(3.0));
    (i_alpha, i_beta)
}

/// Park transform: stationary frame → rotating frame
/// theta is the rotor electrical angle in radians
#[inline]
pub fn park(i_alpha: f32, i_beta: f32, theta: f32) -> (f32, f32) {
    let (sin, cos) = libm::sincosf(theta);
    let i_d =  i_alpha * cos + i_beta * sin;
    let i_q = -i_alpha * sin + i_beta * cos;
    (i_d, i_q)
}

/// Inverse Park transform: rotating frame → stationary frame
#[inline]
pub fn inv_park(v_d: f32, v_q: f32, theta: f32) -> (f32, f32) {
    let (sin, cos) = libm::sincosf(theta);
    let v_alpha = v_d * cos - v_q * sin;
    let v_beta  = v_d * sin + v_q * cos;
    (v_alpha, v_beta)
}

/// Inverse Clarke / SVPWM
/// v_alpha, v_beta are in volts normalized to [-1.0, 1.0]
/// Returns duty cycles in u16 full scale (0=0%, 65535=100%)
#[inline]
pub fn svpwm(v_alpha: f32, v_beta: f32) -> (u16, u16, u16) {
    // Determine sector
    let v_ref1 = v_beta;
    let v_ref2 = (-v_beta + libm::sqrtf(3.0) * v_alpha) * 0.5;
    let v_ref3 = (-v_beta - libm::sqrtf(3.0) * v_alpha) * 0.5;

    let sector = match (v_ref1 > 0.0, v_ref2 > 0.0, v_ref3 > 0.0) {
        (true,  false, false) => 1,
        (true,  true,  false) => 2,
        (false, true,  false) => 3,
        (false, true,  true)  => 4,
        (false, false, true)  => 5,
        (true,  false, true)  => 6,
        _ => 1, // fallback
    };

    // Calculate duty cycles per sector
    let (t_a, t_b, t_c) = sector_duties(sector, v_alpha, v_beta);

    // Clamp and convert to u16
    let to_u16 = |x: f32| (x.clamp(0.0, 1.0) * 65535.0) as u16;
    (to_u16(t_a), to_u16(t_b), to_u16(t_c))
}

fn sector_duties(sector: u8, v_alpha: f32, v_beta: f32) -> (f32, f32, f32) {
    let sqrt3 = libm::sqrtf(3.0);

    let x = v_beta;
    let y = ( v_beta + sqrt3 * v_alpha) * 0.5;
    let z = (-v_beta + sqrt3 * v_alpha) * 0.5;

    let (t1, t2) = match sector {
        1 => ( z,  x),
        2 => ( y, -z),
        3 => (-x,  y),
        4 => (-z, -x),
        5 => (-y,  z),
        6 => ( x, -y),
        _ => (0.0, 0.0),
    };

    let t0 = (1.0 - t1 - t2) * 0.5;

    let (t_a, t_b, t_c) = match sector {
        1 => (t0 + t1 + t2, t0 + t2,        t0),
        2 => (t0 + t1,       t0 + t1 + t2,  t0),
        3 => (t0,             t0 + t1 + t2,  t0 + t2),
        4 => (t0,             t0 + t1,        t0 + t1 + t2),
        5 => (t0 + t2,        t0,             t0 + t1 + t2),
        6 => (t0 + t1 + t2,  t0,             t0 + t1),
        _ => (0.5, 0.5, 0.5),
    };

    (t_a, t_b, t_c)
}