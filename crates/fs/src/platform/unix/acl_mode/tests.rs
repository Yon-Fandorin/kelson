use super::*;

#[test]
fn the_acl_bytes_already_limit_access_before_the_write() {
    let acl = |owner, mask, other| {
        [
            2, 0, 0, 0, // Version.
            1, 0, owner, 0, 255, 255, 255, 255, // Owner.
            2, 0, 0, 0, 57, 48, 0, 0, // Named user with no access.
            4, 0, 6, 0, 255, 255, 255, 255, // Owning group.
            8, 0, 7, 0, 58, 48, 0, 0, // Named group.
            16, 0, mask, 0, 255, 255, 255, 255, // Mask.
            32, 0, other, 0, 255, 255, 255, 255, // Other.
        ]
    };

    let mut entries = acl(7, 7, 7);

    set_acl_mode(&mut entries, 0o1640).unwrap();
    assert_eq!(entries, acl(6, 4, 0));
}

#[test]
fn without_a_mask_the_group_bits_go_to_the_owning_group() {
    let acl = |group| {
        [
            2, 0, 0, 0, // Version.
            1, 0, 6, 0, 255, 255, 255, 255, // Owner.
            4, 0, group, 0, 255, 255, 255, 255, // Owning group.
            32, 0, 0, 0, 255, 255, 255, 255, // Other.
        ]
    };

    let mut entries = acl(7);

    set_acl_mode(&mut entries, 0o620).unwrap();
    assert_eq!(entries, acl(2));
}
