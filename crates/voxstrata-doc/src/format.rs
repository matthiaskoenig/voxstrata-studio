//! The one number format of what the studio says (voxstrata-viewer's): 3 significant digits,
//! with units; digits grouped in threes by a narrow space which does not break (1 230); an
//! exponent only below 0.001 and from 10^9 on (1.23e−4); trailing zeros kept (2.00). The output
//! times have a format of their own: the digits which tell them apart, without trailing zeros.

use voxstrata_pipeline::iso::to_precision;

/// The minus sign of the numbers shown (U+2212), not the hyphen.
pub const MINUS: char = '\u{2212}';

/// Between a number and its units: a space which does not break.
pub const NBSP: char = '\u{a0}';

/// Between groups of three digits: a narrow space which does not break.
pub const GROUP: char = '\u{202f}';

/// The digits before the decimal point of `text` grouped in threes by `separator`.
fn group(text: &str, separator: char) -> String {
    let (whole, fraction) = match text.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (text, None),
    };
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(separator);
        }
        out.push(c);
    }
    if let Some(f) = fraction {
        out.push('.');
        out.push_str(f);
    }
    out
}

/// `v` (at least 0) with `decimals` digits after the point of its mantissa and an exponent:
/// `1.23e−4`.
fn exponential(v: f64, decimals: usize) -> String {
    let text = format!("{:.*e}", decimals, v);
    let (mantissa, exponent) = text.split_once('e').expect("an exponent");
    let exponent = exponent.replace('-', &MINUS.to_string());
    format!("{mantissa}e{exponent}")
}

/// `v` to `digits` significant digits (3 unless labels need more to differ).
pub fn format_number(v: f64, digits: usize) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 {
            "∞".into()
        } else {
            format!("{MINUS}∞")
        };
    }
    // rounded first, so that the notation is that of the number shown (999.6 is 1 000)
    let r = to_precision(v.abs(), digits);
    let text = if r == 0.0 {
        format!("{:.*}", digits - 1, 0.0)
    } else if !(1e-3..1e9).contains(&r) {
        exponential(r, digits - 1)
    } else if r >= 10f64.powi(digits as i32 - 1) {
        group(&format!("{r:.0}"), GROUP)
    } else {
        let exponent = r.log10().floor() as i32;
        format!("{:.*}", (digits as i32 - 1 - exponent).max(0) as usize, r)
    };
    if v < 0.0 && r != 0.0 {
        format!("{MINUS}{text}")
    } else {
        text
    }
}

/// The significant digits, from 3 up to 8, with which the labels of `values` differ where the
/// values do.
pub fn distinct_digits(values: &[f64]) -> usize {
    let distinct = |texts: Vec<String>| {
        let mut t = texts;
        t.sort();
        t.dedup();
        t.len()
    };
    let want = distinct(values.iter().map(|v| v.to_bits().to_string()).collect());
    (3..8)
        .find(|&d| distinct(values.iter().map(|&v| format_number(v, d)).collect()) == want)
        .unwrap_or(8)
}

/// The units as shown: `um` is µm, a power a superscript and a product a middle dot.
pub fn display_units(units: &str) -> String {
    let mut out = String::new();
    let mut rest = units;
    let mut previous: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        let starts = previous.is_none_or(|p| matches!(p, '*' | '/' | ' ' | '('));
        if starts
            && rest.starts_with("um")
            && !rest[2..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
        {
            out.push('µ');
            out.push('m');
            rest = &rest[2..];
            previous = Some('m');
            continue;
        }
        if c == '^' {
            let power = [("-1", "\u{207b}\u{b9}"), ("2", "\u{b2}"), ("3", "\u{b3}")]
                .into_iter()
                .find(|(p, _)| {
                    rest[1..].starts_with(p)
                        && !rest[1 + p.len()..].starts_with(|c: char| c.is_ascii_digit())
                });
            if let Some((p, shown)) = power {
                out.push_str(shown);
                rest = &rest[1 + p.len()..];
                previous = Some('0');
                continue;
            }
        }
        out.push(if c == '*' { '\u{b7}' } else { c });
        rest = &rest[c.len_utf8()..];
        previous = Some(c);
    }
    out
}

/// `v` in `units` to `digits` significant digits: `1.50 mM`.
pub fn format_quantity(v: f64, units: &str, digits: usize) -> String {
    let shown = display_units(units);
    if shown.is_empty() {
        format_number(v, digits)
    } else {
        format!("{}{NBSP}{shown}", format_number(v, digits))
    }
}

