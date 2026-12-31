//! Comparing names without regard to the case of ASCII letters, as packages compare them (ECMA-376 Part 2 §6.2.2.3), on the names themselves. Nothing here makes a lower-case copy of a name: a package may hold ten thousand names of a kilobyte each, and a copy of each that only serves to compare it would cost as much memory as the names.

/// How many bytes of two names are compared at once while they are the same.
const PIECE: usize = 16;

/// The length of the beginning that `left` and `right` share but for the case of ASCII letters.
pub(crate) fn common_beginning(left: &[u8], right: &[u8]) -> usize {
    let (left_pieces, _) = left.as_chunks::<PIECE>();
    let (right_pieces, _) = right.as_chunks::<PIECE>();
    let pieces = left_pieces
        .iter()
        .zip(right_pieces)
        .take_while(|(left, right)| left.eq_ignore_ascii_case(*right))
        .count();
    let rest = |name| <[u8]>::get(name, pieces * PIECE..).unwrap_or_default();
    let bytes = rest(left)
        .iter()
        .zip(rest(right))
        .take_while(|(left, right)| left.eq_ignore_ascii_case(right))
        .count();
    pieces * PIECE + bytes
}

/// Every sequence of at most `longest` of `pieces`, joined, the empty one included: for tests that compare the names of a small world with each other.
#[cfg(test)]
pub(crate) fn every_sequence(pieces: &[&str], longest: usize) -> Vec<String> {
    let mut sequences = vec![String::new()];
    let mut shorter = 0;
    for _ in 0..longest {
        let longer = sequences.len();
        for index in shorter..longer {
            for piece in pieces {
                let sequence = format!("{}{piece}", sequences[index]);
                sequences.push(sequence);
            }
        }
        shorter = longer;
    }
    sequences
}
