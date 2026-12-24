//! The sort behind `Array.prototype.sort` and its relatives.
//!
//! `slice::sort_by` may panic if the comparison is not a total order, and the comparison of a
//! script need not be one. It also has no way to stop half way: after a comparison that threw, or
//! when the host stops the script, the only answer left for it is "equal", which is such a case.

use std::cmp::Ordering;

use crate::JsResult;

/// Runs of at most this many are sorted by insertion.
const SHORT: usize = 10;

/// The positions `0..len` in the order of `compare`, which gets two positions. The sort is stable.
/// The first error of `compare` ends it.
pub(super) fn sorted_positions(
    len: usize,
    mut compare: impl FnMut(usize, usize) -> JsResult<Ordering>,
) -> JsResult<Vec<usize>> {
    let mut order: Vec<usize> = (0..len).collect();
    merge_sort(&mut order, &mut Vec::new(), &mut compare)?;
    Ok(order)
}

fn merge_sort(
    order: &mut [usize],
    left: &mut Vec<usize>,
    compare: &mut impl FnMut(usize, usize) -> JsResult<Ordering>,
) -> JsResult<()> {
    if order.len() <= SHORT {
        for i in 1..order.len() {
            let mut j = i;
            while j > 0 && compare(order[j - 1], order[j])? == Ordering::Greater {
                order.swap(j - 1, j);
                j -= 1;
            }
        }
        return Ok(());
    }
    let middle = order.len() / 2;
    merge_sort(&mut order[..middle], left, compare)?;
    merge_sort(&mut order[middle..], left, compare)?;
    // Already in order, as sorted input is: one comparison instead of a merge.
    if compare(order[middle - 1], order[middle])? != Ordering::Greater {
        return Ok(());
    }
    left.clear();
    left.extend_from_slice(&order[..middle]);
    let (mut i, mut j, mut to) = (0, middle, 0);
    while i < left.len() && j < order.len() {
        if compare(left[i], order[j])? == Ordering::Greater {
            order[to] = order[j];
            j += 1;
        } else {
            order[to] = left[i];
            i += 1;
        }
        to += 1;
    }
    // What is left of the right half is in its place already.
    order[to..j].copy_from_slice(&left[i..]);
    Ok(())
}
