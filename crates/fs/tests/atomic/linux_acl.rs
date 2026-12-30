use std::{
    fs::{self, File, Permissions},
    io::ErrorKind,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use kelson_fs::{
    copy_permissions, copy_permissions_with_mode, replace_existing, set_exact_permissions,
    write_file,
};
use rustix::{
    fs::{
        Mode, OFlags, XattrFlags, fgetxattr, fgetxattr_query, fremovexattr, fsetxattr, open,
        removexattr, setxattr,
    },
    io::Errno,
};
use tempfile::tempdir;

const ACCESS_ACL: &str = "system.posix_acl_access";

const DEFAULT_ACL: &str = "system.posix_acl_default";

#[test]
fn a_path_handle_can_supply_mode_zero_but_cannot_receive_it() {
    let source = tempfile::NamedTempFile::new().unwrap();
    let target = tempfile::NamedTempFile::new().unwrap();
    fs::set_permissions(source.path(), Permissions::from_mode(0o000)).unwrap();

    let error =
        copy_permissions(source.as_file(), &path_handle(target.path()).unwrap()).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(Errno::BADF.raw_os_error()));
    assert_eq!(target.as_file().metadata().unwrap().mode() & 0o7777, 0o600);

    copy_permissions(&path_handle(source.path()).unwrap(), target.as_file()).unwrap();
    assert_eq!(target.as_file().metadata().unwrap().mode() & 0o7777, 0);
}

#[test]
fn copying_permissions_refuses_a_handle_to_the_symlink_itself() {
    let dir = tempdir().unwrap();
    let target = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let link = dir.path().join("link");
    symlink(target.path(), &link).unwrap();

    let source = path_handle(&link).unwrap();
    let error = copy_permissions(&source, target.as_file()).unwrap_err();
    assert_eq!(error.raw_os_error(), Some(Errno::LOOP.raw_os_error()));
    let error =
        copy_permissions_with_mode(&source, target.as_file(), Permissions::from_mode(0o400))
            .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(Errno::LOOP.raw_os_error()));
    assert_eq!(target.as_file().metadata().unwrap().mode() & 0o7777, 0o600);
}

