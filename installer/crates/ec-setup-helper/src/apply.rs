// SPDX-License-Identifier: AGPL-3.0-only
//! The `apply` orchestrator (D-07 §6, §8). Order is the safety property:
//!
//! 1. `Validate` and `Preflight` fail without touching the disk: guards, plan
//!    validators, the medium's own files, free space, mirror reachability.
//! 2. `Confirm` asks a [`Confirm`] whether to erase this disk. The answer is
//!    "no" unless something positively says yes; an error is "no".
//! 3. Only then `Partition`, `Pacstrap`, `Configure`, `Bootloader`, `User`,
//!    `Seed`, `Units`, and `Done`.
//!
//! The first failed stage is reported (`failed: true`) and ends the run.

use crate::disks;
use crate::env::{Env, Paths};
use crate::error::{io, Error, Result};
use crate::hw;
use crate::network;
use crate::runner::{Cmd, Tool};
use crate::seed;
use crate::stages::{self, Prepared};
use crate::validate::{self, Validated};
use ec_setup_plan::{Plan, Progress, Request, Stage};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub use ec_setup_plan::MIN_DISK_BYTES;

/// Sized for the Abyss desktop plus the installer running from RAM. `MemTotal`
/// reads a little under the fitted amount, so this is roughly a 2 GB machine.
pub const MIN_MEM_KIB: u64 = 1_800_000;

/// Arch's own packages come from the mirrors; check before touching the disk.
const MIRROR_PROBE: &str = "https://geo.mirror.pkgbuild.com/lastupdate";

/// Bounds a package list file the medium supplies.
const MAX_PKG_LIST_BYTES: u64 = 256 * 1024;

struct Reporter<'a> {
    out: &'a mut dyn Write,
    /// The same lines, kept for the failure screen and the installed system.
    /// They are fixed-vocabulary and never echo content, so this is not secret.
    log: Option<fs::File>,
}

fn open_log(p: &Paths) -> Option<fs::File> {
    let _ = fs::remove_file(&p.install_log);
    fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .mode(0o644)
        .open(&p.install_log)
        .ok()
}

impl Reporter<'_> {
    fn line(&mut self, stage: Stage, pct: u8, msg: &str, failed: bool) {
        self.emit(stage, pct, msg, failed, None);
    }

    /// The closing line, carrying the Secure Boot enrollment code for the Done
    /// screen. The code goes to the UI on stdout and is left out of the log,
    /// which is kept on the installed system.
    fn line_with_code(&mut self, stage: Stage, pct: u8, msg: &str, code: Option<&str>) {
        self.emit(stage, pct, msg, false, code);
    }

    fn emit(&mut self, stage: Stage, pct: u8, msg: &str, failed: bool, code: Option<&str>) {
        let mut p = Progress {
            stage,
            pct,
            msg: msg.to_owned(),
            failed,
            enroll_code: code.map(str::to_owned),
        };
        // A closed stdout must not stop an install that is already under way.
        if let Ok(mut s) = serde_json::to_string(&p) {
            s.push('\n');
            let _ = self.out.write_all(s.as_bytes());
            let _ = self.out.flush();
            if let Some(f) = &mut self.log {
                p.enroll_code = None;
                if let Ok(logged) = serde_json::to_string(&p) {
                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    let _ = writeln!(f, "{ts} {logged}");
                }
            }
        }
    }
}

/// Everything that can fail without touching a disk, after `validate`.
pub fn preflight(env: &Env, v: &Validated, plan: &Plan) -> Result<Prepared> {
    let p = &env.paths;
    if v.disk.disk.size_bytes < MIN_DISK_BYTES {
        return Err(Error::Refused("disk too small"));
    }
    // The medium must carry what the reference script assumed it did (D-03).
    if !p.repo.is_dir() {
        return Err(Error::Refused("medium has no baked package repo"));
    }
    if !p.live_pacman_conf.is_file() {
        return Err(Error::Refused("medium has no pacman.conf"));
    }
    if !p.sb_keygen.is_file() {
        return Err(Error::Refused("medium has no Secure Boot tooling"));
    }
    let md = fs::metadata(&p.pkg_list).map_err(io("read package list"))?;
    if !md.is_file() || md.len() > MAX_PKG_LIST_BYTES {
        return Err(Error::Refused("package list on the medium"));
    }
    let text = fs::read_to_string(&p.pkg_list).map_err(io("read package list"))?;
    let mut pkgs = stages::package_set(stages::parse_pkg_list(&text)?, &v.entries, plan.agents);

    if plan.encrypt {
        // The tool must exist on the medium before anything is erased.
        env.runner
            .run(&Cmd::new(Tool::Cryptsetup).arg("--version"))
            .map_err(|_| Error::Refused("medium has no cryptsetup"))?;
        // The target needs it for `sd-encrypt` and for the user's own use later.
        if !pkgs.iter().any(|q| q == "cryptsetup") {
            pkgs.push("cryptsetup".to_owned());
        }
    }
    let multilib = crate::catalog::needs_multilib(&v.entries);
    let machine = hw::detect(p);
    if machine.mem_kib < MIN_MEM_KIB {
        return Err(Error::Refused("not enough memory"));
    }
    if multilib {
        pkgs.extend(machine.gaming_packages().into_iter().map(str::to_owned));
    }
    for extra in machine.packages() {
        if !pkgs.iter().any(|q| q == extra) {
            pkgs.push(extra.to_owned());
        }
    }
    // D-01 §2: a second kernel to fall back to. DKMS builds only for kernels
    // with headers, so the NVIDIA path carries the LTS pair too.
    let mut kernels = vec!["linux-lts"];
    if machine.nvidia_open() {
        kernels.push("linux-lts-headers");
    }
    for extra in kernels {
        if !pkgs.iter().any(|q| q == extra) {
            pkgs.push(extra.to_owned());
        }
    }
    for extra in stages::locale_packages(&plan.locale) {
        if !pkgs.iter().any(|q| q == extra) {
            pkgs.push((*extra).to_owned());
        }
    }
    let mut warnings = Vec::new();
    if machine.on_battery {
        warnings.push("running on battery: plug in before installing");
    }

    if !p.packaging_key.is_file() {
        return Err(Error::Refused("medium has no packaging key"));
    }
    let mut gpg = Cmd::new(Tool::Gpg)
        .args(["--show-keys", "--with-colons"])
        .arg(&p.packaging_key);
    gpg.silence_stderr = true;
    let colons = String::from_utf8(env.runner.capture(&gpg)?).map_err(|_| Error::Refused("packaging key"))?;
    let keyid = stages::parse_fpr(&colons).ok_or(Error::Refused("packaging key"))?;

    // Nothing may already be mounted from the chosen disk, except what an
    // earlier attempt left at or under the target: those are ours, and are
    // unmounted after the erase is confirmed (a retry must not need a manual
    // `umount`).
    let mounts = disks::read_mounts(p)?;
    let target = p.target.to_string_lossy();
    let under = |pt: &str| pt == target || pt.strip_prefix(&*target).is_some_and(|r| r.starts_with('/'));
    let stale_mounts = mounts.iter().any(|m| under(&m.point));
    let others: Vec<_> = mounts.into_iter().filter(|m| !under(&m.point)).collect();
    if disks::in_use(&others, &v.disk) {
        return Err(Error::Refused("disk has mounted partitions"));
    }
    if let Some(why) = disks::busy_reason(p, &v.disk) {
        return Err(Error::Refused(why));
    }

    let probe = Cmd::new(Tool::Curl)
        .args(["-fsS", "--max-time", "10", "-o", "/dev/null"])
        .arg(MIRROR_PROBE);
    env.runner
        .run(&probe)
        .map_err(|_| Error::Refused("no network: package mirror unreachable"))?;

    // The signatures on the packages are checked against the clock.
    if !wait_for_clock(p) {
        return Err(Error::Refused("system clock not synchronised"));
    }
    // Everything the install will download must resolve now: after the erase
    // there is no going back to the old system.
    stages::install_pacman_conf(env, multilib)?;
    let conf = &p.install_pacman_conf;
    let pacman = |args: &[&str]| {
        Cmd::new(Tool::Pacman)
            .arg("--config")
            .arg(conf)
            .args(args.iter().copied())
    };
    // The baked database is signed: pacman refuses to sync it until the live
    // keyring holds the packaging key.
    env.runner
        .run(&Cmd::new(Tool::PacmanKey).arg("--add").arg(&p.packaging_key))
        .and_then(|()| {
            env.runner
                .run(&Cmd::new(Tool::PacmanKey).arg("--lsign-key").arg(&keyid))
        })
        .map_err(|_| Error::Refused("could not trust the packaging key"))?;
    env.runner
        .run(&pacman(&["-Sy", "--noconfirm", "archlinux-keyring"]))
        .map_err(|_| Error::Refused("could not sync the package databases"))?;
    env.runner
        .run(&Cmd::new(Tool::PacmanKey).args(["--populate", "archlinux"]))
        .map_err(|_| Error::Refused("could not refresh the package keyring"))?;
    env.runner
        .run(&pacman(&["-Sp", "--noconfirm"]).args(&pkgs))
        .map_err(|_| Error::Refused("a package could not be resolved"))?;

    Ok(Prepared {
        pkgs,
        keyid,
        ucode: machine.ucode(),
        nvidia: machine.nvidia_open(),
        nvidia_pm: machine.hybrid_nvidia(),
        multilib,
        stale_mounts,
        warnings,
    })
}

