use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use dvm_run::api::BuildOutput;
use tempfile::{Builder, NamedTempFile, TempDir, TempPath};

use crate::Result;

/// The links a build leaves to its outputs, as `nix build` does: one at the
/// path given, and one beside it for each other output, with its name
/// appended. Each build's files are in a directory of their own in the
/// user's cache, so no build replaces anything but links.
pub struct Links {
    directory: PathBuf,
    name: String,
}

impl Links {
    pub fn at(out: &Path) -> Result<Self> {
        let (directory, name) = split(out)?;
        let links = Self { directory, name };
        links.check("out")?;
        Ok(links)
    }

    fn path_of(&self, output: &str) -> PathBuf {
        self.directory.join(match output {
            "out" => self.name.clone(),
            _ => format!("{}-{output}", self.name),
        })
    }

    /// Whether a link is there to be replaced. What is there and isn't one
    /// is the user's own.
    fn check(&self, output: &str) -> Result<bool> {
        let path = self.path_of(output);
        match fs::symlink_metadata(&path) {
            Ok(there) if there.is_symlink() => Ok(true),
            Ok(_) => Err(format!(
                "{} exists and isn't a link: move it, or give another --out",
                path.display()
            )
            .into()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("{}: {error}", path.display()).into()),
        }
    }

    pub fn check_all(&self, outputs: &[BuildOutput]) -> Result<()> {
        for output in outputs {
            self.check(&output.name)?;
        }
        Ok(())
    }

    /// Unpacks the archive and links to what it holds, once all of it is
    /// there.
    pub fn install(&self, archive: fs::File, outputs: &[BuildOutput]) -> Result<Vec<PathBuf>> {
        make(&self.directory)?;
        let unpacked = cache()?;
        let compressed = flate2::read::GzDecoder::new(archive);
        tar::Archive::new(compressed).unpack(unpacked.path())?;
        let mut links = Vec::new();
        for output in outputs {
            let made = unpacked.path().join(output.link());
            fs::symlink_metadata(&made)
                .map_err(|_| format!("the artifact lacks the output {}", output.name))?;
            let link = Builder::new()
                .prefix(".dvm-")
                .make_in(&self.directory, |path| link(&made, path))?;
            links.push((link.into_temp_path(), &output.name));
        }
        self.check_all(outputs)?;
        // From the first link on, a link may lead there.
        let _ = unpacked.keep();
        links
            .into_iter()
            .map(|(link, output)| self.publish(link, output))
            .collect()
    }

    fn publish(&self, link: TempPath, output: &str) -> Result<PathBuf> {
        let path = self.path_of(output);
        let published = if self.check(output)? {
            link.persist(&path)
        } else {
            link.persist_noclobber(&path)
        };
        published.map_err(|error| format!("{}: {}", path.display(), error.error))?;
        Ok(path)
    }
}

/// A file that becomes `path` only once it is whole.
pub struct Archive {
    path: PathBuf,
}

impl Archive {
    pub fn at(path: PathBuf) -> Result<Self> {
        let (directory, name) = split(&path)?;
        let path = directory.join(name);
        match fs::symlink_metadata(&path) {
            Ok(there) if !there.is_file() => {
                Err(format!("{} exists and isn't a file", path.display()).into())
            }
            _ => Ok(Self { path }),
        }
    }

    pub fn staged(&self) -> Result<NamedTempFile> {
        let directory = self.path.parent().unwrap_or(Path::new(""));
        make(directory)?;
        let mut builder = Builder::new();
        builder.prefix(".dvm-");
        #[cfg(unix)]
        builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
        Ok(builder.tempfile_in(directory)?)
    }

    pub fn publish(self, staged: NamedTempFile) -> Result<PathBuf> {
        staged
            .persist(&self.path)
            .map_err(|error| format!("{}: {}", self.path.display(), error.error))?;
        Ok(self.path)
    }
}

/// The path's directory, empty for the current one, and its last name.
fn split(path: &Path) -> Result<(PathBuf, String)> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} doesn't name a file", path.display()))?;
    let directory = path.parent().unwrap_or(Path::new("")).to_owned();
    Ok((directory, name.to_owned()))
}

/// A new directory for one build's files, removed unless it is kept.
fn cache() -> Result<TempDir> {
    let cache = match std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from) {
        Some(cache) if cache.is_absolute() => cache,
        _ => std::env::home_dir()
            .ok_or("no home directory to keep the outputs in")?
            .join(".cache"),
    };
    let builds = cache.join("dvm").join("builds");
    make(&builds)?;
    Ok(TempDir::new_in(builds)?)
}

#[cfg(unix)]
fn link(target: &Path, path: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

#[cfg(windows)]
fn link(target: &Path, path: &Path) -> io::Result<()> {
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, path)
    } else {
        std::os::windows::fs::symlink_file(target, path)
    }
}

fn make(directory: &Path) -> Result<()> {
    fs::create_dir_all(directory)
        .map_err(|error| format!("{}: {error}", directory.display()).into())
}
