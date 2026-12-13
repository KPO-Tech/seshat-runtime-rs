//! The financial functions, with the spreadsheet's signs: money paid out is negative, money received positive.
//!
//! A result that is not a finite number is `#NUM!`.

use super::value::ErrorCode;

/// A finite number, or `#NUM!`.
fn finite(number: f64) -> Result<f64, ErrorCode> {
    if number.is_finite() {
        Ok(number)
    } else {
        Err(ErrorCode::Num)
    }
}

/// `1` for a payment at the start of the period, `0` at its end.
fn timing(kind: f64) -> f64 {
    if kind == 0.0 { 0.0 } else { 1.0 }
}

/// The payment of a loan or an annuity (`PMT`).
pub(crate) fn pmt(rate: f64, periods: f64, present: f64, future: f64, kind: f64) -> Result<f64, ErrorCode> {
    if periods == 0.0 {
        return Err(ErrorCode::Num);
    }
    let kind = timing(kind);
    if rate == 0.0 {
        return finite(-(present + future) / periods);
    }
    let growth = (1.0 + rate).powf(periods);
    finite(-(rate * (future + present * growth)) / ((1.0 + rate * kind) * (growth - 1.0)))
}

/// The future value of an investment (`FV`).
pub(crate) fn fv(rate: f64, periods: f64, payment: f64, present: f64, kind: f64) -> Result<f64, ErrorCode> {
    let kind = timing(kind);
    if rate == 0.0 {
        return finite(-(present + payment * periods));
    }
    let growth = (1.0 + rate).powf(periods);
    finite(-(present * growth + payment * (1.0 + rate * kind) * (growth - 1.0) / rate))
}

/// The present value of an investment (`PV`).
pub(crate) fn pv(rate: f64, periods: f64, payment: f64, future: f64, kind: f64) -> Result<f64, ErrorCode> {
    let kind = timing(kind);
    if rate == 0.0 {
        return finite(-(future + payment * periods));
    }
    let growth = (1.0 + rate).powf(periods);
    finite(-(future + payment * (1.0 + rate * kind) * (growth - 1.0) / rate) / growth)
}

/// The number of periods of an investment (`NPER`).
pub(crate) fn nper(rate: f64, payment: f64, present: f64, future: f64, kind: f64) -> Result<f64, ErrorCode> {
    let kind = timing(kind);
    if rate == 0.0 {
        if payment == 0.0 {
            return Err(ErrorCode::Num);
        }
        return finite(-(present + future) / payment);
    }
    let adjusted = payment * (1.0 + rate * kind) / rate;
    let ratio = (adjusted - future) / (adjusted + present);
    if ratio <= 0.0 {
        return Err(ErrorCode::Num);
    }
    finite(ratio.ln() / (1.0 + rate).ln())
}

/// The interest rate per period (`RATE`), by Newton's method.
pub(crate) fn rate(
    periods: f64,
    payment: f64,
    present: f64,
    future: f64,
    kind: f64,
    guess: f64,
) -> Result<f64, ErrorCode> {
    let kind = timing(kind);
    let equation = |r: f64| {
        if r.abs() < 1e-12 {
            present + payment * periods + future
        } else {
            let growth = (1.0 + r).powf(periods);
            present * growth + payment * (1.0 + r * kind) * (growth - 1.0) / r + future
        }
    };
    let mut r = guess;
    for _ in 0..200 {
        let value = equation(r);
        let step = 1e-7_f64.max(r.abs() * 1e-7);
        let slope = (equation(r + step) - value) / step;
        if slope == 0.0 || !slope.is_finite() {
            return Err(ErrorCode::Num);
        }
        let next = r - value / slope;
        if !next.is_finite() || next <= -1.0 {
            return Err(ErrorCode::Num);
        }
        if (next - r).abs() < 1e-12 {
            return Ok(next);
        }
        r = next;
    }
    Err(ErrorCode::Num)
}

/// The net present value of payments at the end of each period, the first after one period (`NPV`).
pub(crate) fn npv(rate: f64, values: &[f64]) -> Result<f64, ErrorCode> {
    if rate <= -1.0 {
        return Err(ErrorCode::Num);
    }
    let mut total = 0.0;
    let mut factor = 1.0;
    for value in values {
        factor *= 1.0 + rate;
        total += value / factor;
    }
    finite(total)
}

