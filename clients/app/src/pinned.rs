//! The digest a test pins a drawing with when its numbers pass through
//! `sin`, `cos`, `exp`, `atan2` or `hypot`: the scenes' poses and the neuron
//! field. Rust leaves those to the platform's maths library, and the
//! libraries need not agree to an `f32`'s last bit (glibc 2.39 and 2.43 give
//! a pose different bits, and macOS has a library of its own), so a digest
//! of the bits taken on one machine fails on another. Every number is put on a grid first:
//! the nearest sixty-fourth under 1 (an opacity, a turn, a cell's light),
//! the nearest eighth from 1 on (a place, in pixels). The libraries move a
//! number by a ten-thousandth or so, so across a cell's edge only when it
//! sits that close to one; a changed statement moves numbers by far more.
//! Over glibc 2.39 and 2.43, musl's maths, and 820 made-up libraries that
//! each get from one in a hundred to all of their results one bit off, no
//! number crossed an edge.

/// FNV-1a, 64 bits, over `text` with each number that has a point or an
/// exponent (an `f32`, as `Debug` writes it) replaced by [`on_grid`]'s
/// count. Every other byte, a whole number's too, is digested as it is.
pub(crate) fn digest(text: &str) -> u64 {
    let mut gridded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let taken = if first.is_alphabetic() || first == '_' {
            word(rest)
        } else if first.is_ascii_digit() || (first == '-' && starts_number(&rest[1..])) {
            number(rest)
        } else {
            first.len_utf8()
        };
        let (piece, after) = rest.split_at(taken);
        match piece.parse::<f32>() {
            Ok(value) if piece.contains(['.', 'e']) => {
                gridded.push_str(&on_grid(value).to_string());
            }
            _ => gridded.push_str(piece),
        }
        rest = after;
    }
    gridded.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// `value` in sixty-fourths: to the nearest one under 1, and to the nearest
/// eighth from 1 on. 1 is on both grids, so a number the noise moves across
/// it lands on 1 either way.
fn on_grid(value: f32) -> i64 {
    let sixty_fourths = f64::from(value) * 64.;
    if value.abs() < 1. {
        sixty_fourths.round() as i64
    } else {
        (sixty_fourths / 8.).round() as i64 * 8
    }
}

/// The length of the name `text` starts with, digits in it included, so the
/// `1` of `x1` is no number.
fn word(text: &str) -> usize {
    text.find(|next: char| !(next.is_alphanumeric() || next == '_'))
        .unwrap_or(text.len())
}

/// Whether `text` starts with a digit.
fn starts_number(text: &str) -> bool {
    text.as_bytes().first().is_some_and(u8::is_ascii_digit)
}

/// The length of the number `text` starts with: a sign, digits, a point
/// and digits, an exponent.
fn number(text: &str) -> usize {
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        from + bytes[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let mut end = digits(usize::from(bytes[0] == b'-'));
    if bytes.get(end) == Some(&b'.') {
        end = digits(end + 1);
    }
    if bytes.get(end) == Some(&b'e') {
        let sign = usize::from(bytes.get(end + 1) == Some(&b'-'));
        if bytes.get(end + 1 + sign).is_some_and(u8::is_ascii_digit) {
            end = digits(end + 1 + sign);
        }
    }
    end
}

#[test]
fn a_number_with_a_point_is_put_on_the_grid_and_the_rest_is_kept() {
    assert_eq!(on_grid(0.5), 32);
    assert_eq!(on_grid(-0.004), 0);
    assert_eq!(on_grid(0.999_999_9), 64);
    assert_eq!(on_grid(1.000_000_1), 64);
    assert_eq!(on_grid(201.811_14), 201 * 64 + 6 * 8);
    assert_eq!(on_grid(-8.742_278e-8), 0);
    assert_eq!(
        digest("Layer { at: [201.81114, -0.5], seed: 17, name: \"x1\" } 1e-7"),
        digest("Layer { at: [201.81105, -0.50001], seed: 17, name: \"x1\" } 0.0")
    );
    assert_ne!(digest("seed: 17"), digest("seed: 18"));
    assert_ne!(digest("x1 0.5"), digest("x2 0.5"));
    assert_ne!(digest("[201.8]"), digest("[202.0]"));
}
