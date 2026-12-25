//! bayan-units' readers of OOXML measurements (CORE-002, `bayan_units::ooxml`) on arbitrary text: the seven readers of integer measurements and the reader of Strict OOXML's universal measures, with the rounding of what it reads into BLU and into every unit. Attribute values reach the readers decoded, as text, so an input that is not UTF-8 is left out. For every input: each integer reader accepts exactly the texts that Rust's own integer parsing accepts once XML's white space is trimmed, and gives that value scaled as its documentation says, or `OutOfRange` exactly when the scaled value does not fit; the universal-measure reader refuses as `Malformed` exactly the texts that do not match the schema's pattern; for every measure it reads, the rounding modes agree with one another, in BLU and in every unit; and for a text whose number has at most 30 significant digits, which 128-bit integers hold exactly, every result equals an exact computation. Release builds do not check for overflow, so these comparisons, not a panic, are what would catch a wrong value.

#![no_main]

use std::cmp::Ordering;
use std::num::IntErrorKind;

use bayan_units::ooxml::{self, ParseError, UniversalMeasure};
use bayan_units::{Dpi, LengthUnit, Rounding};
use libfuzzer_sys::fuzz_target;

/// One BLU per 1/1,828,800 inch (ADR-0005).
const BLU_PER_INCH: i128 = 1_828_800;

/// A reader of an integer measurement, with its result as an integer of the result's unit.
type IntegerReader = fn(&str) -> Result<i64, ParseError>;

/// The integer readers, each with how many of its result's unit one unit of its text is, as their documentation and ADR-0005 define them: a twip is 1/1,440 inch (1,270 BLU), an EMU 1/914,400 inch (2 BLU), a half-point and an eighth of a point are of a point of 25,400 BLU (12,700 and 3,175 BLU); a fiftieth of a percent is 20 thousandths of a percent (100 % is 5,000 fiftieths or 100,000 thousandths), and the readers of thousandths of a percent and of angles keep their unit.
fn integer_readers() -> [(IntegerReader, i128); 7] {
    [
        (|text| ooxml::parse_twips(text).map(|blu| blu.0), 1_270),
        (|text| ooxml::parse_emus(text).map(|blu| blu.0), 2),
        (
            |text| ooxml::parse_half_points(text).map(|blu| blu.0),
            12_700,
        ),
        (
            |text| ooxml::parse_eighth_points(text).map(|blu| blu.0),
            3_175,
        ),
        (
            |text| ooxml::parse_fiftieths_of_a_percent(text).map(|percentage| percentage.0),
            20,
        ),
        (
            |text| ooxml::parse_thousandths_of_a_percent(text).map(|percentage| percentage.0),
            1,
        ),
        (|text| ooxml::parse_angle(text).map(|angle| angle.0), 1),
    ]
}

/// What an XML Schema integer is, read independently of bayan-units: the text with the schema's white space trimmed (spaces, tabs, line feeds and carriage returns) must be an optional sign and one or more ASCII digits, whose value Rust's own integer parsing reads. `None` if it is not an integer, `Some(None)` if it is one beyond 128 bits. The form is checked first, because Rust's parsing reports an overflow as soon as the digits it has read overflow, before it reaches a character that makes the text no integer at all.
fn xml_integer(text: &str) -> Option<Option<i128>> {
    let trimmed = text.trim_matches([' ', '\t', '\n', '\r']);
    let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    match trimmed.parse::<i128>() {
        Ok(value) => Some(Some(value)),
        Err(error) => {
            assert!(
                matches!(
                    error.kind(),
                    IntErrorKind::PosOverflow | IntErrorKind::NegOverflow
                ),
                "{:?}",
                error.kind()
            );
            Some(None)
        }
    }
}

/// A text that matches the pattern of `ST_UniversalMeasure`, `-?[0-9]+(\.[0-9]+)?(mm|cm|in|pt|pc|pi)`, read independently of bayan-units: its sign, its digits before and after the point, and its unit's size in BLU.
struct Measure<'t> {
    negative: bool,
    whole: &'t str,
    decimals: &'t str,
    unit: i128,
}