/// The rate at which the cash flows (the first at time zero) have a net present value of zero (`IRR`).
pub(crate) fn irr(values: &[f64], guess: f64) -> Result<f64, ErrorCode> {
    if !(values.iter().any(|v| *v > 0.0) && values.iter().any(|v| *v < 0.0)) {
        return Err(ErrorCode::Num);
    }
    let value_at = |r: f64| -> f64 {
        values
            .iter()
            .enumerate()
            .map(|(index, value)| value / (1.0 + r).powi(i32::try_from(index).unwrap_or(i32::MAX)))
            .sum()
    };
    // Newton first, from the guess.
    let mut r = guess;
    for _ in 0..100 {
        let value = value_at(r);
        let step = 1e-7_f64.max(r.abs() * 1e-7);
        let slope = (value_at(r + step) - value) / step;
        if slope == 0.0 || !slope.is_finite() {
            break;
        }
        let next = r - value / slope;
        if !next.is_finite() || next <= -1.0 {
            break;
        }
        if (next - r).abs() < 1e-12 {
            return Ok(next);
        }
        r = next;
    }
    // Then a scan for a change of sign, narrowed by bisection.
    let mut low = -0.99;
    let mut low_value = value_at(low);
    let mut high = low;
    while high < 100.0 {
        high += if high < 1.0 { 0.01 } else { 0.5 };
        let high_value = value_at(high);
        if low_value.is_finite() && high_value.is_finite() && low_value * high_value <= 0.0 {
            let (mut a, mut b) = (low, high);
            for _ in 0..200 {
                let middle = f64::midpoint(a, b);
                if value_at(a) * value_at(middle) <= 0.0 {
                    b = middle;
                } else {
                    a = middle;
                }
            }
            return Ok(f64::midpoint(a, b));
        }
        low = high;
        low_value = high_value;
    }
    Err(ErrorCode::Num)
}

/// The growth rate per period of an investment from `present` to `future` (`RRI`).
pub(crate) fn rri(periods: f64, present: f64, future: f64) -> Result<f64, ErrorCode> {
    if periods <= 0.0 || present == 0.0 {
        return Err(ErrorCode::Num);
    }
    let ratio = future / present;
    if ratio < 0.0 {
        return Err(ErrorCode::Num);
    }
    finite(ratio.powf(1.0 / periods) - 1.0)
}

#[cfg(test)]
mod tests {
    use super::{fv, irr, nper, npv, pmt, pv, rate, rri};

    fn near(left: f64, right: f64) {
        assert!(
            (left - right).abs() < 1e-6 * right.abs().max(1.0),
            "{left} is not {right}"
        );
    }

    #[test]
    fn a_loan_is_paid_back() {
        // 5 000 000 at 8% a year over 10 years, monthly: the figures a spreadsheet gives.
        let payment = pmt(0.08 / 12.0, 120.0, -5_000_000.0, 0.0, 0.0).unwrap();
        near(payment, 60_663.797_177_7);
        near(pv(0.08 / 12.0, 120.0, -payment, 0.0, 0.0).unwrap(), 5_000_000.0);
        near(nper(0.08 / 12.0, -payment, 5_000_000.0, 0.0, 0.0).unwrap(), 120.0);
        near(rate(120.0, -payment, 5_000_000.0, 0.0, 0.0, 0.1).unwrap(), 0.08 / 12.0);
        near(fv(0.05, 10.0, 0.0, -1000.0, 0.0).unwrap(), 1_628.894_627);
        near(pmt(0.0, 10.0, -1000.0, 0.0, 0.0).unwrap(), 100.0);
    }

    #[test]
    fn cash_flows_are_discounted() {
        near(npv(0.1, &[100.0, 100.0, 100.0]).unwrap(), 248.685_199);
        near(irr(&[-1000.0, 300.0, 400.0, 500.0], 0.1).unwrap(), 0.088_963_39);
        // No change of sign: no rate.
        assert!(irr(&[100.0, 200.0], 0.1).is_err());
        near(rri(5.0, 1000.0, 1_469.328_077).unwrap(), 0.08);
        assert!(rri(0.0, 1.0, 2.0).is_err());
    }
}
