use super::twin_copy_indices;

/// What the copy named before the range was clamped, for a range whose
/// sums do not overflow.
fn unclamped(sub: [u32; 6], mips: u32, slices: u32) -> Vec<u32> {
    let mut indices = Vec::new();
    for slice in sub[2]..(sub[2] + sub[3]).min(slices) {
        for mip in sub[0]..(sub[0] + sub[1]).min(mips) {
            indices.push(mip + slice * mips);
        }
    }
    indices
}

#[test]
fn a_range_inside_the_shape_names_what_it_named_before() {
    for sub in [[0, 1, 0, 1, 0, 1], [1, 2, 0, 3, 0, 1], [0, 4, 2, 1, 0, 1], [2, 5, 1, 9, 0, 1]] {
        assert_eq!(twin_copy_indices(sub, 4, 3), unclamped(sub, 4, 3), "{sub:?}");
    }
    assert_eq!(twin_copy_indices([1, 2, 1, 2, 0, 1], 4, 3), [5, 6, 9, 10]);
}

#[test]
fn all_that_remain_after_a_first_mip_or_slice_is_clamped_to_the_shape() {
    assert_eq!(twin_copy_indices([1, u32::MAX, 0, 1, 0, 1], 4, 3), [1, 2, 3]);
    assert_eq!(twin_copy_indices([0, 1, 1, u32::MAX, 0, 1], 4, 3), [4, 8]);
    assert_eq!(twin_copy_indices([3, u32::MAX, 2, u32::MAX, 0, 1], 4, 3), [11]);
}

#[test]
fn an_index_names_itself_inside_the_shape_and_none_outside_it() {
    assert_eq!(twin_copy_indices([11, 0, 0, 0, 0, 0], 4, 3), [11]);
    assert!(twin_copy_indices([12, 0, 0, 0, 0, 0], 4, 3).is_empty());
    assert_eq!(twin_copy_indices([u32::MAX, 0, 0, 0, 0, 0], 2, 2), [0, 1, 2, 3]);
}

#[test]
fn a_range_starting_past_the_shape_or_of_no_slices_names_none() {
    assert!(twin_copy_indices([4, 1, 0, 1, 0, 1], 4, 3).is_empty());
    assert!(twin_copy_indices([0, 1, 3, 1, 0, 1], 4, 3).is_empty());
    assert!(twin_copy_indices([0, 1, 0, 0, 0, 1], 4, 3).is_empty());
    assert!(twin_copy_indices([0, 1, 0, 1, 0, 1], u32::MAX, u32::MAX).is_empty());
}
