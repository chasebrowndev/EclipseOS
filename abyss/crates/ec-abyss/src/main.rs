// SPDX-License-Identifier: AGPL-3.0-only
//! abyss — the EclipseOS compositor.
//!
//! Startup order follows COMP-01 §5. Phase 1 milestone 1 wires only what a
//! nested (winit) session needs: logging, the Wayland display and core
//! globals, the public socket, one seat, and a render loop.

use ec_abyss::{backend, config};

use anyhow::Result;
use tracing_subscriber::{prelude::*, EnvFilter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackendKind {
    #[cfg(feature = "winit")]
    Winit,
    #[cfg(feature = "drm")]
    Drm,
    #[cfg(feature = "headless")]
    Headless,
}

#[cfg(not(any(feature = "winit", feature = "drm", feature = "headless")))]
compile_error!("ec-abyss needs at least one backend feature: winit, drm or headless");

/// Nest under an existing session when there is one; otherwise drive KMS.
fn default_backend() -> BackendKind {
    let nested = std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_some();
    let _ = nested;
    #[cfg(all(feature = "winit", feature = "drm"))]
    return if nested {
        BackendKind::Winit
    } else {
        BackendKind::Drm
    };
    #[cfg(all(feature = "winit", not(feature = "drm")))]
    return BackendKind::Winit;
    #[cfg(all(feature = "drm", not(feature = "winit")))]
    return BackendKind::Drm;
    // A headless-only build has nothing else to fall back to.
    #[cfg(all(feature = "headless", not(feature = "winit"), not(feature = "drm")))]
    return BackendKind::Headless;
}

struct Args {
    backend: BackendKind,
    config: Option<std::path::PathBuf>,
    stats: bool,
    session: bool,
    /// `--kiosk -- <client…>`: the greeter host (kiosk.rs). `Some` when on.
    kiosk: Option<Vec<String>>,
    render_device: Option<String>,
    /// Virtual output size. Headless only — every other backend takes its size
    /// from the host window or the connector.
    #[cfg(feature = "headless")]
    size: (i32, i32),
}

/// `WxH`, both sides positive. Anything else is a refusal — a silently
/// defaulted size would make a failing test look like a passing one.
#[cfg(feature = "headless")]
fn parse_size(s: &str) -> Option<(i32, i32)> {
    let (w, h) = s.split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

fn parse_args() -> Result<Args> {
    let mut kind = default_backend();
    let mut config = None;
    let mut stats = false;
    let mut session = false;
    let mut kiosk = false;
    let mut client: Vec<String> = Vec::new();
    let mut render_device = None;
    #[cfg(feature = "drm")]
    let mut list_gpus = false;
    #[cfg(feature = "headless")]
    let mut size = backend::headless::DEFAULT_SIZE;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--backend" => match args.next().as_deref() {
                #[cfg(feature = "winit")]
                Some("winit") => kind = BackendKind::Winit,
                #[cfg(feature = "drm")]
                Some("drm") => kind = BackendKind::Drm,
                #[cfg(feature = "headless")]
                Some("headless") => kind = BackendKind::Headless,
                Some(other) => {
                    anyhow::bail!("unsupported backend '{other}' (expected 'drm', 'winit' or 'headless')")
                }
                None => anyhow::bail!("--backend requires a value"),
            },
            "--config" => match args.next() {
                Some(path) => config = Some(std::path::PathBuf::from(path)),
                None => anyhow::bail!("--config requires a path"),
            },
            "--render-device" => match args.next() {
                Some(v) => render_device = Some(v),
                None => anyhow::bail!("--render-device requires a path or pci: address"),
            },
            #[cfg(feature = "drm")]
            "--list-gpus" => list_gpus = true,
            #[cfg(feature = "headless")]
            "--size" => match args.next().as_deref().and_then(parse_size) {
                Some(v) => size = v,
                None => anyhow::bail!("--size requires WxH with both above zero"),
            },
            "--stats" => stats = true,
            "--session" => session = true,
            "--kiosk" => kiosk = true,
            // Everything after `--` is the kiosk client's argv.
            "--" if kiosk => {
                client = args.by_ref().collect();
                break;
            }
            "--" => anyhow::bail!("'--' is only accepted with --kiosk"),
            "-h" | "--help" => {
                println!("usage: abyss [--backend drm|winit|headless] [--config <path.kdl>] [--render-device <path|pci:DDDD:BB:DD.F>] [--list-gpus] [--size WxH] [--stats] [--session] [--kiosk -- <client> [args…]]");
                std::process::exit(0);
            }
            other => anyhow::bail!("unknown argument '{other}'"),
        }
    }
    // Handled once every flag is read, so `--config` may follow `--list-gpus`.
    #[cfg(feature = "drm")]
    if list_gpus {
        // COMP-01 §4 is only observable from a TTY otherwise; this
        // prints the same ranking the compositor would use, so the
        // pick can be checked without taking over the display.
        let seat = std::env::var("XDG_SEAT").unwrap_or_else(|_| "seat0".to_string());
        // ADR 0084: with several GPUs the role column shows which one is
        // primary and which composite their own outputs (secondary). The pick
        // follows the configured `misc.gpu-mode` (hybrid if it can't be read).
        let mode = config::Config::load_with(config.as_deref(), false).misc.gpu_mode;
        let ranked = backend::gpu::probe_seat(&seat)?;
        let primary = backend::gpu::select_primary(&ranked, mode);
        let roles = primary.map(|p| backend::gpu::roles(&ranked, p));
        for (i, g) in ranked.iter().enumerate() {
            let role = roles.as_ref().map_or("unused", |r| r[i].as_str());
            println!("{}. {:<9} {}", i + 1, role, g.describe());
        }
        std::process::exit(0);
    }
    if kiosk && session {
        anyhow::bail!("--kiosk cannot be combined with --session");
    }
    if kiosk && client.is_empty() {
        anyhow::bail!("--kiosk needs a client command after '--'");
    }
    Ok(Args {
        backend: kind,
        config,
        stats,
        session,
        kiosk: kiosk.then_some(client),
        render_device,
        #[cfg(feature = "headless")]
        size,
    })
}

