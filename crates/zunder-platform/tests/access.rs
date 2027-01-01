use std::fs;
use zunder_platform::access::{
    check_private, create_private, dir_exposed, file_exposed, installation, open_file,
};

#[test]
fn private_staging_never_reuses_a_shared_directory() {
    let temp = tempfile::tempdir().unwrap();
    let dir = installation(temp.path()).unwrap();
    let stage = dir.join("stage");
    create_private(&stage).unwrap();
    check_private(&stage).unwrap();
    assert!(create_private(&stage).is_err());
    let file = stage.join("binary");
    fs::write(&file, b"verified").unwrap();
    assert!(!file_exposed(&open_file(&file).unwrap()).unwrap());
    assert!(!dir_exposed(&stage).unwrap());
    assert!(open_file(&stage).is_err());
}

#[cfg(unix)]
#[test]
fn only_ancestors_may_be_sticky_and_writable() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().join("parent");
    let leaf = parent.join("leaf");
    fs::create_dir_all(&leaf).unwrap();
    let link = temp.path().join("link");
    symlink(&leaf, &link).unwrap();
    let checked = installation(&link).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(temp.path(), &link).unwrap();
    assert_eq!(checked, leaf.canonicalize().unwrap());
    let mode = |path: &std::path::Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap()
    };
    mode(&parent, 0o775);
    assert!(dir_exposed(&parent).unwrap());
    assert!(installation(&checked).is_err());
    mode(&parent, 0o1777);
    installation(&checked).unwrap();
    for bits in [0o775, 0o1777, 0o757] {
        mode(&leaf, bits);
        assert!(installation(&checked).is_err());
        assert!(check_private(&checked).is_err());
        assert_eq!(
            fs::metadata(&leaf).unwrap().permissions().mode() & 0o7777,
            bits
        );
    }
    let file = leaf.join("binary");
    fs::write(&file, b"old").unwrap();
    mode(&file, 0o775);
    assert!(file_exposed(&fs::File::open(&file).unwrap()).unwrap());
    assert!(open_file(&file).is_err());
    mode(&file, 0o755);
    fs::hard_link(&file, leaf.join("alias")).unwrap();
    assert!(open_file(&file).is_err());
}
