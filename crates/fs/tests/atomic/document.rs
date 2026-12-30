#[cfg(unix)]
use std::{
    fs::Permissions,
    os::unix::fs::{MetadataExt, PermissionsExt, chown},
};
use std::{
    fs::{self, File},
    io::ErrorKind,
};

use kelson_fs::{
    WriteError, read_open_file, read_private, replace_existing, write_file, write_private,
};
#[cfg(unix)]
use kelson_fs::{copy_permissions, copy_permissions_with_mode, set_exact_permissions};
#[cfg(unix)]
use rustix::process::{Gid, getgroups};
use tempfile::tempdir;

#[test]
fn a_new_document_gets_the_same_permissions_as_a_standard_write() {
    let dir = tempdir().unwrap();
    let reference = dir.path().join("reference");
    let path = dir.path().join("report");
    fs::write(&reference, b"reference").unwrap();
    write_file(&path, b"data").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"data");

    #[cfg(unix)]
    assert_eq!(
        path.metadata().unwrap().mode(),
        reference.metadata().unwrap().mode()
    );

    #[cfg(windows)]
    {
        use windows_permissions::{
            constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
            wrappers::{ConvertSecurityDescriptorToStringSecurityDescriptor, GetSecurityInfo},
        };

        let dacl = |file: File| {
            let info = GetSecurityInfo(&file, SE_FILE_OBJECT, Info::Dacl).unwrap();

            ConvertSecurityDescriptorToStringSecurityDescriptor(&info, Info::Dacl).unwrap()
        };

        assert_eq!(
            dacl(File::open(&path).unwrap()),
            dacl(File::open(reference).unwrap())
        );
    }

    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn a_document_can_be_saved_again_by_its_creator() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("report");
    write_file(&path, b"first").unwrap();
    write_file(&path, b"second").unwrap();

    assert_eq!(fs::read(path).unwrap(), b"second");
}

#[test]
fn concurrent_first_writes_each_publish_a_complete_document() {
    use std::{sync::Barrier, thread};

    let dir = tempdir().unwrap();
    let path = dir.path().join("report");
    let documents = ["first", "second", "third", "fourth"];
    let start = Barrier::new(documents.len());
    let save = |document: &str| {
        start.wait();
        write_file(&path, document).unwrap();
    };

    thread::scope(|scope| {
        for document in documents {
            scope.spawn(move || save(document));
        }
    });

    let saved = fs::read_to_string(path).unwrap();
    assert!(documents.contains(&saved.as_str()));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn writing_an_existing_document_replaces_the_file_and_keeps_it_private() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("report");
    write_private(&path, b"old").unwrap();
    let old = File::open(&path).unwrap();

    write_file(&path, b"new").unwrap();
    assert_eq!(read_private(&path, 3).unwrap(), b"new");
    assert_eq!(read_open_file(&old, 3).unwrap(), b"old");
}

#[test]
fn document_replacement_keeps_a_private_file_private() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings");
    write_private(&path, b"old").unwrap();

    replace_existing(&path, b"new").unwrap();
    assert_eq!(read_private(&path, 3).unwrap(), b"new");
}

#[test]
fn document_replacement_requires_an_existing_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings");
    let result = replace_existing(&path, b"new");
    assert!(
        matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::NotFound),
        "{result:?}"
    );
    assert!(!path.exists());
}

