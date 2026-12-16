//! Only pane geometry and labels survive a Windows login. Never persist argv,
//! terminal data, environment, routing authority or credentials here.
use super::*;
use std::fs::File;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pane {
    name: String,
    workspace: String,
    cwd: PathBuf,
    cols: u16,
    rows: u16,
}
impl Pane {
    pub(super) fn from_info(info: &SessionInfo) -> Self {
        Self {
            name: info.name.clone(),
            workspace: info.workspace.clone(),
            cwd: info.cwd.clone(),
            cols: info.cols,
            rows: info.rows,
        }
    }
    fn options(self, shell: &Path) -> Result<StartOptions> {
        label(&self.name)?;
        label(&self.workspace)?;
        size(self.cols, self.rows)?;
        if !self.cwd.is_absolute() || !self.cwd.is_dir() {
            return Err("Saved working directory unavailable".into());
        }
        Ok(StartOptions {
            name: self.name,
            workspace: self.workspace,
            cwd: self.cwd,
            argv: vec![
                shell.to_string_lossy().into_owned(),
                "/D".into(),
                "/K".into(),
            ],
            environment: None,
            cols: self.cols,
            rows: self.rows,
            scrollback_rows: default_scrollback_rows(),
        })
    }
}
pub(super) struct Lease {
    path: PathBuf,
    _owner: File,
}
fn acquire(path: &Path) -> Result<File> {
    #[cfg(windows)]
    let file = crate::platform::open_private(path, true, false).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let file = File::options()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    #[cfg(windows)]
    crate::platform::lock_exclusive(&file, true).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: file owns the descriptor throughout the nonblocking call.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
    }
    Ok(file)
}
impl Lease {
    pub(super) fn begin(root: &Path, id: &str, pane: &Pane) -> Result<Self> {
        identity(id)?;
        let dir = root.join("reopen");
        ensure_private(&dir)?;
        let lock = dir.join(format!("{id}.lock"));
        save(&lock, &0)?;
        let lease = Self {
            path: dir.join(format!("{id}.pane")),
            _owner: acquire(&lock)?,
        };
        lease.update(pane)?;
        Ok(lease)
    }
    pub(super) fn update(&self, pane: &Pane) -> Result<()> {
        save(&self.path, pane)
    }
    pub(super) fn finish(self) {
        let lock = self.path.with_extension("lock");
        let _ = fs::remove_file(&self.path);
        drop(self);
        let _ = fs::remove_file(lock);
    }
}
fn recover(
    root: &Path,
    shell: &Path,
    mut launch: impl FnMut(StartOptions) -> Result<()>,
) -> Result<usize> {
    let dir = root.join("reopen");
    if !dir.exists() {
        return Ok(0);
    }
    validate_registry(&dir)?;
    let mut count = 0;
    for entry in fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .take(4096)
        .flatten()
    {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("pane") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if identity(id).is_err() {
            continue;
        }
        let Ok(owner) = acquire(&path.with_extension("lock")) else {
            continue;
        };
        let Ok(options) = read_private::<Pane>(&path).and_then(|p| p.options(shell)) else {
            continue;
        };
        // Claim before launch. A failed or interrupted launch must not loop
        // or duplicate an already created process on the next startup.
        let claimed = path.with_extension("pending");
        if fs::rename(&path, &claimed).is_err() {
            continue;
        }
        if let Err(error) = launch(options) {
            eprintln!("Windows pane recovery: launch not confirmed: {error}");
        } else {
            let _ = fs::remove_file(root.join(format!("{id}.json")));
            Lease {
                path: claimed,
                _owner: owner,
            }
            .finish();
            count += 1;
        }
    }
    Ok(count)
}
#[cfg(windows)]
pub(super) fn startup() -> Result<usize> {
    let shell = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing Windows directory")?)
        .join("System32")
        .join("cmd.exe");
    if !shell.is_absolute() || !shell.is_file() {
        return Err("System shell unavailable".into());
    }
    recover(&registry_dir()?, &shell, |options| {
        start(options).map(|_| ())
    })
}
#[test]
fn reboot_recovers_only_orphans_once_without_replaying_commands() {
    let root = std::env::temp_dir().join(random().unwrap());
    ensure_private(&root).unwrap();
    let mut info:SessionInfo=serde_json::from_value(json!({"name":"A","workspace":"first","cwd":root,"id":"x","generation":"y","command":"example","pid":1,"cols":80,"rows":24,"controlled":false})).unwrap();
    let mut leases = Vec::new();
    for i in 0..4 {
        info.name = format!("pane{i}");
        let pane = Pane::from_info(&info);
        let lease = Lease::begin(&root, &random().unwrap(), &pane).unwrap();
        lease.update(&pane).unwrap();
        leases.push(lease);
    }
    let shell = root.join("cmd.exe");
    assert_eq!(recover(&root, &shell, |_| panic!()).unwrap(), 0);
    leases.pop().unwrap().finish();
    drop(leases);
    assert_eq!(
        recover(&root, &shell, |o| {
            assert_eq!(o.workspace, "first");
            assert_eq!(
                o.argv,
                vec![
                    shell.to_string_lossy().to_string(),
                    "/D".into(),
                    "/K".into()
                ]
            );
            assert!(o.environment.is_none());
            Ok(())
        })
        .unwrap(),
        3
    );
    assert_eq!(recover(&root, &shell, |_| panic!()).unwrap(), 0);
    fs::remove_dir_all(root).unwrap();
}
