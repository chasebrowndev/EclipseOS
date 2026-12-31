# ec-boot — the startup look

Read the root `CLAUDE.md` first. Not in the TCB list, but `ec-boot-apply` runs as root through pkexec
(polkit `org.eclipse.boot.apply`, `packaging/polkit/`), so treat it like `ec-greeter-apply`: line-by-line owner review.

- Three switches (`menu`, `messages`, `palette`) saved in `/etc/eclipse/boot.conf` (world-readable; `/boot` is not),
  plus an optional `accent=rrggbb` that Settings sends with each change (the root helper never reads user config).
  `ec-boot-apply` is the only writer; it rewrites `limine.conf` first, then the state file.
- It owns only: Limine `timeout`/`quiet`/`term_*`/`interface_branding_colour`, and the `quiet`, `loglevel`,
  `systemd.show_status`, `rd.udev.log_level`, `vt.*` cmdline words. Everything else in `limine.conf` is untouched.
- Default: hidden menu (`timeout: 1` + `quiet: yes`, a key reveals it), quiet console (`show_status=auto`, so a
  failure still surfaces), accent/orange/red VT palette for any text that is shown.
- Callers: Settings (Startup page), the installers (`ec-setup-helper`, `install-eclipseos.sh`, `eclipseos-postinstall.sh`)
  via `ec-boot-apply reset` in the target chroot; `ec-setup-helper` uses `apply` instead when the live session set
  an accent. Only Limine is handled; a UKI's embedded cmdline is not.
