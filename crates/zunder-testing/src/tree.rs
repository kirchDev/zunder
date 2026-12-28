use crate::{Fault, Field};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
};

#[derive(PartialEq, Eq, Clone)]
pub struct FileState {
    pub content: Vec<u8>,
    pub mode: u32,
}

pub type Tree = BTreeMap<PathBuf, FileState>;

pub(crate) fn restore(root: &Path, files: &Tree) -> Result<(), Fault> {
    fs::create_dir(root)?;
    for (name, file) in files {
        if !name.components().all(|c| matches!(c, Component::Normal(_))) || name.starts_with(".git")
        {
            return Err(Fault::Input);
        }
        let path = root.join(name);
        fs::create_dir_all(path.parent().ok_or(Fault::Input)?)?;
        fs::write(&path, &file.content)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(file.mode))?;
    }
    Ok(())
}

pub(crate) fn snapshot(root: &Path) -> Result<Tree, Fault> {
    fn walk(root: &Path, dir: &Path, files: &mut Tree) -> Result<(), Fault> {
        if !fs::symlink_metadata(root.join(dir))?.is_dir() {
            return Err(Fault::Capture);
        }
        for entry in fs::read_dir(root.join(dir))? {
            let path = dir.join(entry?.file_name());
            if path == Path::new(".git") {
                continue;
            }
            let full = root.join(&path);
            let meta = fs::symlink_metadata(&full)?;
            if meta.is_dir() {
                walk(root, &path, files)?;
            } else if meta.is_file() {
                files.insert(
                    path,
                    FileState {
                        content: fs::read(full)?,
                        mode: meta.permissions().mode() & 0o7777,
                    },
                );
            } else {
                return Err(Fault::Capture);
            }
        }
        Ok(())
    }
    let mut files = Tree::new();
    walk(root, Path::new(""), &mut files)?;
    Ok(files)
}

pub(crate) fn differences(expected: &Tree, actual: &Tree, fields: &mut Vec<Field>) {
    for path in expected
        .keys()
        .chain(actual.keys())
        .collect::<BTreeSet<_>>()
    {
        match (expected.get(path), actual.get(path)) {
            (None, Some(_)) => fields.push(Field::Created),
            (Some(_), None) => fields.push(Field::Deleted),
            (Some(a), Some(b)) => {
                if a.mode != b.mode {
                    fields.push(Field::Mode)
                }
                if a.content != b.content {
                    fields.push(Field::Content)
                }
            }
            (None, None) => unreachable!(),
        }
    }
}