#[test]
fn copying_and_replacing_keep_only_the_documents_access_acl() {
    for mask in [None, Some(7), Some(4)] {
        let dir = tempdir().unwrap();
        match removexattr(dir.path(), DEFAULT_ACL) {
            Ok(()) | Err(Errno::NODATA) => {},
            Err(Errno::OPNOTSUPP) => {
                eprintln!("skipping inheritance on a file system without POSIX ACLs");
                return;
            },
            Err(error) => panic!("could not clear the default ACL: {error}"),
        }

        let path = dir.path().join("settings");
        fs::write(&path, b"old").unwrap();
        let source = File::open(&path).unwrap();

        source
            .set_permissions(Permissions::from_mode(0o1640))
            .unwrap();
        let expected = mask.map(|mask| posix_acl(12345, mask)).ok_or(Errno::NODATA);
        if let Ok(acl) = &expected {
            fsetxattr(&source, ACCESS_ACL, acl, XattrFlags::empty()).unwrap();
        }

        let mode = source.metadata().unwrap().mode() & 0o7777;
        assert_eq!(mode, if mask == Some(7) { 0o1670 } else { 0o1640 });
        assert_eq!(access_acl(&source), expected);

        // The temporary files inherit a different user with all rights masked off.
        setxattr(
            dir.path(),
            DEFAULT_ACL,
            &posix_acl(12346, 7),
            XattrFlags::empty(),
        )
        .unwrap();
        for source in [source, path_handle(&path).unwrap()] {
            let next = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            let target = next.as_file();
            assert_eq!(access_acl(target), Ok(posix_acl(12346, 0)));

            copy_permissions(&source, target).unwrap();
            assert_eq!(access_acl(target), expected);
            assert_eq!(target.metadata().unwrap().mode() & 0o7777, mode);

            let restricted = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            let target = restricted.as_file();
            assert_eq!(access_acl(target), Ok(posix_acl(12346, 0)));

            copy_permissions_with_mode(&source, target, Permissions::from_mode(0o600)).unwrap();
            assert_eq!(
                access_acl(target),
                mask.map(|_| posix_acl(12345, 0)).ok_or(Errno::NODATA)
            );
            assert_eq!(target.metadata().unwrap().mode() & 0o7777, 0o600);
        }

        replace_existing(&path, b"new").unwrap();
        let replaced = File::open(&path).unwrap();
        assert_eq!(access_acl(&replaced), expected);
        assert_eq!(replaced.metadata().unwrap().mode() & 0o7777, mode);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[test]
fn changing_the_mask_keeps_the_named_user_denied_and_the_named_group_intact() {
    let source = tempfile::tempfile().unwrap();
    let target = tempfile::tempfile().unwrap();
    let acl = |owner, mask, other| {
        acl_bytes(&[
            (1, owner, u32::MAX),
            (2, 0, 12345),
            (4, 6, u32::MAX),
            (8, 7, 12346),
            (16, mask, u32::MAX),
            (32, other, u32::MAX),
        ])
    };

    let original = acl(6, 6, 4);
    match fsetxattr(&source, ACCESS_ACL, &original, XattrFlags::empty()) {
        Ok(()) => {},
        Err(Errno::OPNOTSUPP) => {
            eprintln!("skipping on a file system without POSIX ACLs");
            return;
        },
        Err(error) => panic!("could not set the access ACL: {error}"),
    }

    for (mode, expected) in [(0o1440, acl(4, 4, 0)), (0o674, acl(6, 7, 4))] {
        copy_permissions_with_mode(&source, &target, Permissions::from_mode(mode)).unwrap();
        assert_eq!(access_acl(&target), Ok(expected));
        assert_eq!(target.metadata().unwrap().mode() & 0o7777, mode);
        assert_eq!(access_acl(&source).unwrap(), original);
    }
}

#[test]
fn reduced_bits_are_never_wider_while_they_are_copied() {
    let source = tempfile::tempfile().unwrap();
    match fsetxattr(
        &source,
        ACCESS_ACL,
        &posix_acl(12345, 6),
        XattrFlags::empty(),
    ) {
        Ok(()) => {},
        Err(Errno::OPNOTSUPP) => {
            eprintln!("skipping on a file system without POSIX ACLs");
            return;
        },
        Err(error) => panic!("could not set the access ACL: {error}"),
    }

    // Another thread can miss a short exposure, so copy many times.
    for _ in 0..300 {
        let temporary = tempfile::NamedTempFile::new().unwrap();
        let target = temporary.as_file();
        assert_eq!(target.metadata().unwrap().mode() & 0o077, 0);

        let copied = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                while !copied.load(Ordering::Relaxed) {
                    assert_eq!(target.metadata().unwrap().mode() & 0o077, 0);
                }
            });

            let result = copy_permissions_with_mode(&source, target, Permissions::from_mode(0o600));
            copied.store(true, Ordering::Relaxed);
            result.unwrap();
        });
    }
}