/// The text as a universal measure, if it matches the pattern exactly, with nothing around it.
fn universal_measure(text: &str) -> Option<Measure<'_>> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let digits = |text: &str| {
        text.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len())
    };
    let (whole, rest) = rest.split_at(digits(rest));
    let (decimals, unit) = match rest.strip_prefix('.') {
        Some(after) => {
            let (decimals, unit) = after.split_at(digits(after));
            if decimals.is_empty() {
                return None;
            }
            (decimals, unit)
        }
        None => ("", rest),
    };
    let unit = match unit {
        "mm" => 72_000,
        "cm" => 720_000,
        "in" => BLU_PER_INCH,
        "pt" => 25_400,
        "pc" | "pi" => 304_800,
        _ => return None,
    };
    (!whole.is_empty()).then_some(Measure {
        negative,
        whole,
        decimals,
        unit,
    })
}

/// The exact value of a measure in BLU, as a fraction `numerator / denominator` with a positive denominator, if its number has at most 30 significant digits: then the numerator, at most 10^30 times the largest unit, and the denominator times any unit's size fit in 128 bits.
fn exact_blu(measure: &Measure<'_>) -> Option<(i128, i128)> {
    let whole = measure.whole.trim_start_matches('0');
    let decimals = measure.decimals.trim_end_matches('0');
    if whole.len() + decimals.len() > 30 {
        return None;
    }
    let mut number: i128 = 0;
    for digit in whole.bytes().chain(decimals.bytes()) {
        number = number * 10 + i128::from(digit - b'0');
    }
    let numerator = number * measure.unit;
    let denominator = 10_i128.pow(u32::try_from(decimals.len()).ok()?);
    Some((
        if measure.negative {
            -numerator
        } else {
            numerator
        },
        denominator,
    ))
}

/// `numerator / denominator`, with a positive denominator, rounded exactly as `rounding` says.
fn round(numerator: i128, denominator: i128, rounding: Rounding) -> i128 {
    let floor = numerator.div_euclid(denominator);
    let remainder = numerator.rem_euclid(denominator);
    if remainder == 0 {
        return floor;
    }
    let ceiling = floor + 1;
    // Where the value lies between floor and ceiling: below, at or above the half.
    let half = (2 * remainder).cmp(&denominator);
    let negative = numerator < 0;
    match rounding {
        Rounding::Floor => floor,
        Rounding::Ceiling => ceiling,
        Rounding::TowardZero if negative => ceiling,
        Rounding::TowardZero => floor,
        Rounding::HalfUp | Rounding::HalfEven | Rounding::HalfAwayFromZero => match half {
            Ordering::Less => floor,
            Ordering::Greater => ceiling,
            Ordering::Equal => match rounding {
                Rounding::HalfEven if floor % 2 == 0 => floor,
                Rounding::HalfAwayFromZero if negative => floor,
                _ => ceiling,
            },
        },
    }
}

/// The size of `unit` in BLU, from ADR-0005's table rather than from bayan-units: an inch is 1,828,800 BLU, and every other unit a fraction of it.
fn size(unit: LengthUnit) -> i128 {
    match unit {
        LengthUnit::Inch => BLU_PER_INCH,
        LengthUnit::Pica => BLU_PER_INCH / 6,
        LengthUnit::Point => BLU_PER_INCH / 72,
        LengthUnit::HalfPoint => BLU_PER_INCH / 144,
        LengthUnit::EighthPoint => BLU_PER_INCH / 576,
        LengthUnit::Twip => BLU_PER_INCH / 1_440,
        LengthUnit::Emu => BLU_PER_INCH / 914_400,
        // 2.54 cm to the inch: 1,828,800 × 100 ÷ 254.
        LengthUnit::Centimetre => BLU_PER_INCH * 100 / 254,
        LengthUnit::Millimetre => BLU_PER_INCH * 10 / 254,
        LengthUnit::Dot(dpi) => BLU_PER_INCH / i128::from(dpi.dots_per_inch()),
    }
}

/// Every unit of length: each kind, with resolutions from one dot an inch, the largest dot, to one BLU a dot, the smallest.
fn units() -> Vec<LengthUnit> {
    let mut units = vec![
        LengthUnit::Inch,
        LengthUnit::Pica,
        LengthUnit::Point,
        LengthUnit::HalfPoint,
        LengthUnit::EighthPoint,
        LengthUnit::Twip,
        LengthUnit::Emu,
        LengthUnit::Centimetre,
        LengthUnit::Millimetre,
    ];
    for dots in [1, 72, 96, 120, 127, 144, 300, 600, 1_200, 1_828_800] {
        units.push(LengthUnit::Dot(Dpi::new(dots).unwrap()));
    }
    units
}