/// True once timesyncd has set the clock, waiting up to `clock_wait` for it.
fn wait_for_clock(p: &Paths) -> bool {
    let end = Instant::now() + p.clock_wait;
    loop {
        if p.ntp_synced.exists() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

struct Run<'a, 'b> {
    env: &'a Env<'a>,
    req: &'a Request,
    rep: Reporter<'b>,
    mounted: bool,
    /// What MokManager will ask for on the first boot (ADR 0139); set by the
    /// Bootloader stage and sent with the closing line.
    enroll_code: Option<String>,
    /// The root may be an open LUKS mapper that must be closed at the end.
    crypt: bool,
}

impl Run<'_, '_> {
    /// Announce a stage, run it, and turn its error into the failed line.
    fn stage<T>(
        &mut self,
        stage: Stage,
        pct: u8,
        msg: &str,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        self.rep.line(stage, pct, msg, false);
        match f(self) {
            Ok(v) => Ok(v),
            Err(e) => {
                self.rep.line(stage, pct, &e.to_string(), true);
                Err(e)
            }
        }
    }

    fn go(&mut self) -> Result<()> {
        let env = self.env;
        let req = self.req;

        let v = self.stage(Stage::Validate, 2, "validating the plan", |_| {
            validate::validate(env, req)
        })?;
        let prep = self.stage(
            Stage::Preflight,
            8,
            "checking the machine and the network",
            |_| preflight(env, &v, &req.plan),
        )?;
        for w in &prep.warnings {
            self.rep.line(Stage::Preflight, 10, w, false);
        }

        self.stage(
            Stage::Confirm,
            12,
            "waiting for confirmation to erase the disk",
            |_| {
                // The human typed the disk's whole name on Review: that is the
                // consent. A plan that does not carry it never reaches a disk.
                if req.plan.confirm_disk != v.disk.disk.by_id {
                    return Err(Error::Refused("disk name not confirmed"));
                }
                // Err is a "no": a transport that cannot be reached must not erase.
                match env.confirm.confirm_erase(&v.disk.disk) {
                    Ok(true) => Ok(()),
                    Ok(false) => Err(Error::Refused("erase not confirmed")),
                    Err(_) => Err(Error::Refused("erase could not be confirmed")),
                }
            },
        )?;

        let layout = self.stage(Stage::Partition, 20, "partitioning the disk", |s| {
            if prep.stale_mounts {
                // A previous attempt left the target mounted. Set first so a
                // half-done unmount is still unwound.
                s.mounted = true;
                stages::unmount(env)?;
                s.mounted = false;
            }
            // Set first so a half-done format or open is still unwound.
            s.crypt = req.plan.encrypt;
            let secrets = req.plan.encrypt.then(|| stages::Secrets {
                passphrase: &req.passphrase,
                recovery_key: &req.recovery_key,
            });
            let l = stages::partition(env, &v.disk, secrets.as_ref())?;
            // Set before the mount so a half-done mount is still unwound.
            s.mounted = true;
            stages::mount(env, &l)?;
            Ok(l)
        })?;
        self.stage(Stage::Pacstrap, 30, "installing packages", |s| {
            // First: DKMS signs the NVIDIA module during pacstrap, with this key.
            stages::secureboot_key(env, &req.plan.hostname)?;
            stages::pacstrap(env, &prep, &mut |m| s.rep.line(Stage::Pacstrap, 30, m, false))?;
            if prep.nvidia {
                stages::verify_nvidia(env)?;
                stages::verify_nvidia_signed(env)?;
            }
            Ok(())
        })?;
        self.stage(Stage::Configure, 75, "configuring the system", |_| {
            stages::configure(env, &req.plan, prep.nvidia, prep.nvidia_pm, prep.multilib)
        })?;
        let code = self.stage(Stage::Bootloader, 85, "installing the bootloader", |_| {
            stages::bootloader(env, &layout, prep.ucode, prep.nvidia)?;
            stages::enroll_secureboot(env)
        })?;
        self.enroll_code = Some(code);
        self.stage(Stage::User, 90, "creating the user", |_| stages::user(env, req))?;
        let outcome = self.stage(Stage::Seed, 94, "carrying over settings", |_| {
            seed::run(env, &req.plan.username)
        })?;
        self.rep.line(Stage::Seed, 95, &outcome.message(), false);
        if req.plan.carry_network {
            let n = network::carry(env);
            self.rep.line(
                Stage::Seed,
                95,
                if n == 0 {
                    "no network connections carried"
                } else {
                    "network connections carried"
                },
                false,
            );
        }
        self.stage(Stage::Units, 97, "enabling services", |_| {
            stages::units(env, &v.entries)
        })?;
        // Last, so the copy holds everything but the closing lines. Best effort.
        let _ = stages::keep_log(env);
        Ok(())
    }
}

/// Run the whole install, writing one [`Progress`] JSON line per event to `out`.
/// Returns whether it finished. The password is only ever read by `validate`
/// (for its shape) and `stages::user` (into `chpasswd`'s stdin).
pub fn apply(env: &Env, req: &Request, out: &mut dyn Write) -> bool {
    let mut run = Run {
        env,
        req,
        rep: Reporter {
            out,
            log: open_log(&env.paths),
        },
        mounted: false,
        enroll_code: None,
        crypt: false,
    };
    let ok = run.go().is_ok();
    if run.mounted {
        // The disk must not be left busy either way. A failure to unmount after
        // success is a failure to finish: the user would reboot into a dirty fs.
        let un = stages::unmount(env);
        if ok && un.is_err() {
            run.rep
                .line(Stage::Done, 99, "could not unmount the target", true);
            return false;
        }
    }
    // The mapper holds the disk busy after the unmount, and also when the run
    // failed between `open` and the mount, so it is closed either way.
    if run.crypt && stages::close_crypt(env).is_err() && ok {
        run.rep
            .line(Stage::Done, 99, "could not close the encrypted volume", true);
        return false;
    }
    if ok {
        let code = run.enroll_code.take();
        run.rep.line_with_code(Stage::Done, 100, "done", code.as_deref());
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::confirm::{AllowConfirm, Confirm, DenyConfirm};
    use crate::env::Paths;
    use crate::runner::Runner;
    use crate::testutil::{live, my_uid, req, FakeRunner, LSBLK};
    use ec_setup_plan::Disk;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn progress(buf: &[u8]) -> Vec<Progress> {
        std::str::from_utf8(buf)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    /// Big enough for preflight; the fixture's nvme disk is 1 TB already.
    fn machine_runner(p: &Paths) -> FakeRunner {
        let target = p.target.clone();
        let keyfpr = format!("fpr:::::::::{}:\n", "AB".repeat(20));
        FakeRunner::new(move |c| {
            let has = |s: &str| c.args.iter().any(|a| a == s);
            match c.tool {
                Tool::Lsblk => Ok(LSBLK.as_bytes().to_vec()),
                Tool::Gpg => Ok(keyfpr.clone().into_bytes()),
                Tool::Blkid => Ok(b"1234-ABCD\n".to_vec()),
                Tool::ArchChroot if has("eclipseos-sb-enroll") => Ok(b"abcd2345\n".to_vec()),
                Tool::ArchChroot if has("modinfo") => Ok(b"EclipseOS Secure Boot (test)\n".to_vec()),
                Tool::Genfstab => Ok(b"# fstab\nUUID=1 / ext4 rw 0 1\n".to_vec()),
                Tool::Mount if has("--mkdir") => {
                    fs::create_dir_all(target.join("boot")).unwrap();
                    Ok(Vec::new())
                }
                Tool::Pacstrap => {
                    // What the packages put in the tree.
                    for d in ["etc/pacman.d/gnupg", "usr/share/limine", "home", "boot"] {
                        fs::create_dir_all(target.join(d)).unwrap();
                    }
                    fs::write(target.join("usr/share/limine/BOOTX64.EFI"), b"MZ").unwrap();
                    fs::write(
                        target.join("etc/locale.gen"),
                        "#en_US.UTF-8 UTF-8\n#de_DE.UTF-8 UTF-8\n",
                    )
                    .unwrap();
                    fs::write(
                        target.join("etc/pacman.conf"),
                        "[options]\n\n#[multilib]\n#Include = /etc/pacman.d/mirrorlist\n",
                    )
                    .unwrap();
                    fs::write(target.join("etc/passwd"), "root:x:0:0::/root:/bin/bash\n").unwrap();
                    Ok(Vec::new())
                }
                Tool::ArchChroot if has("useradd") => {
                    let name = c.args.last().unwrap().to_string_lossy().into_owned();
                    fs::create_dir_all(target.join("home").join(&name)).unwrap();
                    let mut pw = fs::read_to_string(target.join("etc/passwd")).unwrap();
                    pw.push_str(&format!(
                        "{name}:x:{}:{}::/home/{name}:/bin/bash\n",
                        my_uid(),
                        rustix::process::getgid().as_raw()
                    ));
                    fs::write(target.join("etc/passwd"), pw).unwrap();
                    Ok(Vec::new())
                }
                _ => Ok(Vec::new()),
            }
        })
    }

    fn env<'a>(p: Paths, r: &'a dyn Runner, c: &'a dyn Confirm, hint: Option<String>) -> Env<'a> {
        Env {
            paths: p,
            euid: 0,
            caller_uid_hint: hint,
            runner: r,
            confirm: c,
        }
    }

    struct Failing;
    impl Confirm for Failing {
        fn confirm_erase(&self, _: &Disk) -> Result<bool> {
            Err(Error::Io("no seat"))
        }
    }

    struct Recording(std::cell::RefCell<Vec<Disk>>);
    impl Confirm for Recording {
        fn confirm_erase(&self, d: &Disk) -> Result<bool> {
            self.0.borrow_mut().push(d.clone());
            Ok(true)
        }
    }

    fn file_set(root: &Path) -> BTreeSet<String> {
        fn walk(dir: &Path, root: &Path, out: &mut BTreeSet<String>) {
            for e in fs::read_dir(dir).unwrap() {
                let e = e.unwrap();
                let path = e.path();
                let md = fs::symlink_metadata(&path).unwrap();
                if md.is_dir() {
                    walk(&path, root, out);
                } else {
                    out.insert(path.strip_prefix(root).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        let mut s = BTreeSet::new();
        walk(root, root, &mut s);
        s
    }

    #[test]
    fn deny_confirm_stops_before_any_disk_command() {
        let (_t, p) = live();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        let ok = apply(&env(p, &r, &DenyConfirm, None), &req(), &mut out);
        assert!(!ok);
        let lines = progress(&out);
        let last = lines.last().unwrap();
        assert_eq!((last.stage, last.failed), (Stage::Confirm, true));
        // Everything before Confirm ran (network probe included), nothing after.
        assert!(r.issued(Tool::Curl));
        for t in r.tools() {
            assert!(!t.touches_disk(), "{t:?} issued before confirmation");
        }
        assert!(!r.issued(Tool::Blkid));
        // The live keyring may change (packaging key, refresh); the disk may not.
        assert!(!lines.iter().any(|l| l.stage == Stage::Partition));
    }

    #[test]
    fn a_plan_without_the_typed_disk_name_never_reaches_a_disk() {
        for typed in ["", "nvme-Some_Other_2"] {
            let (_t, p) = live();
            let r = machine_runner(&p);
            let mut rq = req();
            rq.plan.confirm_disk = typed.into();
            let mut out = Vec::new();
            assert!(!apply(&env(p, &r, &AllowConfirm, None), &rq, &mut out));
            let last = progress(&out).last().unwrap().clone();
            assert_eq!((last.stage, last.failed), (Stage::Confirm, true));
            assert!(r.tools().iter().all(|t| !t.touches_disk()), "{typed:?}");
        }
    }

    #[test]
    fn an_erroring_confirm_is_a_no() {
        let (_t, p) = live();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &Failing, None), &req(), &mut out));
        assert!(r.tools().iter().all(|t| !t.touches_disk()));
    }

    #[test]
    fn confirm_is_shown_the_helpers_own_description_of_the_disk() {
        let (_t, p) = live();
        let r = machine_runner(&p);
        let c = Recording(Default::default());
        let mut out = Vec::new();
        let _ = apply(&env(p, &r, &c, None), &req(), &mut out);
        let seen = c.0.borrow();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].by_id, "nvme-Some_NVMe_1");
        assert_eq!(seen[0].size_bytes, 1_000_204_886_016);
    }

    fn refuses(mutate: impl FnOnce(&mut Request, &Paths), stage: Stage) {
        let (_t, p) = live();
        let r = machine_runner(&p);
        let mut q = req();
        mutate(&mut q, &p);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &q, &mut out));
        let lines = progress(&out);
        let last = lines.last().unwrap();
        assert!(last.failed);
        assert_eq!(last.stage, stage);
        assert!(r.tools().iter().all(|t| !t.touches_disk()));
    }

    #[test]
    fn validate_failures_touch_nothing() {
        refuses(|q, _| q.plan.disk_by_id = "usb-Stick_1".into(), Stage::Validate);
        refuses(|q, _| q.plan.candidates = vec!["firefox".into()], Stage::Validate);
        refuses(|q, _| q.plan.username = "root".into(), Stage::Validate);
        refuses(
            |q, _| q.password = zeroize::Zeroizing::new("a\nb".into()),
            Stage::Validate,
        );
        refuses(|_, p| fs::remove_dir_all(&p.archiso).unwrap(), Stage::Validate);
    }

    #[test]
    fn preflight_failures_touch_nothing() {
        refuses(|_, p| fs::remove_dir_all(&p.repo).unwrap(), Stage::Preflight);
        refuses(|_, p| fs::remove_file(&p.pkg_list).unwrap(), Stage::Preflight);
        // ADR 0139: a medium without the keygen is refused before the disk changes.
        refuses(|_, p| fs::remove_file(&p.sb_keygen).unwrap(), Stage::Preflight);
        refuses(
            |_, p| fs::write(&p.pkg_list, "base\n$(reboot)\n").unwrap(),
            Stage::Preflight,
        );
        refuses(
            |_, p| fs::remove_file(&p.packaging_key).unwrap(),
            Stage::Preflight,
        );
    }

    #[test]
    fn machine_and_package_checks_refuse_before_the_wipe() {
        refuses(
            |_, p| fs::write(&p.proc_meminfo, "MemTotal: 900000 kB\n").unwrap(),
            Stage::Preflight,
        );
        refuses(|_, p| fs::remove_file(&p.ntp_synced).unwrap(), Stage::Preflight);
        refuses(
            |_, p| {
                fs::write(
                    &p.proc_swaps,
                    "Filename Type Size Used Priority\n/dev/nvme0n1 partition 1 0 -2\n",
                )
                .unwrap()
            },
            Stage::Preflight,
        );
    }

    #[test]
    fn a_failing_keyring_or_closure_check_refuses_before_the_wipe() {
        for bad in [Tool::PacmanKey, Tool::Pacman] {
            let (_t, p) = live();
            let inner = machine_runner(&p);
            let r = FakeRunner::new(move |c| {
                if c.tool == bad {
                    return Err(Error::Command {
                        tool: "x",
                        code: Some(1),
                    });
                }
                inner.capture(c)
            });
            let mut out = Vec::new();
            assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
            assert_eq!(progress(&out).pop().unwrap().stage, Stage::Preflight);
            assert!(r.tools().iter().all(|t| !t.touches_disk()));
        }
    }

    #[test]
    fn a_missing_rtc_does_not_fail_the_run() {
        let (_t, p) = live();
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.args.iter().any(|a| a == "hwclock") {
                return Err(Error::Command {
                    tool: "arch-chroot",
                    code: Some(1),
                });
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
    }

    #[test]
    fn the_baked_repo_db_is_not_left_in_the_target() {
        let (_t, p) = live();
        let sync = p.target.join("var/lib/pacman/sync");
        let inner = machine_runner(&p);
        let s = sync.clone();
        let r = FakeRunner::new(move |c| {
            if c.tool == Tool::Pacstrap {
                fs::create_dir_all(&s).unwrap();
                fs::write(s.join("eclipseos.db"), b"baked").unwrap();
                fs::write(s.join("eclipseos.db.sig"), b"baked").unwrap();
                fs::write(s.join("core.db"), b"core").unwrap();
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert!(!sync.join("eclipseos.db").exists());
        assert!(!sync.join("eclipseos.db.sig").exists());
        assert!(sync.join("core.db").exists());
    }

    #[test]
    fn stale_signatures_are_wiped_after_confirm_and_before_partitioning() {
        let (_t, p) = live();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let t = r.tools();
        let w = t.iter().position(|t| *t == Tool::Wipefs).expect("wipefs");
        let s = t.iter().position(|t| *t == Tool::Sgdisk).unwrap();
        assert!(w < s);
    }

    #[test]
    fn no_network_is_a_preflight_refusal() {
        let (_t, p) = live();
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.tool == Tool::Curl {
                return Err(Error::Command {
                    tool: "curl",
                    code: Some(6),
                });
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let last = progress(&out).pop().unwrap();
        assert_eq!(last.stage, Stage::Preflight);
        assert!(last.msg.contains("no network"));
        assert!(r.tools().iter().all(|t| !t.touches_disk()));
    }

    #[test]
    fn a_mount_of_the_disk_outside_the_target_is_a_preflight_refusal() {
        let (_t, p) = live();
        let mut mi = fs::read_to_string(&p.mountinfo).unwrap();
        mi.push_str("40 25 259:1 / /somewhere rw - ext4 /dev/nvme0n1 rw\n");
        fs::write(&p.mountinfo, mi).unwrap();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert_eq!(progress(&out).last().unwrap().stage, Stage::Preflight);
        assert!(r.tools().iter().all(|t| !t.touches_disk()));
    }

    #[test]
    fn a_too_small_disk_is_refused() {
        // sdb-like: 8 GB; give the request the small non-boot disk by rewriting lsblk.
        let (_t, p) = live();
        let small = LSBLK.replace("1000204886016", "8000000000");
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.tool == Tool::Lsblk {
                return Ok(small.clone().into_bytes());
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let last = progress(&out).pop().unwrap();
        assert_eq!(
            (last.stage, last.msg.as_str()),
            (Stage::Preflight, "refused: disk too small")
        );
    }

    #[test]
    fn full_run_issues_fixed_commands_and_stays_inside_the_write_surface() {
        let (t, p) = live();
        // The live user's seed, with a command-bearing key that must not travel.
        let home = t.path().join("home/liveuser/.config/eclipse");
        fs::create_dir_all(&home).unwrap();
        fs::write(
            home.join("abyss.kdl"),
            "mode \"wm\"\nbind \"SUPER\" \"x\" { spawn \"evil\"; }\n",
        )
        .unwrap();
        let target = p.target.clone();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        let ok = apply(
            &env(p, &r, &AllowConfirm, Some(my_uid().to_string())),
            &req(),
            &mut out,
        );
        assert!(ok, "{:?}", progress(&out).last());

        let lines = progress(&out);
        assert_eq!(lines.last().unwrap().stage, Stage::Done);
        assert_eq!(lines.last().unwrap().pct, 100);
        assert!(lines.iter().all(|l| !l.failed));
        let stages: Vec<Stage> = lines.iter().map(|l| l.stage).collect();
        let first = |s| stages.iter().position(|x| *x == s).unwrap();
        let order = [
            Stage::Validate,
            Stage::Preflight,
            Stage::Confirm,
            Stage::Partition,
            Stage::Pacstrap,
            Stage::Configure,
            Stage::Bootloader,
            Stage::User,
            Stage::Seed,
            Stage::Units,
            Stage::Done,
        ];
        for w in order.windows(2) {
            assert!(first(w[0]) < first(w[1]), "{:?} before {:?}", w[0], w[1]);
        }
        assert!(lines.windows(2).all(|w| w[0].pct <= w[1].pct));

        // Disk commands are fixed argv on the validated disk only.
        let log = r.log.borrow();
        let sg: Vec<_> = log.iter().filter(|l| l.tool == Tool::Sgdisk).collect();
        assert_eq!(sg.len(), 2);
        assert!(sg[0]
            .args
            .iter()
            .all(|a| a == "--zap-all" || a.ends_with("/dev/nvme0n1")));
        let mk: Vec<_> = log
            .iter()
            .filter(|l| matches!(l.tool, Tool::MkfsFat | Tool::MkfsExt4))
            .collect();
        assert!(mk[0].args.last().unwrap().ends_with("nvme0n1p1"));
        assert!(mk[1].args.last().unwrap().ends_with("nvme0n1p2"));
        // Nothing ever touched the boot medium's disk.
        for l in log.iter() {
            assert!(l.args.iter().all(|a| !a.contains("sdb")), "{:?}", l.tool);
        }
        // Package names came from the medium's list and the catalog, in one pacstrap.
        let ps: Vec<_> = log.iter().filter(|l| l.tool == Tool::Pacstrap).collect();
        assert_eq!(ps.len(), 1);
        for want in [
            "base",
            "linux",
            "limine",
            "eclipseos-meta",
            "eclipseos-hyperion",
            "eclipseos-toasts",
        ] {
            assert!(ps[0].args.iter().any(|a| a == want), "{want}");
        }
        // Units: the floor, in one call.
        let en = log
            .iter()
            .find(|l| l.tool == Tool::ArchChroot && l.args.iter().any(|a| a == "systemctl"))
            .unwrap();
        assert!(en.args.iter().any(|a| a == "greetd") && en.args.iter().any(|a| a == "NetworkManager"));
        // The target was unmounted last.
        assert_eq!(log.last().unwrap().tool, Tool::Umount);

        // The password reached chpasswd's stdin, and only there.
        let pw = b"chase:correct horse\n";
        for l in log.iter() {
            let via_stdin = l.tool == Tool::ArchChroot && l.args.iter().any(|a| a == "chpasswd");
            assert_eq!(l.stdin.as_deref() == Some(pw.as_slice()), via_stdin);
            assert!(l.args.iter().all(|a| !a.contains("correct horse")));
        }
        drop(log);
        let raw = std::str::from_utf8(&out).unwrap();
        assert!(!raw.contains("correct horse") && !raw.contains("horse"));

        // Config on the target.
        let rd = |f: &str| fs::read_to_string(target.join(f)).unwrap();
        assert_eq!(rd("etc/hostname"), "eclipse\n");
        assert_eq!(rd("etc/locale.conf"), "LANG=en_US.UTF-8\n");
        assert!(rd("etc/locale.gen").starts_with("en_US.UTF-8 UTF-8\n#de_DE"));
        assert_eq!(rd("etc/sudoers.d/wheel"), "%wheel ALL=(ALL:ALL) ALL\n");
        assert!(rd("etc/pacman.conf").contains("eclipseos.conf"));
        assert!(rd("etc/fstab").contains("UUID=1"));
        assert!(rd("boot/limine.conf").contains("root=UUID=1234-ABCD rootfstype=ext4 rw"));
        assert_eq!(
            fs::read_link(target.join("etc/localtime")).unwrap(),
            Path::new("/usr/share/zoneinfo/America/New_York")
        );
        let seed = rd("home/chase/.config/eclipse/abyss.kdl");
        assert!(seed.contains("mode") && !seed.contains("evil") && !seed.contains("bind"));

        // The target holds only what the fake packages put there plus the D-07 §6 surface.
        let allowed: BTreeSet<&str> = [
            // the fake pacstrap and useradd
            "usr/share/limine/BOOTX64.EFI",
            "etc/passwd",
            // the write surface (`etc/localtime` is a link)
            "etc/localtime",
            "etc/hostname",
            "etc/locale.gen",
            "etc/locale.conf",
            "etc/fstab",
            "etc/pacman.conf",
            "etc/sudoers.d/wheel",
            "boot/limine.conf",
            "etc/vconsole.conf",
            "etc/systemd/zram-generator.conf",
            "var/log/eclipseos-install/install.log",
            "home/chase/.config/eclipse/abyss.kdl",
        ]
        .into();
        for f in file_set(&target) {
            assert!(allowed.contains(f.as_str()), "unexpected file on target: {f}");
        }
        // `etc/localtime` is a link, which `file_set` reports too.
        assert!(fs::symlink_metadata(target.join("etc/localtime")).is_ok());
    }

    /// D-07 §4.4 "Stack": the add-on rides into pacstrap only on the plan's flag,
    /// which the UI seeds from the profile (on for Agentic only).
    #[test]
    fn agents_package_is_installed_only_when_the_plan_asks() {
        use ec_setup_plan::Profile;
        let cases = [
            (Profile::Agentic, Profile::Agentic.agents_default(), true),
            (Profile::Agentic, false, false),
            (Profile::Standard, Profile::Standard.agents_default(), false),
            (Profile::Minimal, Profile::Minimal.agents_default(), false),
            (Profile::Full, Profile::Full.agents_default(), false),
        ];
        for (profile, agents, want) in cases {
            let (_t, p) = live();
            let r = machine_runner(&p);
            let mut rq = req();
            rq.plan.profile = profile;
            rq.plan.agents = agents;
            let mut out = Vec::new();
            assert!(
                apply(&env(p, &r, &AllowConfirm, None), &rq, &mut out),
                "{:?}",
                progress(&out).last()
            );
            let log = r.log.borrow();
            let strap = log.iter().find(|l| l.tool == Tool::Pacstrap).unwrap();
            let has = strap.args.iter().any(|a| a == "eclipseos-agents");
            assert_eq!(has, want, "{profile:?} agents={agents}");
        }
    }

    /// A Turing+ display controller in the fake sysfs.
    fn add_turing(p: &Paths) {
        let d = p.sys_pci.join("0000:01:00.0");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("class"), "0x030000\n").unwrap();
        fs::write(d.join("vendor"), "0x10de\n").unwrap();
        fs::write(d.join("device"), "0x2684\n").unwrap();
    }

    /// A runner that also lets pacstrap's DKMS hook leave the module behind.
    fn dkms_runner(p: &Paths, build: bool) -> FakeRunner {
        let inner = machine_runner(p);
        let k = p.target.join("usr/lib/modules/6.1-arch1-1");
        FakeRunner::new(move |c| {
            let out = inner.capture(c);
            if c.tool == Tool::Pacstrap && build {
                fs::create_dir_all(k.join("updates/dkms")).unwrap();
                fs::write(k.join("vmlinuz"), b"k").unwrap();
                fs::write(k.join("updates/dkms/nvidia.ko.zst"), b"m").unwrap();
            }
            out
        })
    }

    /// Position of the first command with this tool whose arguments hold `arg`.
    fn first(calls: &[(Tool, Vec<String>)], tool: Tool, arg: &str) -> usize {
        calls
            .iter()
            .position(|(t, a)| *t == tool && a.iter().any(|x| x == arg))
            .unwrap_or_else(|| panic!("no {tool:?} call with {arg}"))
    }

    #[test]
    fn secure_boot_key_precedes_pacstrap_and_the_boot_chain_is_sealed() {
        let (_t, p) = live();
        let target = p.target.clone();
        let log_path = p.install_log.clone();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let calls = r.calls();

        // The key first: DKMS signs the NVIDIA module during pacstrap.
        let keygen = calls.iter().position(|(t, _)| *t == Tool::SbKeygen).unwrap();
        let strap = calls.iter().position(|(t, _)| *t == Tool::Pacstrap).unwrap();
        assert!(keygen < strap);
        let args = &calls[keygen].1;
        assert!(args
            .windows(2)
            .any(|w| w == ["--keypath", "/var/lib/eclipseos/secureboot"]));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--hostname" && w[1] == req().plan.hostname));

        // Sealed after the initramfs exists and the config is written, then
        // enrolled; the helper never copies the stub or keeps the hook that
        // would overwrite shim.
        let initramfs = first(&calls, Tool::ArchChroot, "mkinitcpio");
        let seal = first(&calls, Tool::ArchChroot, "eclipseos-sb-seal");
        let enroll = first(&calls, Tool::ArchChroot, "eclipseos-sb-enroll");
        assert!(strap < initramfs && initramfs < seal && seal < enroll);
        assert!(target.join("boot/limine.conf").is_file());
        assert!(!target.join("boot/EFI/BOOT/BOOTX64.EFI").exists());
        assert!(!target.join("etc/pacman.d/hooks/95-limine-esp.hook").exists());

        // The code reaches the UI on the closing line and never the log that is
        // kept on the installed system.
        let last = progress(&out).pop().unwrap();
        assert_eq!(
            (last.stage, last.enroll_code.as_deref()),
            (Stage::Done, Some("abcd2345"))
        );
        assert!(progress(&out)
            .iter()
            .rev()
            .skip(1)
            .all(|l| l.enroll_code.is_none()));
        let log = fs::read_to_string(log_path).unwrap();
        assert!(
            !log.contains("abcd2345") && log.contains("\"stage\":\"done\""),
            "{log}"
        );
    }

    #[test]
    fn a_malformed_enrollment_code_fails_the_bootloader_stage() {
        for bad in ["", "short", "ABCD2345", "abcd234!", "abcd23456"] {
            let (_t, p) = live();
            let inner = machine_runner(&p);
            let r = FakeRunner::new(move |c| {
                if c.tool == Tool::ArchChroot && c.args.iter().any(|a| a == "eclipseos-sb-enroll") {
                    return Ok(format!("{bad}\n").into_bytes());
                }
                inner.capture(c)
            });
            let mut out = Vec::new();
            assert!(
                !apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out),
                "{bad:?}"
            );
            let last = progress(&out).pop().unwrap();
            assert_eq!((last.stage, last.failed), (Stage::Bootloader, true), "{bad:?}");
            assert!(last.enroll_code.is_none());
        }
    }

    #[test]
    fn an_unsigned_nvidia_module_is_refused_after_pacstrap() {
        let (_t, p) = live();
        add_turing(&p);
        let k = p.target.join("usr/lib/modules/6.1-arch1-1");
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.tool == Tool::Pacstrap {
                fs::create_dir_all(k.join("updates/dkms")).unwrap();
                fs::write(k.join("vmlinuz"), b"k").unwrap();
                fs::write(k.join("updates/dkms/nvidia.ko.zst"), b"m").unwrap();
            }
            // modinfo names no signer: the module was built without the key.
            if c.tool == Tool::ArchChroot && c.args.iter().any(|a| a == "modinfo") {
                return Ok(Vec::new());
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let last = progress(&out).pop().unwrap();
        assert_eq!((last.stage, last.failed), (Stage::Pacstrap, true));
        assert!(last.msg.contains("signed"), "{}", last.msg);
        // Nothing past pacstrap ran: no initramfs, no sealing, no enrollment.
        assert!(r
            .calls()
            .iter()
            .all(|(_, a)| !a.iter().any(|x| x == "mkinitcpio" || x == "eclipseos-sb-seal")));
    }

    #[test]
    fn the_nvidia_module_check_runs_after_pacstrap_and_before_the_initramfs() {
        // Turing+, module built: the run completes, drop-in and cmdline in place.
        let (_t, p) = live();
        add_turing(&p);
        let target = p.target.clone();
        let r = dkms_runner(&p, true);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let dropin = fs::read_to_string(target.join("etc/mkinitcpio.conf.d/eclipseos-nvidia.conf")).unwrap();
        assert!(dropin.starts_with("MODULES+=("));
        let conf = fs::read_to_string(target.join("boot/limine.conf")).unwrap();
        assert!(conf.contains("nvidia-drm.modeset=1"));
        let tools = r.tools();
        let strap = tools.iter().position(|t| *t == Tool::Pacstrap).unwrap();
        let chroot = tools.iter().position(|t| *t == Tool::ArchChroot).unwrap();
        assert!(strap < chroot);

        // Turing+, module missing: refused at the Pacstrap stage, before any
        // chroot command (mkinitcpio) or boot entry.
        let (_t, p) = live();
        add_turing(&p);
        let target = p.target.clone();
        let r = dkms_runner(&p, false);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let last = progress(&out).last().cloned().unwrap();
        assert_eq!((last.stage, last.failed), (Stage::Pacstrap, true));
        assert!(last.msg.contains("NVIDIA"), "{}", last.msg);
        assert!(!r.issued(Tool::ArchChroot) && !r.issued(Tool::Efibootmgr));
        assert!(!target.join("boot/limine.conf").exists());

        // No Turing+ GPU: no module needed, no drop-in, no NVIDIA parameters.
        let (_t, p) = live();
        let target = p.target.clone();
        let r = dkms_runner(&p, false);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert!(!target
            .join("etc/mkinitcpio.conf.d/eclipseos-nvidia.conf")
            .exists());
        let conf = fs::read_to_string(target.join("boot/limine.conf")).unwrap();
        assert!(!conf.contains("nvidia"));
    }

    const PASS: &str = "correct horse battery";
    const RECOVERY: &str = "ABCD-EFGH-JKLM-NPQR-STUV-WXYZ-2345-6789";

    fn encrypted_req() -> Request {
        let mut q = req();
        q.plan.encrypt = true;
        q.passphrase = zeroize::Zeroizing::new(PASS.into());
        q.recovery_key = zeroize::Zeroizing::new(RECOVERY.into());
        q
    }

    fn crypt_verb(verb: &'static str) -> impl Fn(&crate::testutil::Logged) -> bool {
        move |l| l.tool == Tool::Cryptsetup && l.args.first().map(String::as_str) == Some(verb)
    }

    #[test]
    fn an_encrypted_run_formats_unlocks_and_boots_from_the_mapper() {
        let (_t, p) = live();
        let (target, dev) = (p.target.clone(), p.dev.clone());
        let r = machine_runner(&p);
        let mut out = Vec::new();
        let q = encrypted_req();
        assert!(
            apply(&env(p, &r, &AllowConfirm, None), &q, &mut out),
            "{:?}",
            progress(&out).last()
        );
        let log = r.log.borrow();
        let pos = |f: &dyn Fn(&crate::testutil::Logged) -> bool| log.iter().position(f).unwrap();
        let fmt = pos(&crypt_verb("luksFormat"));
        let add = pos(&crypt_verb("luksAddKey"));
        let open = pos(&crypt_verb("open"));
        let close = pos(&crypt_verb("close"));
        let mkfs = pos(&|l| l.tool == Tool::MkfsExt4);
        let mount = pos(&|l| l.tool == Tool::Mount && l.args.iter().all(|a| a != "--mkdir"));
        let umount = pos(&|l| l.tool == Tool::Umount);
        assert!(fmt < add && add < open && open < mkfs && mkfs < mount && umount < close);
        // The filesystem and the mount are on the mapper, the container is p2.
        let mapper = dev.join("mapper/cryptroot");
        assert_eq!(log[mkfs].args.last().unwrap(), &mapper.to_string_lossy());
        assert_eq!(log[mount].args[0], mapper.to_string_lossy());
        assert!(log[fmt].args.iter().any(|a| a == "luks2"));
        assert!(log[fmt].args.iter().any(|a| a == "argon2id"));
        assert!(log[fmt].args.last().unwrap().ends_with("nvme0n1p2"));
        // Secrets travel on stdin and the new-key channel only.
        assert_eq!(log[fmt].stdin.as_deref(), Some(PASS.as_bytes()));
        assert_eq!(log[add].stdin.as_deref(), Some(PASS.as_bytes()));
        assert_eq!(log[add].new_key.as_deref(), Some(RECOVERY.as_bytes()));
        assert_eq!(log[open].stdin.as_deref(), Some(PASS.as_bytes()));
        for l in log.iter() {
            assert!(
                l.args.iter().all(|a| !a.contains(PASS) && !a.contains(RECOVERY)),
                "{:?}",
                l.tool
            );
        }
        // Boot: LUKS uuid on the command line, systemd initramfs, cryptsetup installed.
        let conf = fs::read_to_string(target.join("boot/limine.conf")).unwrap();
        let want = "rd.luks.name=1234-ABCD=cryptroot root=/dev/mapper/cryptroot rootfstype=ext4 rw";
        assert_eq!(conf.matches(want).count(), 3, "{conf}");
        assert!(!conf.contains("root=UUID="));
        let dropin = fs::read_to_string(target.join("etc/mkinitcpio.conf.d/eclipseos-encrypt.conf")).unwrap();
        assert!(dropin.contains("sd-encrypt filesystems"));
        assert!(log
            .iter()
            .any(|l| l.tool == Tool::Pacstrap && l.args.iter().any(|a| a == "cryptsetup")));
        // Nothing the user typed reached the progress stream.
        let text = String::from_utf8(out).unwrap();
        assert!(!text.contains(PASS) && !text.contains(RECOVERY));
    }

    #[test]
    fn a_plain_run_never_touches_cryptsetup_or_the_systemd_initramfs() {
        let (_t, p) = live();
        let target = p.target.clone();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert!(!r.issued(Tool::Cryptsetup));
        assert!(!target
            .join("etc/mkinitcpio.conf.d/eclipseos-encrypt.conf")
            .exists());
        let conf = fs::read_to_string(target.join("boot/limine.conf")).unwrap();
        assert!(conf.contains("root=UUID="));
    }

    #[test]
    fn a_failed_encrypted_run_closes_the_mapper_and_nothing_runs_before_confirm() {
        // Fails after the container is open: the mapper must still be closed.
        let (_t, p) = live();
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.tool == Tool::MkfsExt4 {
                return Err(Error::Command {
                    tool: "mkfs.ext4",
                    code: Some(1),
                });
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(!apply(
            &env(p, &r, &AllowConfirm, None),
            &encrypted_req(),
            &mut out
        ));
        let log = r.log.borrow();
        let last = log.iter().rposition(|l| l.tool == Tool::Cryptsetup).unwrap();
        assert_eq!(log[last].args[0], "close");
        drop(log);

        // Denied erase: cryptsetup is only asked for its version.
        let (_t, p) = live();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(!apply(
            &env(p, &r, &DenyConfirm, None),
            &encrypted_req(),
            &mut out
        ));
        assert!(r
            .log
            .borrow()
            .iter()
            .filter(|l| l.tool == Tool::Cryptsetup)
            .all(|l| l.args == ["--version"]));
    }

    #[test]
    fn encryption_requests_with_bad_secrets_are_refused_before_any_command() {
        type Mutate = fn(&mut Request);
        let cases: [Mutate; 5] = [
            |q| q.passphrase = zeroize::Zeroizing::new("short".into()),
            |q| q.passphrase = zeroize::Zeroizing::new("long enough\n".into()),
            |q| q.recovery_key = zeroize::Zeroizing::new("not-a-key".into()),
            |q| q.recovery_key = Default::default(),
            |q| q.plan.encrypt = false,
        ];
        for mutate in cases {
            let (_t, p) = live();
            let r = machine_runner(&p);
            let mut q = encrypted_req();
            mutate(&mut q);
            let mut out = Vec::new();
            assert!(!apply(&env(p, &r, &AllowConfirm, None), &q, &mut out));
            assert_eq!(progress(&out).last().unwrap().stage, Stage::Validate);
            assert!(!r.issued(Tool::Cryptsetup) && !r.issued(Tool::Sgdisk));
        }
    }

    #[test]
    fn a_medium_without_cryptsetup_refuses_before_the_erase() {
        let (_t, p) = live();
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.tool == Tool::Cryptsetup {
                return Err(Error::Command {
                    tool: "cryptsetup",
                    code: None,
                });
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(!apply(
            &env(p, &r, &AllowConfirm, None),
            &encrypted_req(),
            &mut out
        ));
        assert_eq!(progress(&out).last().unwrap().stage, Stage::Preflight);
        assert!(!r.issued(Tool::Sgdisk));
    }

    fn add_amd(p: &Paths) {
        let d = p.sys_pci.join("0000:03:00.0");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("class"), "0x030000\n").unwrap();
        fs::write(d.join("vendor"), "0x1002\n").unwrap();
    }

    #[test]
    fn the_gaming_entry_enables_multilib_and_adds_the_matching_32_bit_driver() {
        let (_t, p) = live();
        add_amd(&p);
        let (target, conf) = (p.target.clone(), p.install_pacman_conf.clone());
        let r = machine_runner(&p);
        let mut q = req();
        q.plan.candidates.push("app-gaming".into());
        let mut out = Vec::new();
        assert!(
            apply(&env(p, &r, &AllowConfirm, None), &q, &mut out),
            "{:?}",
            progress(&out).last()
        );
        // The install's conf and the target's both carry [multilib].
        assert!(fs::read_to_string(&conf)
            .unwrap()
            .contains("\n[multilib]\nInclude"));
        let tc = fs::read_to_string(target.join("etc/pacman.conf")).unwrap();
        assert!(tc.contains("\n[multilib]\nInclude"), "{tc}");
        // Resolved before the erase and installed in the one pacstrap.
        let log = r.log.borrow();
        for tool in [Tool::Pacman, Tool::Pacstrap] {
            let c = log
                .iter()
                .rfind(|l| l.tool == tool && l.args.iter().any(|a| a == "steam"))
                .unwrap_or_else(|| panic!("{tool:?} lacks steam"));
            for want in [
                "gamescope",
                "gamemode",
                "mangohud",
                "lib32-mesa",
                "lib32-vulkan-radeon",
            ] {
                assert!(c.args.iter().any(|a| a == want), "{tool:?} {want}");
            }
            assert!(!c.args.iter().any(|a| a == "lib32-nvidia-utils"));
        }
    }

    #[test]
    fn without_the_gaming_entry_multilib_stays_off() {
        let (_t, p) = live();
        add_amd(&p);
        let (target, conf) = (p.target.clone(), p.install_pacman_conf.clone());
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert!(!fs::read_to_string(&conf).unwrap().contains("\n[multilib]"));
        assert!(!fs::read_to_string(target.join("etc/pacman.conf"))
            .unwrap()
            .contains("\n[multilib]"));
        assert!(!r
            .log
            .borrow()
            .iter()
            .any(|l| l.args.iter().any(|a| a == "steam" || a.starts_with("lib32-"))));
    }

    #[test]
    fn a_medium_without_a_multilib_section_refuses_gaming_before_the_erase() {
        let (_t, p) = live();
        fs::write(&p.live_pacman_conf, "[options]\n").unwrap();
        let r = machine_runner(&p);
        let mut q = req();
        q.plan.candidates.push("app-gaming".into());
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &q, &mut out));
        assert_eq!(progress(&out).last().unwrap().stage, Stage::Preflight);
        assert!(!r.issued(Tool::Sgdisk));
    }

    #[test]
    fn a_failing_stage_stops_the_run_and_unmounts() {
        let (_t, p) = live();
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.tool == Tool::Pacstrap {
                return Err(Error::Command {
                    tool: "pacstrap",
                    code: Some(1),
                });
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let lines = progress(&out);
        let last = lines.last().unwrap();
        assert_eq!((last.stage, last.failed), (Stage::Pacstrap, true));
        assert!(!lines.iter().any(|l| l.stage == Stage::Configure));
        assert!(!r.issued(Tool::ArchChroot));
        assert_eq!(r.tools().last(), Some(&Tool::Umount));
    }

    #[test]
    fn a_failing_password_command_never_reports_the_password() {
        let (_t, p) = live();
        let inner = machine_runner(&p);
        let r = FakeRunner::new(move |c| {
            if c.stdin.is_some() {
                return Err(Error::Command {
                    tool: "arch-chroot",
                    code: Some(1),
                });
            }
            inner.capture(c)
        });
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let raw = String::from_utf8(out).unwrap();
        assert!(raw.contains("\"stage\":\"user\"") && raw.contains("\"failed\":true"));
        assert!(!raw.contains("horse"));
        let dbg = format!(
            "{:?}",
            r.log.borrow().iter().map(|l| l.args.clone()).collect::<Vec<_>>()
        );
        assert!(!dbg.contains("horse"));
    }

    /// The boot helper runs once, in the seeded accent, or `reset` without one.
    #[test]
    fn the_boot_menu_takes_the_live_accent() {
        for (seed, verb, stdin) in [
            (
                Some("general { accent \"#4f9fe0\" }\n"),
                "apply",
                Some("menu=off\nmessages=off\npalette=on\naccent=4f9fe0\n"),
            ),
            (Some("general { layout \"dwindle\" }\n"), "reset", None),
            (None, "reset", None),
        ] {
            let (_t, p) = live();
            if let Some(text) = seed {
                let dir = p.target.parent().unwrap().join("home/liveuser/.config/eclipse");
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("abyss.kdl"), text).unwrap();
            }
            let r = machine_runner(&p);
            let mut out = Vec::new();
            assert!(apply(
                &env(p, &r, &AllowConfirm, Some(my_uid().to_string())),
                &req(),
                &mut out
            ));
            let log = r.log.borrow();
            let calls: Vec<_> = log
                .iter()
                .filter(|l| l.args.iter().any(|a| a.ends_with("/ec-boot-apply")))
                .collect();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0].args.last().unwrap(), verb);
            assert_eq!(calls[0].stdin.as_deref(), stdin.map(str::as_bytes));
        }
    }

    #[test]
    fn seed_problems_do_not_fail_the_install() {
        let (_t, p) = live();
        // No seed at all for the caller.
        let target = p.target.clone();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(apply(
            &env(p, &r, &AllowConfirm, Some(my_uid().to_string())),
            &req(),
            &mut out
        ));
        assert!(!target.join("home/chase/.config").exists());
        let lines = progress(&out);
        assert!(lines
            .iter()
            .any(|l| l.stage == Stage::Seed && l.msg == "seed absent"));
    }

    /// A runner whose first `fails` umounts report busy.
    fn busy_umount(inner: FakeRunner, fails: u32) -> FakeRunner {
        let n = std::cell::Cell::new(0u32);
        FakeRunner::new(move |c| {
            if c.tool == Tool::Umount {
                n.set(n.get() + 1);
                if n.get() <= fails {
                    return Err(Error::Command {
                        tool: "umount",
                        code: Some(32),
                    });
                }
            }
            inner.capture(c)
        })
    }

    #[test]
    fn unmount_retries_and_succeeds_on_a_later_attempt() {
        let (_t, p) = live();
        let r = busy_umount(machine_runner(&p), 2);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let n = r.tools().iter().filter(|t| **t == Tool::Umount).count();
        assert_eq!(n, 3);
        assert!(!r.issued(Tool::Findmnt));
        assert_eq!(progress(&out).last().unwrap().stage, Stage::Done);
    }

    #[test]
    fn the_target_is_synced_after_the_last_chroot_and_before_unmount() {
        let (_t, p) = live();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let t = r.tools();
        let last_chroot = t.iter().rposition(|t| *t == Tool::ArchChroot).unwrap();
        let sync = t.iter().position(|t| *t == Tool::Sync).unwrap();
        let um = t.iter().position(|t| *t == Tool::Umount).unwrap();
        assert!(last_chroot < sync && sync < um);
    }

    #[test]
    fn a_persistent_busy_mount_fails_the_install_and_is_diagnosed() {
        let (_t, p) = live();
        let log_path = p.install_log.clone();
        let r = busy_umount(machine_runner(&p), u32::MAX);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let n = r.tools().iter().filter(|t| **t == Tool::Umount).count();
        assert_eq!(n, 5);
        assert!(r.issued(Tool::Findmnt));
        let last = progress(&out).last().cloned().unwrap();
        assert!(last.failed && last.msg == "could not unmount the target");
        let log = fs::read_to_string(log_path).unwrap();
        assert!(log.contains("still mounted"));
    }

    /// A pacstrap that fails `fails` times with `stderr`, then succeeds.
    fn flaky_pacstrap(p: &Paths, fails: u32, stderr: &'static str) -> FakeRunner {
        let inner = machine_runner(p);
        let n = std::cell::Cell::new(0u32);
        FakeRunner::new(move |c| {
            if c.tool == Tool::Pacstrap {
                n.set(n.get() + 1);
                if n.get() <= fails {
                    return Err(Error::Command {
                        tool: "pacstrap",
                        code: Some(1),
                    });
                }
            }
            inner.capture(c)
        })
        .with_stderr(move |_| stderr.as_bytes().to_vec())
    }

    const STALLED: &str = "error: failed retrieving file 'linux-7.2.11.arch1-1-x86_64.pkg.tar.zst.sig' \
        from fastly.mirror.pkgbuild.com : Operation too slow. Less than 1 bytes/sec transferred the last 10 seconds\n\
        error: failed to commit transaction (unexpected error)\n";

    fn count(r: &FakeRunner, t: Tool) -> usize {
        r.tools().iter().filter(|x| **x == t).count()
    }

    #[test]
    fn a_stalled_download_is_retried_on_a_rotated_mirror_and_then_succeeds() {
        let (_t, p) = live();
        fs::create_dir_all(p.mirrorlist.parent().unwrap()).unwrap();
        fs::write(
            &p.mirrorlist,
            "# mirrors\nServer = https://a/$repo\nServer = https://b/$repo\nServer = https://c/$repo\n",
        )
        .unwrap();
        let ml = p.mirrorlist.clone();
        let conf = p.install_pacman_conf.clone();
        let r = flaky_pacstrap(&p, 2, STALLED);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert_eq!(count(&r, Tool::Pacstrap), 3);
        // Two rotations: a, b, c -> b, c, a -> c, a, b.
        assert_eq!(
            fs::read_to_string(ml).unwrap(),
            "# mirrors\nServer = https://c/$repo\nServer = https://a/$repo\nServer = https://b/$repo\n"
        );
        // Same conf (so the same cache) for every attempt, with the download options.
        let c = fs::read_to_string(conf).unwrap();
        assert!(c.contains("DisableDownloadTimeout") && c.contains("ParallelDownloads = 3"));
        let lines = progress(&out);
        assert_eq!(
            lines
                .iter()
                .filter(|l| l.msg.starts_with("downloads failed"))
                .count(),
            2
        );
        assert!(lines.iter().all(|l| !l.failed));
        assert_eq!(lines.last().unwrap().stage, Stage::Done);
    }

    #[test]
    fn download_retries_are_bounded_and_the_failure_says_what_to_do() {
        let (_t, p) = live();
        let r = flaky_pacstrap(&p, u32::MAX, STALLED);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert_eq!(count(&r, Tool::Pacstrap), 3);
        let last = progress(&out).last().cloned().unwrap();
        assert_eq!((last.stage, last.failed), (Stage::Pacstrap, true));
        assert!(
            last.msg.starts_with("Downloads stalled on every mirror"),
            "{}",
            last.msg
        );
        assert!(last.msg.ends_with("Try again."));
        // The disk is released for the next try.
        assert_eq!(r.tools().last(), Some(&Tool::Umount));
    }

    #[test]
    fn signature_disk_and_unknown_failures_are_not_retried() {
        let cases: [(&'static str, &str); 3] = [
            (
                "error: linux: signature from \"X\" is unknown trust\n:: File is corrupted (invalid or corrupted package (PGP signature)).\n",
                "Package signature check failed",
            ),
            (
                "error: failed to commit transaction (No space left on device)\n",
                "The target disk ran out of space",
            ),
            ("error: something unforeseen\n", "Installing packages failed"),
        ];
        for (stderr, want) in cases {
            let (_t, p) = live();
            let r = flaky_pacstrap(&p, u32::MAX, stderr);
            let mut out = Vec::new();
            assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
            assert_eq!(count(&r, Tool::Pacstrap), 1, "{want}");
            let last = progress(&out).last().cloned().unwrap();
            assert!(last.failed && last.msg.starts_with(want), "{}", last.msg);
        }
    }

    #[test]
    fn a_retry_after_a_failed_attempt_reclaims_leftover_mounts() {
        let (_t, p) = live();
        let t = p.target.display().to_string();
        let mut mi = fs::read_to_string(&p.mountinfo).unwrap();
        mi.push_str(&format!(
            "40 25 259:1 / {t} rw - ext4 /dev/nvme0n1p2 rw\n41 40 259:2 / {t}/boot rw - vfat /dev/nvme0n1p1 rw\n"
        ));
        fs::write(&p.mountinfo, mi).unwrap();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        let tools = r.tools();
        let first_um = tools.iter().position(|t| *t == Tool::Umount).unwrap();
        let first_sg = tools.iter().position(|t| *t == Tool::Sgdisk).unwrap();
        assert!(first_um < first_sg, "unmounted before repartitioning");
        // Nothing disk-changing ran before the erase was confirmed.
        assert_eq!(progress(&out).last().unwrap().stage, Stage::Done);

        // Declined: the leftover mounts are not touched without a yes.
        let (_t, p) = live();
        let t = p.target.display().to_string();
        let mut mi = fs::read_to_string(&p.mountinfo).unwrap();
        mi.push_str(&format!("40 25 259:1 / {t} rw - ext4 /dev/nvme0n1p2 rw\n"));
        fs::write(&p.mountinfo, mi).unwrap();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &DenyConfirm, None), &req(), &mut out));
        assert!(!r.issued(Tool::Umount));
    }

    #[test]
    fn mounts_of_the_disk_elsewhere_still_refuse() {
        let (_t, p) = live();
        let mut mi = fs::read_to_string(&p.mountinfo).unwrap();
        mi.push_str("40 25 259:1 / /media/data rw - ext4 /dev/nvme0n1 rw\n");
        fs::write(&p.mountinfo, mi).unwrap();
        let r = machine_runner(&p);
        let mut out = Vec::new();
        assert!(!apply(&env(p, &r, &AllowConfirm, None), &req(), &mut out));
        assert!(!r.issued(Tool::Sgdisk) && !r.issued(Tool::Umount));
    }
}