#[test]
fn exact_permissions_do_not_give_the_owning_group_the_acl_mask() {
    let file = tempfile::tempfile().unwrap();
    // The mask lets the named user read and write. The owning group has no access.
    let acl = posix_acl(12345, 6);
    match fsetxattr(&file, ACCESS_ACL, &acl, XattrFlags::empty()) {
        Ok(()) => {},
        Err(Errno::OPNOTSUPP) => {
            eprintln!("skipping on a file system without POSIX ACLs");
            return;
        },
        Err(error) => panic!("could not set the access ACL: {error}"),
    }

    assert_eq!(access_acl(&file), Ok(acl));
    assert_eq!(file.metadata().unwrap().mode() & 0o7777, 0o660);

    set_exact_permissions(&file, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(access_acl(&file), Err(Errno::NODATA));
    assert_eq!(file.metadata().unwrap().mode() & 0o7777, 0o600);
}

#[test]
fn exact_permissions_clear_inherited_access_entries() {
    let dir = tempdir().unwrap();
    if !set_default_acl(dir.path()).unwrap() {
        eprintln!("skipping inheritance on a file system without POSIX ACLs");
        return;
    }

    let temporary = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    let file = temporary.as_file();
    assert_eq!(access_acl(file), Ok(posix_acl(12345, 0)));

    set_exact_permissions(file, Permissions::from_mode(0o640)).unwrap();
    assert_eq!(access_acl(file), Err(Errno::NODATA));
    assert_eq!(file.metadata().unwrap().mode() & 0o7777, 0o640);
}

#[test]
fn a_new_document_inherits_the_same_access_acl_as_a_standard_write() {
    let dir = tempdir().unwrap();
    if !set_default_acl(dir.path()).unwrap() {
        eprintln!("skipping inheritance on a file system without POSIX ACLs");
        return;
    }

    let reference = dir.path().join("reference");
    let document = dir.path().join("report");
    fs::write(&reference, b"first").unwrap();
    write_file(&document, b"first").unwrap();

    // The default ACL lets the named user write even with a umask of 022.
    let expected = access_acl(&File::open(reference).unwrap()).unwrap();
    assert_eq!(expected, posix_acl(12345, 6));
    assert_eq!(
        access_acl(&File::open(document).unwrap()).unwrap(),
        expected
    );
}

#[test]
fn a_file_system_without_acls_can_take_only_plain_permissions() {
    let source = tempfile::tempfile().unwrap();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let path = dir.path().join("settings");
    let target = File::create(&path).unwrap();
    if fgetxattr_query(&target, ACCESS_ACL) != Err(Errno::OPNOTSUPP)
        || fgetxattr_query(&source, ACCESS_ACL) == Err(Errno::OPNOTSUPP)
    {
        eprintln!("skipping without a temporary directory with ACLs and a build directory without");
        return;
    }

    source
        .set_permissions(Permissions::from_mode(0o640))
        .unwrap();
    if fgetxattr_query(&source, ACCESS_ACL).is_ok() {
        fremovexattr(&source, ACCESS_ACL).unwrap();
    }

    copy_permissions(&source, &target).unwrap();
    assert_eq!(target.metadata().unwrap().mode() & 0o7777, 0o640);

    // The mask allows a named user to read, but the owning group must never get that bit.
    set_exact_permissions(&target, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(target.metadata().unwrap().mode() & 0o7777, 0o600);
    fsetxattr(
        &source,
        ACCESS_ACL,
        &posix_acl(12345, 4),
        XattrFlags::empty(),
    )
    .unwrap();
    let error = copy_permissions(&source, &target).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(target.metadata().unwrap().mode() & 0o077, 0);
    let error =
        copy_permissions_with_mode(&source, &target, Permissions::from_mode(0o620)).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert_eq!(target.metadata().unwrap().mode() & 0o7777, 0);

    target
        .set_permissions(Permissions::from_mode(0o640))
        .unwrap();
    copy_permissions_with_mode(&target, &source, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(access_acl(&source), Err(Errno::NODATA));
    assert_eq!(source.metadata().unwrap().mode() & 0o7777, 0o600);

    fsetxattr(
        &source,
        ACCESS_ACL,
        &posix_acl(12345, 4),
        XattrFlags::empty(),
    )
    .unwrap();
    copy_permissions(&target, &source).unwrap();
    assert_eq!(access_acl(&source), Err(Errno::NODATA));
    assert_eq!(source.metadata().unwrap().mode() & 0o7777, 0o640);

    replace_existing(&path, b"new").unwrap();
    assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o640);
    assert_eq!(fs::read(path).unwrap(), b"new");
}

fn set_default_acl(directory: &Path) -> Result<bool, Errno> {
    let acl = posix_acl(12345, 7);

    match setxattr(directory, DEFAULT_ACL, &acl, XattrFlags::empty()) {
        Ok(()) => Ok(true),
        Err(Errno::OPNOTSUPP) => Ok(false),
        Err(error) => Err(error),
    }
}

fn posix_acl(user: u32, mask: u16) -> Vec<u8> {
    acl_bytes(&[
        (1, 6, u32::MAX),
        (2, 7, user),
        (4, 0, u32::MAX),
        (16, mask, u32::MAX),
        (32, 0, u32::MAX),
    ])
}

fn acl_bytes(entries: &[(u16, u16, u32)]) -> Vec<u8> {
    // The bytes follow version 2 of the Linux POSIX ACL format.
    let mut acl = 2_u32.to_le_bytes().to_vec();
    for (tag, permissions, id) in entries {
        acl.extend(tag.to_le_bytes());
        acl.extend(permissions.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }

    acl
}

fn access_acl(file: &File) -> Result<Vec<u8>, Errno> {
    let mut acl = [0; 64];
    let len = fgetxattr(file, ACCESS_ACL, &mut acl)?;

    Ok(acl[..len].to_vec())
}

fn path_handle(path: &Path) -> Result<File, Errno> {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC;

    open(path, flags, Mode::empty()).map(File::from)
}
