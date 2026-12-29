use globset::GlobBuilder;
use ignore::WalkBuilder;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

pub enum Failure {
    Usage(String),
    Io(String),
}

pub enum Input {
    Inline(usize, String),
    Stdin,
    Path(PathBuf),
}

pub enum Reader {
    File(File),
    Stdin(io::Stdin),
}

impl Read for Reader {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::File(file) => file.read(bytes),
            Self::Stdin(stdin) => stdin.read(bytes),
        }
    }
}

impl Input {
    pub fn name(&self) -> String {
        match self {
            Self::Inline(i, _) => format!("<inline:{i}>"),
            Self::Stdin => "<stdin>".into(),
            Self::Path(path) => path.display().to_string(),
        }
    }

    pub fn read(self, files: &mut Files) -> io::Result<Option<String>> {
        if let Self::Inline(_, text) = self {
            return Ok(Some(text));
        }
        let mut bytes = Vec::new();
        let Some(mut reader) = self.open(files)? else {
            return Ok(None);
        };
        reader.read_to_end(&mut bytes)?;
        decode(bytes).map(Some)
    }

    pub fn open(self, files: &mut Files) -> io::Result<Option<Reader>> {
        match self {
            Self::Inline(..) => unreachable!("inline inputs are plain DAX"),
            Self::Stdin => {
                if !files.insert(identity(same_file::Handle::stdin()?)?) {
                    return Ok(None);
                }
                Ok(Some(Reader::Stdin(io::stdin())))
            }
            Self::Path(path) => {
                if !path.metadata()?.is_file() {
                    return Err(io::Error::other(
                        "expected a file; use --recursive for directories",
                    ));
                }
                let file = File::open(path)?;
                if !files.insert(identity(same_file::Handle::from_file(file.try_clone()?)?)?) {
                    return Ok(None);
                }
                Ok(Some(Reader::File(file)))
            }
        }
    }
}

// Avoid keeping a descriptor open per input on Unix. Windows file indices
// are only guaranteed unique while the corresponding handles remain open.
#[cfg(unix)]
type Identity = (u64, u64);
#[cfg(unix)]
fn identity(handle: same_file::Handle) -> io::Result<Identity> {
    use std::os::unix::fs::MetadataExt;
    let metadata = handle.as_file().metadata()?;
    Ok((metadata.dev(), metadata.ino()))
}
#[cfg(not(unix))]
type Identity = same_file::Handle;
#[cfg(not(unix))]
fn identity(handle: same_file::Handle) -> io::Result<Identity> {
    Ok(handle)
}

pub type Files = HashSet<Identity>;

pub fn guard_output(path: &Path, files: &Files) -> io::Result<()> {
    if path.try_exists()? {
        if !path.is_file() {
            return Err(io::Error::other("expected a regular output file"));
        }
        if files.contains(&identity(same_file::Handle::from_path(path)?)?) {
            return Err(io::Error::other("refusing to overwrite an input file"));
        }
    }
    Ok(())
}

fn decode(bytes: Vec<u8>) -> io::Result<String> {
    let invalid = |reason| io::Error::new(io::ErrorKind::InvalidData, reason);
    let decode_unit = match bytes.get(..2) {
        Some([0xff, 0xfe]) => u16::from_le_bytes,
        Some([0xfe, 0xff]) => u16::from_be_bytes,
        _ => {
            let mut text = String::from_utf8(bytes).map_err(|_| invalid("invalid UTF-8"))?;
            if text.starts_with('\u{feff}') {
                text.remove(0);
            }
            return Ok(text);
        }
    };
    let (pairs, remainder) = bytes[2..].as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(invalid("truncated UTF-16 code unit"));
    }
    let units = pairs.iter().copied().map(decode_unit);
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| invalid("invalid UTF-16"))
}

// Only normal path components can be patterns. In particular, the question
// mark in the Windows verbatim prefix is part of the volume name.
fn has_glob(path: &Path) -> bool {
    path.components().any(|part| {
        matches!(part, Component::Normal(name) if name.to_string_lossy().contains(['*', '?', '[', '{']))
    })
}

pub fn expand(inputs: Vec<Input>, recursive: bool) -> Vec<Result<Input, Failure>> {
    let mut expanded = Vec::new();
    for input in inputs {
        let Input::Path(path) = input else {
            expanded.push(Ok(input));
            continue;
        };
        if let Err(error) = expand_path(path, recursive, &mut expanded) {
            expanded.push(Err(error));
        }
    }
    expanded
}

fn expand_path(
    path: PathBuf,
    recursive: bool,
    expanded: &mut Vec<Result<Input, Failure>>,
) -> Result<(), Failure> {
    let mut root = path.as_path();
    let pattern = if path.is_dir() && recursive {
        "**/*.dax".to_owned()
    } else if path.exists() || !has_glob(&path) {
        expanded.push(Ok(Input::Path(path)));
        return Ok(());
    } else {
        // Start walking at the longest literal prefix, not the filesystem root.
        while has_glob(root) {
            root = root.parent().unwrap();
        }
        let suffix = path.strip_prefix(root).unwrap();
        let glob = suffix.to_string_lossy();
        if !recursive && glob.contains("**") {
            return Err(Failure::Usage(format!(
                "{}: ** requires --recursive",
                path.display()
            )));
        }
        if recursive && suffix.components().count() == 1 {
            format!("**/{glob}")
        } else {
            glob.into_owned()
        }
    };
    // WalkBuilder treats a bare "-" as stdin. It is a literal directory
    // in a pattern like -/*.dax, never a second stdin request.
    let prefix = root;
    let walk_root = if prefix.as_os_str().is_empty() || prefix == Path::new("-") {
        Path::new(".").join(prefix)
    } else {
        prefix.to_owned()
    };
    let matcher = GlobBuilder::new(&pattern)
        .literal_separator(true)
        .case_insensitive(cfg!(windows) || path.is_dir())
        .build()
        .map_err(|e| Failure::Usage(format!("{}: {e}", path.display())))?
        .compile_matcher();
    let walker = WalkBuilder::new(&walk_root)
        .standard_filters(false)
        .git_ignore(recursive)
        .parents(recursive)
        .require_git(false)
        .filter_entry(|e| e.file_name() != ".git")
        .max_depth((!pattern.contains("**")).then(|| Path::new(&pattern).components().count()))
        .build();
    let mut matches = Vec::new();
    for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                expanded.push(Err(Failure::Io(error.to_string())));
                continue;
            }
        };
        if let Some(error) = entry.error() {
            expanded.push(Err(Failure::Io(error.to_string())));
        }
        let file = entry.path();
        let relative = file
            .strip_prefix(&walk_root)
            .map_err(|e| Failure::Io(e.to_string()))?;
        if !file.is_dir() && matcher.is_match(relative) {
            matches.push(prefix.join(relative));
        }
    }
    if matches.is_empty() {
        return Err(Failure::Io(format!(
            "{}: no matching files",
            path.display()
        )));
    }
    matches.sort();
    expanded.extend(matches.into_iter().map(|p| Ok(Input::Path(p))));
    Ok(())
}
