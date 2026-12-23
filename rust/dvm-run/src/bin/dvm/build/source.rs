use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use dvm_run::api::{BuildSource, Installable, NewBuild};
use flate2::Compression;
use flate2::write::GzEncoder;

use crate::Result;

pub struct Resolved {
    pub installable: Installable,
    /// The files a local installable is of.
    pub tree: Option<Tree>,
}

/// The files Nix would read of a local flake: those git tracks, as they are
/// in the checkout, or, outside of git, all of them.
pub struct Tree {
    root: PathBuf,
    entries: Vec<Entry>,
    source: BuildSource,
}

struct Entry {
    path: PathBuf,
    kind: Kind,
}

enum Kind {
    File {
        executable: bool,
    },
    Link,
    /// A submodule, whose files Nix doesn't read either.
    EmptyDirectory,
}

pub fn resolve(reference: &str) -> Result<Resolved> {
    let (flake, package) = reference.split_once('#').unwrap_or((reference, ""));
    let local = flake.strip_prefix("path:").unwrap_or(flake);
    if local.contains(':') {
        return Ok(Resolved {
            installable: Installable::parse(reference)?,
            tree: None,
        });
    }
    let path = Path::new(if local.is_empty() { "." } else { local });
    if !path.is_absolute() && !path.starts_with(".") && !path.starts_with("..") {
        return Err(format!(
            "{flake:?} is a name in your flake registry, which isn't pinned: use \
             github:owner/repo/<commit>#package, or ./{flake} for a directory"
        )
        .into());
    }
    let given = fs::canonicalize(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let checkout = given.ancestors().find(|it| it.join(".git").exists());
    let flake = given
        .ancestors()
        .take_while(|it| checkout.is_none_or(|root| it.starts_with(root)))
        .find(|it| it.join("flake.nix").is_file())
        .ok_or_else(|| format!("{} has no flake.nix", given.display()))?;
    let root = checkout.unwrap_or(flake);
    let tree = if checkout.is_some() {
        Tree::tracked(root)?
    } else {
        Tree::whole(root)?
    };
    let directory = flake.strip_prefix(root)?;
    let definition = directory.join("flake.nix");
    if !tree.entries.iter().any(|entry| entry.path == definition) {
        return Err(format!(
            "git doesn't track {}: run git add on it",
            definition.display()
        )
        .into());
    }
    let directory = slashed(directory)?;
    let flake = if directory.is_empty() {
        ".".to_owned()
    } else {
        format!("./{directory}")
    };
    Ok(Resolved {
        installable: Installable::parse(&format!("{flake}#{package}"))?,
        tree: Some(tree),
    })
}

impl Tree {
    fn tracked(root: &Path) -> Result<Self> {
        let mut entries: Vec<Entry> = Vec::new();
        for line in git(root, &["ls-files", "-z", "--stage"])?.split(|&b| b == 0) {
            let Some(tab) = line.iter().position(|&b| b == b'\t') else {
                continue;
            };
            let path = native(&line[tab + 1..])?;
            // An unmerged file is listed once a side.
            if entries.last().is_some_and(|last| last.path == path) {
                continue;
            }
            let kind = if line.starts_with(b"160000") {
                Kind::EmptyDirectory
            } else {
                match Kind::of(&root.join(&path), line.starts_with(b"100755"))? {
                    Some(kind) => kind,
                    None => continue,
                }
            };
            entries.push(Entry { path, kind });
        }
        let changes = [
            "status",
            "--porcelain",
            "--untracked-files=no",
            "--ignore-submodules=all",
        ];
        let dirty = !git(root, &changes)?.is_empty();
        let head = git(root, &["log", "-1", "--format=%H %ct"]).unwrap_or_default();
        let head = String::from_utf8(head)?;
        let (commit, modified) = match head.trim().split_once(' ') {
            Some((commit, seconds)) => (Some(commit.to_owned()), seconds.parse()?),
            None => (None, 0),
        };
        let shallow = git(root, &["rev-parse", "--is-shallow-repository"])?;
        let commits = if commit.is_some() && shallow.starts_with(b"false") {
            let count = git(root, &["rev-list", "--count", "HEAD"])?;
            Some(str::from_utf8(&count)?.trim().parse()?)
        } else {
            None
        };
        Ok(Self {
            source: BuildSource {
                name: name_of(root),
                commit,
                commits,
                dirty,
                modified,
            },
            root: root.to_owned(),
            entries,
        })
    }

    fn whole(root: &Path) -> Result<Self> {
        let mut entries = Vec::new();
        let mut modified = 0;
        let mut directories = vec![PathBuf::new()];
        while let Some(directory) = directories.pop() {
            let mut empty = true;
            for entry in fs::read_dir(root.join(&directory))? {
                let path = directory.join(entry?.file_name());
                let there = root.join(&path);
                let changed = fs::symlink_metadata(&there)?.modified()?;
                modified = modified.max(changed.duration_since(UNIX_EPOCH)?.as_secs());
                empty = false;
                match Kind::of(&there, false)? {
                    Some(kind) => entries.push(Entry { path, kind }),
                    None => directories.push(path),
                }
            }
            if empty && directory != Path::new("") {
                entries.push(Entry {
                    path: directory,
                    kind: Kind::EmptyDirectory,
                });
            }
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(Self {
            source: BuildSource {
                name: name_of(root),
                commit: None,
                commits: None,
                dirty: false,
                modified,
            },
            root: root.to_owned(),
            entries,
        })
    }

    pub fn pack(self) -> Result<(BuildSource, Vec<u8>)> {
        let packed = Bounded(Vec::new());
        let mut archive = tar::Builder::new(GzEncoder::new(packed, Compression::default()));
        for Entry { path, kind } in &self.entries {
            let there = self.root.join(path);
            self.append(&mut archive, path, &there, kind)
                .map_err(|error| format!("{}: {error}", there.display()))?;
        }
        let Bounded(bytes) = archive.into_inner()?.finish()?;
        let changes = if self.source.dirty {
            ", with uncommitted changes"
        } else {
            ""
        };
        eprintln!(
            "Sending {}: {} files, {} KiB compressed{changes}",
            self.root.display(),
            self.entries.len(),
            bytes.len().div_ceil(1024)
        );
        Ok((self.source, bytes))
    }

    fn append<W: Write>(
        &self,
        archive: &mut tar::Builder<W>,
        path: &Path,
        there: &Path,
        kind: &Kind,
    ) -> io::Result<()> {
        let mut header = tar::Header::new_gnu();
        header.set_mtime(0);
        header.set_size(0);
        match kind {
            Kind::File { executable } => {
                let file = fs::File::open(there)?;
                header.set_mode(if *executable { 0o755 } else { 0o644 });
                header.set_size(file.metadata()?.len());
                archive.append_data(&mut header, path, file)
            }
            Kind::Link => {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_mode(0o777);
                archive.append_link(&mut header, path, fs::read_link(there)?)
            }
            Kind::EmptyDirectory => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                archive.append_data(&mut header, path, io::empty())
            }
        }
    }
}

impl Kind {
    /// `None` for a directory, and for a file deleted but still tracked.
    fn of(path: &Path, tracked_executable: bool) -> Result<Option<Self>> {
        let there = match fs::symlink_metadata(path) {
            Ok(there) => there,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(format!("{}: {error}", path.display()).into()),
        };
        if there.is_symlink() {
            Ok(Some(Self::Link))
        } else if there.is_dir() {
            Ok(None)
        } else if there.is_file() {
            #[cfg(unix)]
            let executable = {
                let _ = tracked_executable;
                std::os::unix::fs::PermissionsExt::mode(&there.permissions()) & 0o100 != 0
            };
            #[cfg(not(unix))]
            let executable = tracked_executable;
            Ok(Some(Self::File { executable }))
        } else {
            Err(format!("{} isn't a file, link or directory", path.display()).into())
        }
    }
}

/// Refuses to grow past what dvm.run takes, so that a directory that is far
/// too big fails early.
struct Bounded(Vec<u8>);

impl Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len() + bytes.len() > NewBuild::MOST_SOURCE_BYTES {
            return Err(io::Error::other(format!(
                "the source is over {} MiB compressed, the most a build takes",
                NewBuild::MOST_SOURCE_BYTES >> 20
            )));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn git(root: &Path, arguments: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .map_err(|error| format!("git, which says what {} has: {error}", root.display()))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let problem = String::from_utf8_lossy(&output.stderr);
    Err(format!("git {}: {}", arguments[0], problem.trim()).into())
}

fn native(path: &[u8]) -> Result<PathBuf> {
    #[cfg(unix)]
    return Ok(PathBuf::from(
        <OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(path),
    ));
    #[cfg(not(unix))]
    return Ok(PathBuf::from(OsStr::new(str::from_utf8(path)?)));
}

fn slashed(directory: &Path) -> Result<String> {
    let steps: Option<Vec<_>> = directory.iter().map(OsStr::to_str).collect();
    let steps = steps.ok_or_else(|| format!("{} isn't UTF-8", directory.display()))?;
    Ok(steps.join("/"))
}

fn name_of(root: &Path) -> String {
    root.file_name()
        .map_or("source".into(), OsStr::to_string_lossy)
        .into_owned()
}
