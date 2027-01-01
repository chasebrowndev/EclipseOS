// SPDX-License-Identifier: AGPL-3.0-only

//! `fog.kdl` in ec-fogd (FOG §Configuration): loaded at start, applied, and
//! hot-reloaded from an inotify watch on the config directory. The watch is
//! its own, separate from the listing watcher. The keyboard shortcuts come
//! from `abyss.kdl`'s `fog` block, so that file is watched too. A rejected
//! file is logged and broadcast as [`Reply::ConfigError`]; the last valid
//! config stays active.

use std::ffi::OsString;
use std::io;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use ec_fog_config::{Config, Error, KeyPairs, Live};
use ec_fog_proto::{Reply, Sort, SortKey};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use rustix::io::Errno;

use crate::Daemon;

/// The files Fog's config is read from: `fog.kdl`, and the abyss config
/// files whose `fog` block sets the shortcuts.
#[derive(Debug, Clone)]
pub struct Sources {
    pub fog: PathBuf,
    pub abyss: Vec<PathBuf>,
}

impl Sources {
    /// This machine's files: `fog` and the abyss files on the search path.
    pub fn system(fog: PathBuf) -> Sources {
        Sources {
            fog,
            abyss: ec_fog_config::abyss_files(),
        }
    }

    /// The shortcuts as `abyss.kdl` states them, refusals logged.
    fn keys(&self) -> Vec<(String, String)> {
        let (keys, refused) = ec_fog_config::abyss_keys(&self.abyss);
        warn_all(&refused);
        keys
    }
}

/// Load `path` (defaults if it is missing or rejected), apply it to `daemon`
/// and start watching it. Watch failures are logged: Fog runs on without
/// hot reload rather than not at all.
pub fn start(daemon: &Arc<Daemon>, path: PathBuf) -> Live {
    start_with(daemon, Sources::system(path))
}

/// [`start`] over explicit files.
pub fn start_with(daemon: &Arc<Daemon>, src: Sources) -> Live {
    let keys = src.keys();
    let live = Live::new(match ec_fog_config::load(&src.fog, &keys) {
        Ok(c) => c,
        Err(e) => {
            rejected(daemon, &e);
            fallback(&keys)
        }
    });
    warn_all(&live.current().warnings);
    apply(daemon, live.current());
    let fog = src.fog.clone();
    if let Err(e) = watch(daemon.clone(), src, live.clone()) {
        tracing::warn!(path = %fog.display(), error = %e, "fog config hot reload unavailable");
    }
    live
}

/// The defaults, with the shortcuts of `keys`.
fn fallback(keys: &KeyPairs) -> Config {
    ec_fog_config::parse_with("", keys).unwrap_or_else(|_| ec_fog_config::defaults())
}

fn warn_all(warnings: &[String]) {
    for w in warnings {
        tracing::warn!("{w}");
    }
}

/// Push the config's daemon-side settings into `daemon`.
pub fn apply(daemon: &Daemon, c: &Config) {
    let p = &c.performance;
    daemon.cache().set_limits(p.cache_dirs, p.cache_bytes());
    daemon.set_default_sort(default_sort(&c.view));
    daemon.set_thumbnail_workers(match p.thumbnail_workers {
        ec_fog_config::Workers::Auto => crate::thumb::auto_workers(),
        ec_fog_config::Workers::Count(n) => n,
    });
}

/// `view { sort "<key>" dirs-first=… }` as the wire sort. Names always
/// compare naturally in `ec-fogd`.
pub fn default_sort(v: &ec_fog_config::View) -> Sort {
    Sort {
        key: match v.sort {
            ec_fog_config::SortKey::Name => SortKey::Name,
            ec_fog_config::SortKey::Size => SortKey::Size,
            ec_fog_config::SortKey::Modified => SortKey::Modified,
            ec_fog_config::SortKey::Type => SortKey::Type,
        },
        reverse: false,
        dirs_first: v.dirs_first,
    }
}

/// Re-read the files into `live`; on a change apply it and broadcast the
/// text and shortcuts as [`Reply::ConfigReloaded`], so running UIs restyle
/// and rebind; on error log and broadcast, leaving `live` as it was.
pub fn reload(daemon: &Daemon, src: &Sources, live: &mut Live) {
    let keys = src.keys();
    let res = ec_fog_config::read(&src.fog).and_then(|text| {
        let changed = live.apply(ec_fog_config::parse_with(&text, &keys))?;
        Ok(changed.then_some(text))
    });
    match res {
        Ok(Some(text)) => {
            warn_all(&live.current().warnings);
            apply(daemon, live.current());
            tracing::info!(path = %src.fog.display(), "fog config reloaded");
            daemon.broadcast(Reply::ConfigReloaded { text, keys });
        }
        Ok(None) => {}
        Err(e) => rejected(daemon, &e),
    }
}

fn rejected(daemon: &Daemon, e: &Error) {
    tracing::warn!(error = %e, "fog config rejected; previous config stays active");
    daemon.broadcast(Reply::ConfigError {
        line: e.line,
        col: e.col,
        msg: e.msg.clone(),
    });
}