#[cfg(windows)]
#[test]
fn document_replacement_requires_user_ownership_and_preserves_the_inherited_dacl() {
    use std::os::windows::fs::OpenOptionsExt;

    use windows_permissions::{
        constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
        utilities::current_process_sid,
        wrappers::{
            ConvertSecurityDescriptorToStringSecurityDescriptor, GetSecurityDescriptorOwner,
            GetSecurityInfo, SetSecurityInfo,
        },
    };
    use windows_sys::Win32::Storage::FileSystem::WRITE_OWNER;

    let dir = tempdir().unwrap();
    let path = dir.path().join("settings");
    fs::write(&path, b"old").unwrap();
    let security = || {
        let file = File::open(&path).unwrap();

        GetSecurityInfo(&file, SE_FILE_OBJECT, Info::Owner | Info::Dacl).unwrap()
    };

    let user = current_process_sid().unwrap();
    let original = security();
    let owner = GetSecurityDescriptorOwner(&original).unwrap();

    // An elevated process may create group-owned documents by default.
    if owner != Some(&*user) {
        assert!(matches!(replace_existing(&path, b"lost"),
            Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::PermissionDenied));
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(GetSecurityDescriptorOwner(&security()).unwrap(), owner);

        let mut file = fs::OpenOptions::new()
            .write(true)
            .access_mode(WRITE_OWNER)
            .open(&path)
            .unwrap();
        SetSecurityInfo(
            &mut file,
            SE_FILE_OBJECT,
            Info::Owner,
            Some(&user),
            None,
            None,
            None,
        )
        .unwrap();
    } else {
        eprintln!("skipping the ownership rejection: the document belongs to the process user");
    }

    let dacl =
        ConvertSecurityDescriptorToStringSecurityDescriptor(&security(), Info::Dacl).unwrap();
    replace_existing(&path, b"new").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"new");
    let replaced = security();
    assert_eq!(GetSecurityDescriptorOwner(&replaced).unwrap(), Some(&*user));
    assert_eq!(
        ConvertSecurityDescriptorToStringSecurityDescriptor(&replaced, Info::Dacl).unwrap(),
        dacl
    );
}

#[cfg(unix)]
#[test]
fn existing_document_keeps_group_and_read_only_permissions() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings");
    fs::write(&path, b"old").unwrap();
    let before = path.metadata().unwrap();

    for (mode, contents) in [(0o640, "shared"), (0o400, "read-only")] {
        fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        replace_existing(&path, contents.as_bytes()).unwrap();

        let after = path.metadata().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        assert_eq!(after.mode() & 0o777, mode);
        assert_eq!((after.uid(), after.gid()), (before.uid(), before.gid()));

        write_file(&path, "updated").unwrap();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, mode);
    }
}

#[cfg(unix)]
#[test]
fn permission_changes_keep_the_sticky_bit_and_drop_setuid_and_setgid() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings");
    fs::write(&path, b"old").unwrap();
    let source = tempfile::NamedTempFile::new_in(dir.path()).unwrap();

    // Some platforms refuse the sticky bit on a regular file.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let cases = [
        (0o4644, 0o644),
        (0o2644, 0o644),
        (0o6750, 0o750),
        (0o1644, 0o1644),
    ];
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let cases = [(0o4644, 0o644), (0o2644, 0o644), (0o6750, 0o750)];
    for (mode, kept) in cases {
        fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        let permissions = path.metadata().unwrap().permissions();
        assert_eq!(permissions.mode() & 0o7777, mode);

        let plain = File::create(dir.path().join("plain")).unwrap();
        set_exact_permissions(&plain, permissions.clone()).unwrap();
        assert_eq!(plain.metadata().unwrap().mode() & 0o7777, kept, "{mode:o}");

        let target = File::create(dir.path().join("copy")).unwrap();
        copy_permissions(&File::open(&path).unwrap(), &target).unwrap();
        assert_eq!(target.metadata().unwrap().mode() & 0o7777, kept, "{mode:o}");

        let next = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        copy_permissions_with_mode(source.as_file(), next.as_file(), permissions).unwrap();
        assert_eq!(
            next.as_file().metadata().unwrap().mode() & 0o7777,
            kept,
            "{mode:o}"
        );

        replace_existing(&path, b"new").unwrap();
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, kept, "{mode:o}");
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }
}

#[cfg(unix)]
#[test]
fn document_replacement_refuses_to_change_the_group() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings");
    fs::write(&path, b"old").unwrap();
    // A replacement gets the default group, so give the document another one that this user can
    // assign.
    let default = path.metadata().unwrap().gid();
    let Some(group) = getgroups()
        .unwrap()
        .into_iter()
        .map(Gid::as_raw)
        .find(|&group| group != default && chown(&path, None, Some(group)).is_ok())
    else {
        eprintln!("skipping the document group check without a supplementary group to assign");
        return;
    };

    let target = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    copy_permissions(&File::open(&path).unwrap(), target.as_file()).unwrap();
    assert_eq!(target.as_file().metadata().unwrap().gid(), default);
    drop(target);

    let result = replace_existing(&path, b"new");
    assert!(
        matches!(&result, Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::PermissionDenied),
        "{result:?}"
    );
    assert_eq!(fs::read(&path).unwrap(), b"old");
    assert_eq!(path.metadata().unwrap().gid(), group);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