/// The rounding modes agree with one another for a measure in one unit: `Floor` gives at most what every mode gives and `Ceiling` at least, the two differ by at most one, and the exact conversion gives a value exactly when they are equal, that value.
fn check_roundings(convert: impl Fn(Rounding) -> i64, exact: Option<i64>) {
    let floor = convert(Rounding::Floor);
    let ceiling = convert(Rounding::Ceiling);
    for rounding in Rounding::ALL {
        assert!(
            (floor..=ceiling).contains(&convert(rounding)),
            "{rounding:?}"
        );
    }
    assert!(i128::from(ceiling) - i128::from(floor) <= 1);
    assert_eq!(exact, (floor == ceiling).then_some(floor));
}

/// Every result of a measure equals the exact computation of its value `numerator / denominator` BLU.
fn check_exact(
    measure: UniversalMeasure,
    numerator: i128,
    denominator: i128,
    units: &[LengthUnit],
) {
    let whole = (numerator % denominator == 0).then(|| numerator / denominator);
    assert_eq!(measure.to_blu_exact().map(|blu| i128::from(blu.0)), whole);
    for unit in units {
        let size = size(*unit);
        assert_eq!(i128::from(unit.blu().0), size, "{unit:?}");
        let units_denominator = denominator * size;
        let whole = (numerator % units_denominator == 0).then(|| numerator / units_denominator);
        assert_eq!(
            measure.to_units_exact(*unit).map(i128::from),
            whole,
            "{unit:?}"
        );
        for rounding in Rounding::ALL {
            assert_eq!(
                i128::from(measure.to_units(*unit, rounding)),
                round(numerator, units_denominator, rounding),
                "{unit:?} {rounding:?}"
            );
        }
    }
    for rounding in Rounding::ALL {
        assert_eq!(
            i128::from(measure.to_blu(rounding).0),
            round(numerator, denominator, rounding),
            "{rounding:?}"
        );
    }
}

fuzz_target!(|data: &[u8]| {
    // A deliberate panic on a made-up input for CORE-015's test run of AC-5, never to be merged: it shows that a crash fails the fuzzing job, which names only the target and the kind of failure and publishes neither the input nor the log. The message quotes the start of the input, as a property check's message can.
    assert_ne!(
        data.first(),
        Some(&b'#'),
        "deliberate panic for CORE-015's test run, on an input that starts with {:?}",
        &data[..data.len().min(16)]
    );
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let integer = xml_integer(text);
    for (read, scale) in integer_readers() {
        let expected = match integer {
            None => Err(ParseError::Malformed),
            Some(value) => value
                .and_then(|value| value.checked_mul(scale))
                .and_then(|scaled| i64::try_from(scaled).ok())
                .ok_or(ParseError::OutOfRange),
        };
        assert_eq!(read(text), expected, "scale {scale}");
    }

    let result = ooxml::parse_universal_measure(text);
    let Some(matched) = universal_measure(text) else {
        assert_eq!(result.err(), Some(ParseError::Malformed));
        return;
    };
    let exact = exact_blu(&matched);
    if let Some((numerator, denominator)) = exact {
        // Read exactly when the magnitude is below the largest i64, which leaves room to round it up.
        let fits =
            numerator.unsigned_abs() / denominator.unsigned_abs() < i64::MAX.unsigned_abs().into();
        assert_eq!(result.is_ok(), fits);
    }
    let measure = match result {
        Ok(measure) => measure,
        Err(error) => {
            assert_eq!(error, ParseError::OutOfRange);
            return;
        }
    };
    let units = units();
    check_roundings(
        |rounding| measure.to_blu(rounding).0,
        measure.to_blu_exact().map(|blu| blu.0),
    );
    for unit in &units {
        check_roundings(
            |rounding| measure.to_units(*unit, rounding),
            measure.to_units_exact(*unit),
        );
    }
    if let Some((numerator, denominator)) = exact {
        check_exact(measure, numerator, denominator, &units);
    }
});