fn init_logging() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let journald = tracing_journald::layer().ok();
    let fmt = if journald.is_some() {
        None
    } else {
        Some(tracing_subscriber::fmt::layer().compact())
    };
    tracing_subscriber::registry()
        .with(filter)
        .with(journald)
        .with(fmt)
        .init();
}

fn main() -> Result<()> {
    // A fixed mmap threshold, set before any thread exists. glibc raises the
    // threshold on its own to the size of every large block freed (up to
    // 32 MiB), after which blocks that size and smaller are carved from the
    // heap instead of mapped. The wallpaper worker decodes a 4K picture
    // (about 33 MB) and composes an output-sized buffer (22 MB) on its own
    // thread, so with the raised threshold both land in that thread's arena,
    // and an arena keeps its freed pages: 60 to 80 MB resident until exit.
    // Pinning the threshold keeps any block of 1 MiB or more in its own
    // mapping, which goes back to the kernel when it is freed. Measured:
    // 42 MB anonymous after the wallpaper settles, against 104 to 150 MB.
    // Setting it also turns glibc's dynamic adjustment off.
    // SAFETY: called once, before any thread exists; mallopt only sets a limit.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
    init_logging();
    // ADR 0102: panics are logged by location (never payload) and, inside a
    // contained feature, turn only that feature off.
    ec_abyss::contain::install_hook();
    let args = parse_args()?;
    tracing::info!(version = env!("CARGO_PKG_VERSION"), kind = ?args.backend, "abyss starting");
    // Reap spawned children without a wait loop: nothing on the hot path may block.
    // `SIG_IGN` would do it, but an ignored SIGCHLD survives `execve` and breaks
    // every child that waits on children of its own (Xwayland forking xkbcomp is
    // the case that bit us). `SA_NOCLDWAIT` on top of the *default* disposition
    // reaps ours and is cleared for children at exec.
    // SAFETY: called once, before any thread or child exists.
    unsafe {
        let mut act: libc::sigaction = std::mem::zeroed();
        act.sa_sigaction = libc::SIG_DFL;
        act.sa_flags = libc::SA_NOCLDWAIT;
        libc::sigemptyset(&mut act.sa_mask);
        libc::sigaction(libc::SIGCHLD, &act, std::ptr::null_mut());
    }
    // ADR 0067: with the taskbar add-on installed, the premade widget catalog
    // is the lowest config layer, so a `custom:<premade>` id validates at
    // startup. `addons::start` re-reads the hooks and settles the rest.
    // Not in kiosk: no add-ons are read there at all.
    let kiosk = args.kiosk.is_some();
    let catalog_layer = !kiosk
        && ec_abyss::addons::Addons::load()
            .hooks
            .is_on(ec_abyss::addons::Hook::TaskbarWidgets);
    let mut config = config::Config::load_with(args.config.as_deref(), catalog_layer);
    // COMP-01 §5 step 3 / COMP-13 §1.2, amended by ADR 0064: validation is
    // still total and every refusal is still reported, but a rejected node is
    // dropped and Abyss starts. Refusing used to bounce a greetd login straight
    // back to the greeter with the reason only in the journal. The live config
    // keeps the refusals, so `config-error` subscribers hear them when they
    // connect. The fail-closed set (policy.kdl, misplaced policy keys,
    // render-device) still refuses. A refused idle lock setting starts with
    // auto-lock off and a refused xwayland setting starts with Xwayland off;
    // `startup()` settles both and the summary leads with them.
    for e in &config.errors {
        eprintln!("ec-abyss: {e}");
    }
    match config.startup() {
        config::Startup::Refuse { fatal } => {
            eprintln!("ec-abyss: refusing to start: {fatal} config error(s) have no safe default (ADR 0064)");
            std::process::exit(1);
        }
        config::Startup::Start { ignored: 0 } => {}
        config::Startup::Start { ignored } => {
            tracing::warn!(ignored, "starting with invalid config nodes ignored (ADR 0064)");
        }
    }
    // COMP-01 §4 override precedence: CLI flag > ECLIPSE_RENDER_DEVICE > config.
    if let Some(dev) = args
        .render_device
        .clone()
        .or_else(|| std::env::var("ECLIPSE_RENDER_DEVICE").ok())
    {
        config.misc.render_device = if dev == "auto" { None } else { Some(dev) };
    }
    if let Some(argv) = args.kiosk {
        ec_abyss::kiosk::enable(argv);
    }
    match args.backend {
        #[cfg(feature = "winit")]
        BackendKind::Winit => backend::winit::run(config, args.stats, args.session),
        #[cfg(feature = "headless")]
        BackendKind::Headless => backend::headless::run(config, args.stats, args.session, args.size),
        #[cfg(feature = "drm")]
        BackendKind::Drm => backend::drm::run(config, args.stats, args.session),
    }
}