/// The unit of the output times of a store: one for all of them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeUnit {
    /// `s`, `min` or `h`.
    pub name: &'static str,
    /// Seconds per unit.
    pub seconds: f64,
    /// The significant digits which tell the times apart in this unit.
    pub digits: usize,
}

/// The unit of `times` (s), by the last one: s below 10 min, min up to 10 h, h beyond.
pub fn time_unit(times: &[f64]) -> TimeUnit {
    let last = times.last().map_or(0.0, |t| t.abs());
    let (name, seconds) = if last < 600.0 {
        ("s", 1.0)
    } else if last <= 36_000.0 {
        ("min", 60.0)
    } else {
        ("h", 3600.0)
    };
    let scaled: Vec<f64> = times.iter().map(|t| t / seconds).collect();
    TimeUnit {
        name,
        seconds,
        digits: distinct_digits(&scaled),
    }
}

/// The time `t` (s) in `unit`, to its digits, without trailing zeros: `0 s`, `1.5 min`.
pub fn format_time(t: f64, unit: TimeUnit) -> String {
    let text = format_number(t / unit.seconds, unit.digits);
    let (number, exponent) = match text.split_once('e') {
        Some((n, e)) => (n.to_owned(), format!("e{e}")),
        None => (text.clone(), String::new()),
    };
    let number = if number.contains('.') {
        number
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        number
    };
    format!("{number}{exponent}{NBSP}{}", unit.name)
}

/// A count with its thousands grouped by commas, as English writes it: `2,796,202`.
pub fn format_count(n: u64) -> String {
    group(&n.to_string(), ',')
}

/// A point as Studio writes it wherever it shows one (the probe's readout, the pinned points'
/// legend): each coordinate to a tenth of a um, without grouping (so that a coordinate of
/// thousands still shows its tenths), a minus sign where negative, in um:
/// `50278.9, \u{2212}49575.0, 9785.4 \u{00b5}m` (a space which does not break before the unit).
pub fn format_point(p: [f64; 3]) -> String {
    let [x, y, z] = p.map(|c| {
        let text = format!("{:.1}", c.abs());
        // a coordinate that rounds to 0 is written without a sign
        if c < 0.0 && !text.trim_start_matches(['0', '.']).is_empty() {
            format!("{MINUS}{text}")
        } else {
            text
        }
    });
    format!("{x}, {y}, {z}{NBSP}\u{00b5}m")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_take_three_significant_digits() {
        let (g, m) = (GROUP, MINUS);
        let cases: &[(f64, String)] = &[
            (0.0, "0.00".into()),
            (2.0, "2.00".into()),
            (1.23456, "1.23".into()),
            (12.345, "12.3".into()),
            (99.96, "100".into()),
            (999.4, "999".into()),
            (999.6, format!("1{g}000")),
            (1234.0, format!("1{g}230")),
            (852_049.0, format!("852{g}000")),
            (999_500_000.0, "1.00e9".into()),
            (0.001, "0.00100".into()),
            (0.00099949, format!("9.99e{m}4")),
            (-1.5, format!("{m}1.50")),
            (-0.0004, format!("{m}4.00e{m}4")),
            (f64::INFINITY, "∞".into()),
        ];
        for (v, text) in cases {
            assert_eq!(&format_number(*v, 3), text, "{v}");
        }
        assert_eq!(format_number(1234.5, 4), format!("1{g}235"));
        assert_eq!(distinct_digits(&[4.99, 4.995, 5.0]), 4);
        assert_eq!(distinct_digits(&[2.0, 2.0, 2.0]), 3);
    }

    #[test]
    fn quantities_and_times() {
        assert_eq!(format_quantity(1.5, "mM", 3), "1.50\u{a0}mM");
        assert_eq!(format_quantity(3.0, "um", 3), "3.00\u{a0}µm");
        assert_eq!(display_units("mM*um^3"), "mM\u{b7}µm\u{b3}");
        let run = time_unit(&[0.0, 420.0, 36_000.0]);
        assert_eq!(run.name, "min");
        assert_eq!(format_time(420.0, run), "7\u{a0}min");
        let min = time_unit(&[0.0, 90.0, 1800.0]);
        assert_eq!(format_time(90.0, min), "1.5\u{a0}min");
        assert_eq!(format_time(0.0, time_unit(&[0.0, 1.0, 2.0])), "0\u{a0}s");
        assert_eq!(format_count(2_796_202), "2,796,202");
    }
}
