//! Checks the commands that Windows refusal messages give for fixing ownership and access.

use std::{
    env, fs,
    io::{self, ErrorKind},
    path::Path,
    process::Command,
};

use kelson_fs::{
    Refusal, check_private_dir, private_sidecar_metadata, read_private, replace_existing,
    write_private,
};
use tempfile::tempdir;
use windows_permissions::{
    constants::{SeObjectType::SE_FILE_OBJECT, SecurityInformation as Info},
    wrappers::{ConvertSecurityDescriptorToStringSecurityDescriptor, GetNamedSecurityInfo},
};

use super::support::{assert_refusal, icacls, private_dir, unpublished};

// The end of an entry for everyone in the string form of a DACL.
const EVERYONE_ENTRY: &str = ";;;WD)";

// Each case also runs the commands that the message gives, to show that they are enough and that no
// account gets in before the last one has run.
#[test]
fn a_refusal_of_a_dacl_names_what_has_it_and_the_commands_that_fix_it() {
    let (root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();

    // Another group can read the file, and its directory would let everyone read a file that
    // inherits from it.
    icacls(&dir, &["/grant", "*S-1-1-0:(OI)(CI)R"]);
    icacls(&path, &["/grant", "*S-1-5-32-546:R"]);
    assert_refusal(
        read_private(&path, 3).map(drop),
        Refusal::Acl,
        "the DACL of the private file does not grant access to the process user alone; run \
         `icacls` on it with `/inheritance:r /grant:r <user>:F`, then with `/remove:g` for every \
         other account it still lists, and last with `/remove:d` for those still listed, where \
         <user> is the process user",
    );
    icacls(&path, &["/inheritance:r", "/grant:r", &grant("F")]);
    assert!(!dacl(&path).unwrap().contains(EVERYONE_ENTRY));
    icacls(&path, &["/remove:g", "*S-1-5-32-546"]);
    assert_eq!(read_private(&path, 3).unwrap(), b"old");

    // A denial stays until the grants are gone, so that no member of a granted group gets in.
    icacls(&path, &["/grant", "*S-1-5-32-545:R"]);
    icacls(&path, &["/deny", "*S-1-5-32-546:R"]);
    icacls(&path, &["/inheritance:r", "/grant:r", &grant("F")]);
    icacls(&path, &["/remove:g", "*S-1-5-32-545"]);
    icacls(&path, &["/remove:g", "*S-1-5-32-546"]);
    assert!(dacl(&path).unwrap().contains(";;;BG)"));
    read_private(&path, 3).unwrap_err();
    icacls(&path, &["/remove:d", "*S-1-5-32-546"]);
    assert_eq!(read_private(&path, 3).unwrap(), b"old");

    // Check the directory commands while the parent grants read access to everyone.
    icacls(&dir, &["/remove", "*S-1-1-0"]);
    icacls(root.path(), &["/grant", "*S-1-1-0:(OI)(CI)R"]);
    icacls(&dir, &["/grant", "*S-1-5-32-546:(OI)(CI)R"]);
    assert_refusal(
        check_private_dir(&dir),
        Refusal::Acl,
        "the DACL of the private directory does not grant access to the process user alone; run \
         `icacls` on it with `/inheritance:r /grant:r <user>:(OI)(CI)F`, then with `/remove:g` for \
         every other account it still lists, and last with `/remove:d` for those still listed, \
         where <user> is the process user",
    );
    icacls(&dir, &["/inheritance:r", "/grant:r", &grant("(OI)(CI)F")]);
    assert!(!dacl(&dir).unwrap().contains(EVERYONE_ENTRY));
    icacls(&dir, &["/remove:g", "*S-1-5-32-546"]);
    check_private_dir(&dir).unwrap();

    icacls(&path, &["/grant", "*S-1-1-0:R"]);
    assert_refusal(
        unpublished(replace_existing(&path, b"lost")),
        Refusal::Acl,
        "the document has a DACL that a replacement would not keep; check who its directory lets \
         in, because `icacls` with `/reset` gives the document the permissions of the directory",
    );
    icacls(&path, &["/reset"]);
    replace_existing(&path, b"new").unwrap();
}

// Another program's file usually has the DACL that it inherited, which the first command drops.
#[test]
fn an_inherited_dacl_needs_only_the_owner_and_the_first_command() {
    let root = tempdir().unwrap();
    icacls(root.path(), &["/grant", "*S-1-1-0:(OI)(CI)R"]);
    let path = root.path().join("state");
    fs::write(&path, b"old").unwrap();
    assert!(dacl(&path).unwrap().contains(";ID;FR;;;WD)"));
    assert_eq!(
        read_private(&path, 3).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );

    icacls(&path, &["/setowner", &env::var("USERNAME").unwrap()]);
    icacls(&path, &["/inheritance:r", "/grant:r", &grant("F")]);
    assert_eq!(read_private(&path, 3).unwrap(), b"old");
}

#[test]
fn a_refusal_of_an_owner_names_the_command_that_sets_it() {
    let (_root, dir) = private_dir().unwrap();
    let path = dir.join("state");
    write_private(&path, b"old").unwrap();
    let user = env::var("USERNAME").unwrap();
    let set_owner = |path: &Path| icacls(path, &["/setowner", &user]);

    // Only an elevated process can give a file to the Administrators group.
    let given = Command::new("icacls")
        .arg(&path)
        .args(["/setowner", "*S-1-5-32-544"])
        .status();
    if !matches!(&given, Ok(status) if status.success()) {
        eprintln!("skipping the file owner check without the right to set an owner: {given:?}");
        return;
    }

    assert_refusal(
        read_private(&path, 3).map(drop),
        Refusal::Owner,
        "the private file belongs to another user; run `icacls` on it with `/setowner <user>`, \
         where <user> is the process user",
    );
    set_owner(&path);
    assert_eq!(read_private(&path, 3).unwrap(), b"old");

    icacls(&path, &["/setowner", "*S-1-5-32-544"]);
    assert_refusal(
        unpublished(replace_existing(&path, b"lost")),
        Refusal::Owner,
        "the document belongs to another user, and a replacement would change its owner; run \
         `icacls` on it with `/setowner <user>`, where <user> is the process user",
    );
    set_owner(&path);

    // A sidecar may belong to Administrators, so it takes another group to be refused.
    icacls(&path, &["/setowner", "*S-1-5-32-545"]);
    assert_refusal(
        private_sidecar_metadata(&path).map(drop),
        Refusal::Owner,
        "the sidecar belongs to another user; run `icacls` on it with `/setowner <user>`, where \
         <user> is the process user",
    );
    set_owner(&path);
    private_sidecar_metadata(&path).unwrap();

    icacls(&dir, &["/setowner", "*S-1-5-32-544"]);
    assert_refusal(
        check_private_dir(&dir),
        Refusal::Owner,
        "the private directory belongs to another user; run `icacls` on it with `/setowner \
         <user>`, where <user> is the process user",
    );
    set_owner(&dir);
    check_private_dir(&dir).unwrap();
}

// Returns the DACL of `path` in the string form of Windows.
fn dacl(path: &Path) -> io::Result<String> {
    let security = GetNamedSecurityInfo(path, SE_FILE_OBJECT, Info::Dacl)?;
    let dacl = ConvertSecurityDescriptorToStringSecurityDescriptor(&security, Info::Dacl)?;

    Ok(dacl.to_string_lossy().into_owned())
}

fn grant(rights: &str) -> String {
    let user = env::var("USERNAME").unwrap_or_default();

    format!("{user}:{rights}")
}