/// Watch the directory of `src.fog` (created if missing) on a dedicated
/// thread and reload whenever `fog.kdl`, or an abyss file in that directory,
/// is written, renamed into place or removed. An abyss file elsewhere (the
/// system layers) is read at start only.
pub fn watch(
    daemon: Arc<Daemon>,
    src: Sources,
    mut live: Live,
) -> io::Result<thread::JoinHandle<()>> {
    let (Some(dir), Some(name)) = (src.fog.parent(), src.fog.file_name()) else {
        return Err(Errno::INVAL.into());
    };
    let dir = dir.to_owned();
    let mut names: Vec<OsString> = vec![name.to_owned()];
    names.extend(
        src.abyss
            .iter()
            .filter(|p| p.parent() == Some(dir.as_path()))
            .filter_map(|p| p.file_name().map(OsString::from)),
    );
    std::fs::create_dir_all(&dir)?;
    let fd = inotify::init(CreateFlags::CLOEXEC)?;
    inotify::add_watch(
        &fd,
        dir,
        WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::MOVED_FROM
            | WatchFlags::DELETE
            | WatchFlags::ONLYDIR,
    )?;
    thread::Builder::new()
        .name("ec-fog-config".into())
        .spawn(move || {
            let mut buf = [MaybeUninit::uninit(); 4096];
            let mut rd = inotify::Reader::new(&fd, &mut buf);
            loop {
                let hit = match rd.next() {
                    Ok(ev) => {
                        ev.events().contains(ReadFlags::QUEUE_OVERFLOW)
                            || ev
                                .file_name()
                                .is_some_and(|n| names.iter().any(|f| n.to_bytes() == f.as_bytes()))
                    }
                    Err(Errno::INTR) => continue,
                    Err(e) => {
                        tracing::warn!(error = %e, "fog config watch ended");
                        return;
                    }
                };
                if hit {
                    reload(&daemon, &src, &mut live);
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn hot_reload_applies_and_rejects() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("eclipse").join("fog.kdl");
        // Not `local()`: tests never open the real journal.
        let daemon = Arc::new(Daemon::new(
            Box::new(crate::LocalBackend),
            crate::Cache::default(),
        ));
        let mut events = daemon.subscribe();

        // No abyss files: the shortcuts are the defaults, and the test never
        // reads the machine's own abyss.kdl.
        let src = Sources {
            fog: path.clone(),
            abyss: Vec::new(),
        };
        let live = start_with(&daemon, src);
        assert_eq!(live.current(), &ec_fog_config::defaults());

        let text = "performance { cache-dirs 3 }\nappearance { reduce-motion #true; }\n";
        std::fs::write(&path, text).unwrap();
        let t0 = std::time::Instant::now();
        while daemon.cache().max_dirs() != 3 {
            assert!(t0.elapsed() < Duration::from_secs(5), "reload not applied");
            thread::sleep(Duration::from_millis(10));
        }
        // Running UIs are told, with the text they lay over the defaults.
        let t0 = std::time::Instant::now();
        let pushed = loop {
            match events.try_recv() {
                Ok(Reply::ConfigReloaded { text, .. }) => break text,
                Ok(r) => panic!("unexpected {r:?}"),
                Err(_) => {
                    assert!(t0.elapsed() < Duration::from_secs(5), "no ConfigReloaded");
                    thread::sleep(Duration::from_millis(10));
                }
            }
        };
        assert_eq!(pushed, text);
        let over = ec_fog_config::parse(&pushed).unwrap();
        assert!(over.appearance.reduce_motion && !over.appearance.reduce_transparency);
        assert_eq!(over.performance.cache_dirs, 3);

        std::fs::write(&path, "performance { cache-dirs 3 }\nbogus\n").unwrap();
        let t0 = std::time::Instant::now();
        let reply = loop {
            match events.try_recv() {
                Ok(r) => break r,
                Err(_) => {
                    assert!(t0.elapsed() < Duration::from_secs(5), "no ConfigError");
                    thread::sleep(Duration::from_millis(10));
                }
            }
        };
        match reply {
            Reply::ConfigError { line, col, .. } => assert_eq!((line, col), (2, 1)),
            r => panic!("unexpected {r:?}"),
        }
        assert_eq!(daemon.cache().max_dirs(), 3, "old config stays active");
    }

    /// A `fog` block in abyss.kdl reloads the shortcuts, with no fog.kdl
    /// change, and the push carries them.
    #[test]
    fn abyss_fog_block_reloads_the_shortcuts() {
        let tmp = tempfile::tempdir().unwrap();
        let fog = tmp.path().join("eclipse").join("fog.kdl");
        let abyss = tmp.path().join("eclipse").join("abyss.kdl");
        std::fs::create_dir_all(abyss.parent().unwrap()).unwrap();
        let daemon = Arc::new(Daemon::new(
            Box::new(crate::LocalBackend),
            crate::Cache::default(),
        ));
        let mut events = daemon.subscribe();
        let _live = start_with(
            &daemon,
            Sources {
                fog,
                abyss: vec![abyss.clone()],
            },
        );
        std::fs::write(&abyss, "fog { bind { view-list \"ctrl+alt+1\" } }\n").unwrap();
        let t0 = std::time::Instant::now();
        let keys = loop {
            match events.try_recv() {
                Ok(Reply::ConfigReloaded { keys, .. }) => break keys,
                Ok(r) => panic!("unexpected {r:?}"),
                Err(_) => {
                    assert!(t0.elapsed() < Duration::from_secs(5), "no ConfigReloaded");
                    thread::sleep(Duration::from_millis(10));
                }
            }
        };
        assert!(keys.contains(&("view-list".into(), "ctrl+alt+1".into())));
        assert!(keys.contains(&("view-grid".into(), "ctrl+2".into())));
    }
}
