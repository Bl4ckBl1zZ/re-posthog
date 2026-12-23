//! The normal, t and chi-squared distributions.

/// The chance of a normal value above `z`.
pub fn normal_above(z: f64) -> f64 {
    0.5 * libm::erfc(z / std::f64::consts::SQRT_2)
}

/// The value that a normal one is below with probability `p`.
pub fn normal_quantile(p: f64) -> f64 {
    if p > 0.5 {
        return -normal_quantile(1.0 - p);
    }
    // The chance falls as fast as the square of the distance grows, so Newton's steps
    // on its logarithm need only a few rounds.
    let mut z = -(-2.0 * p.ln()).sqrt();
    for _ in 0..60 {
        let below = normal_above(-z);
        let density = (-0.5 * z * z).exp() / (2.0 * std::f64::consts::PI).sqrt();
        let step = (below / p).ln() * below / density;
        z -= step;
        if step.abs() < 1e-15 * z.abs().max(1.0) {
            break;
        }
    }
    z
}

/// `ln(gamma(a + 1/2) / gamma(a))`, exact also for large `a`, where the two are too
/// large to subtract.
fn half_step(a: f64) -> f64 {
    if a < 50.0 {
        return libm::lgamma(a + 0.5) - libm::lgamma(a);
    }
    let x = 1.0 / a;
    0.5 * a.ln() - x / 8.0 + x.powi(3) / 192.0 - x.powi(5) / 640.0
}

/// The incomplete beta function by its continued fraction. Quick for
/// `x < (a + 1) / (a + b + 2)`.
fn beta_fraction(a: f64, b: f64, x: f64) -> f64 {
    const TINY: f64 = 1e-300;
    let keep = |value: f64| if value.abs() < TINY { TINY } else { value };
    let mut c = 1.0;
    let mut d = 1.0 / keep(1.0 - (a + b) * x / (a + 1.0));
    let mut result = d;
    for m in 1..100_000 {
        let m = f64::from(m);
        let even = m * (b - m) * x / ((a + 2.0 * m - 1.0) * (a + 2.0 * m));
        let odd = -(a + m) * (a + b + m) * x / ((a + 2.0 * m) * (a + 2.0 * m + 1.0));
        let mut change = 1.0;
        for part in [even, odd] {
            d = 1.0 / keep(1.0 + part * d);
            c = keep(1.0 + part / c);
            change = c * d;
            result *= change;
        }
        if (change - 1.0).abs() < 1e-16 {
            break;
        }
    }
    result
}

/// The chance of a t value above `t`, which is not negative.
pub fn t_above(t: f64, freedom: f64) -> f64 {
    let (a, b) = (freedom / 2.0, 0.5);
    let ratio = t * t / freedom;
    // x is `freedom / (freedom + t²)`, and y is `1 - x`.
    let (x, y) = (1.0 / (1.0 + ratio), ratio / (1.0 + ratio));
    let front = half_step(a) - 0.5 * std::f64::consts::PI.ln() - a * ratio.ln_1p();
    let front = front.exp() * y.sqrt();
    let both = match x < (a + 1.0) / (a + b + 2.0) {
        true => front * beta_fraction(a, b, x) / a,
        false => 1.0 - front * beta_fraction(b, a, y) / b,
    };
    0.5 * both
}

fn t_density(t: f64, freedom: f64) -> f64 {
    let scale = 0.5 * (freedom * std::f64::consts::PI).ln();
    (half_step(freedom / 2.0) - scale - (freedom + 1.0) / 2.0 * (t * t / freedom).ln_1p()).exp()
}

/// The value that a t value exceeds with probability `above`, which is below 1/2.
pub fn t_quantile_above(above: f64, freedom: f64) -> f64 {
    let (mut low, mut high) = (0.0, 1.0);
    while t_above(high, freedom) > above && high < 1e300 {
        low = high;
        high *= 2.0;
    }
    let mut t = 0.5 * (low + high);
    for _ in 0..200 {
        let difference = t_above(t, freedom) - above;
        match difference > 0.0 {
            true => low = t,
            false => high = t,
        }
        let mut next = t + difference / t_density(t, freedom);
        if !(next > low && next < high) {
            next = 0.5 * (low + high);
        }
        let step = (next - t).abs();
        t = next;
        if step <= 1e-15 * t.abs() {
            break;
        }
    }
    t
}

/// The chance of a chi-squared value above `value`.
pub fn chi_squared_above(value: f64, freedom: f64) -> f64 {
    let (a, x) = (freedom / 2.0, value / 2.0);
    if x <= 0.0 {
        return 1.0;
    }
    let front = (a * x.ln() - x - libm::lgamma(a)).exp();
    if x < a + 1.0 {
        let (mut term, mut sum, mut n) = (1.0 / a, 1.0 / a, a);
        while term > sum * 1e-17 {
            n += 1.0;
            term *= x / n;
            sum += term;
        }
        return 1.0 - front * sum;
    }
    let mut b = x + 1.0 - a;
    let mut c = 1e300;
    let mut d = 1.0 / b;
    let mut result = d;
    for i in 1..10_000 {
        let i = f64::from(i);
        let part = -i * (i - a);
        b += 2.0;
        d = 1.0 / (part * d + b);
        c = b + part / c;
        result *= c * d;
        if (c * d - 1.0).abs() < 1e-16 {
            break;
        }
    }
    front * result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(value: f64, expected: f64) {
        let error = (value - expected).abs() / expected.abs();
        assert!(error < 1e-11, "{value} is not {expected}");
    }

    /// From SciPy.
    #[test]
    fn known_values() {
        close(normal_quantile(0.975), 1.959963984540054);
        close(normal_quantile(1e-9), -5.9978070150076865);
        // SciPy itself is only exact to 11 digits here.
        assert!((t_quantile_above(0.025, 1e6) - 1.9599663568141068).abs() < 1e-10);
        close(t_quantile_above(0.005, 30.0), 2.7499956535672254);
        close(t_above(1.0, 1.0), 0.25);
        close(chi_squared_above(16.0, 1.0), 6.334248366623988e-05);
        close(chi_squared_above(20.0 / 3.0, 2.0), 0.035673993347252395);
    }
}
