//! Comparing names without regard to the case of ASCII letters, as packages compare them (ECMA-376 Part 2 §6.2.2.3), on the names themselves. Nothing here makes a lower-case copy of a name: a package may hold ten thousand names of a kilobyte each, and a copy of each that only serves to compare it would cost as much memory as the names.

use core::cmp::Ordering;
use core::fmt;
use core::hash::{Hash, Hasher};
use std::sync::Arc;

/// A name that its clones share, so that a package holds it once however many places need it. Two names are equal when they differ at most in the case of ASCII letters; each keeps the spelling it was made with.
#[derive(Clone)]
pub(crate) struct SharedName(Arc<str>);

impl SharedName {
    pub(crate) fn new(name: &str) -> SharedName {
        SharedName(Arc::from(name))
    }

    /// The name as written.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SharedName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl PartialEq for SharedName {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl Eq for SharedName {}

impl PartialOrd for SharedName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The order of the names in lower case.
impl Ord for SharedName {
    fn cmp(&self, other: &Self) -> Ordering {
        let (left, right) = first_difference(&self.0, &other.0);
        left.cmp(&right)
    }
}

impl Hash for SharedName {
    fn hash<H: Hasher>(&self, state: &mut H) {
        for byte in self.0.bytes() {
            state.write_u8(byte.to_ascii_lowercase());
        }
        // A byte that no text holds marks the end, as in the hash of a `str`.
        state.write_u8(0xFF);
    }
}

/// What is left of `left` and of `right` after the beginning that they share but for the case of ASCII letters.
fn after_common_beginning<'a>(left: &'a [u8], right: &'a [u8]) -> (&'a [u8], &'a [u8]) {
    // Large pieces first, because names may share hundreds of bytes, then smaller ones for what is left and for short names.
    let (left, right) = after_common_pieces::<16>(left, right);
    let (left, right) = after_common_pieces::<4>(left, right);
    after_common_pieces::<1>(left, right)
}

/// What is left of `left` and of `right` after the pieces of `N` bytes at their beginnings that are the same but for the case of ASCII letters.
fn after_common_pieces<'a, const N: usize>(
    mut left: &'a [u8],
    mut right: &'a [u8],
) -> (&'a [u8], &'a [u8]) {
    // Pieces that are the same are mostly spelled alike, which is found out faster.
    while let Some((left_piece, left_rest)) = left.split_first_chunk::<N>()
        && let Some((right_piece, right_rest)) = right.split_first_chunk::<N>()
        && (left_piece == right_piece || left_piece.eq_ignore_ascii_case(right_piece))
    {
        (left, right) = (left_rest, right_rest);
    }
    (left, right)
}

/// The bytes in which `left` and `right` first differ, in lower case; `None` in place of the byte of a name that has ended there. The names are the same but for the case of ASCII letters exactly when both are `None`.
pub(crate) fn first_difference(left: &str, right: &str) -> (Option<u8>, Option<u8>) {
    let (left, right) = after_common_beginning(left.as_bytes(), right.as_bytes());
    let next = |rest: &[u8]| rest.first().map(u8::to_ascii_lowercase);
    (next(left), next(right))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_names_that_begin_alike_however_long_their_beginning() {
        let endings = every_sequence(&["a", "B", "b", "_", "é"], 2);
        for length in 0..40 {
            let beginning: String = "wORd/média%20".chars().cycle().take(length).collect();
            let other_beginning = beginning.to_ascii_uppercase();
            for ending in &endings {
                for other_ending in &endings {
                    let left = format!("{beginning}{ending}");
                    let right = format!("{other_beginning}{other_ending}");
                    let expected = left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase());
                    let compared = SharedName::new(&left).cmp(&SharedName::new(&right));
                    assert_eq!(compared, expected, "{left:?} {right:?}");
                }
            }
        }
    }
}
