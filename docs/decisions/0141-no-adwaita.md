# 0141 — EclipseOS ships no Adwaita
Status: proposed
Date: 2026-12-15
Deciders: chase (owner), Claude (advisory)

## Context
The shell panes asked the Adwaita icon theme for their system glyphs (volume, wifi,
power, file types) and carried the SVG and raster machinery to resolve and cache
them. Adwaita also reached the system through dependencies: Arch's `gtk3` and `gtk4`
hard-depend on `adwaita-icon-theme` and `adwaita-fonts`, the icon theme on
`adwaita-cursors`, `libxcursor` and `wayland` on `default-cursors` (whose
`index.theme` inherits Adwaita), and the greeter was regreet, a GTK4 program.
The owner wants none of it on the system and a look that is Eclipse's own.

## Options
1. Leave Adwaita installed as a dependency, stop using it in our panes. Does not
   meet "not include it at all".
2. Drop every GTK program (Firefox, zenity, regreet). Removes the browser.
3. A stub package that provides the Adwaita names and ships Eclipse's own themes.

## Decision
Option 3. The shell draws its icons itself (`ec_ui::icons`, one 24-unit geometry, tinted
from theme tokens), the compositor draws its own pointer (the Nib shapes) and writes an
xcursor theme for clients in the user's accent, and `eclipseos-icon-theme` provides
`adwaita-icon-theme`, `adwaita-fonts`, `adwaita-cursors` and `default-cursors`, conflicts
with the real ones, and ships the same icons as an SVG theme (symbolic names as
`currentColor` filled outlines, which GTK recolours) plus the default-accent cursors and
`default/index.theme` inheriting Eclipse. regreet is dropped (ADR 0126 amendment).
Application icons stay on hicolor, which they always owned.

## Consequences
- GTK programs show Eclipse's line icons. The theme covers all 94 real `-symbolic` icon
  names that libgtk-3, libgtk-4 and libadwaita carry (5 more strings in the same sweep are
  not icon names). Names applications ask for beyond that fall back to hicolor; known
  gaps (battery, print and the like) are in `docs/ICONS.md`.
- The icon theme is generated at package build time from the shell's geometry, so the
  panes and the theme cannot drift. The package build runs `ec-ui`'s `icon_theme`
  example and `ec-cursor-theme`.
- A machine that already has the real Adwaita packages keeps them beside this one until
  the user removes them (amendment below).
- The cursor theme in the package is gold. Under a running session the compositor
  regenerates `~/.local/share/icons/Eclipse` in the user's accent.
- `adwaita-fonts` is provided but no fonts ship: GTK falls back to the system sans.

## Revisit when
A GTK or libadwaita program needs an icon the theme lacks and it is visible; Arch changes
what `gtk3`/`gtk4` depend on; or an Eclipse font ships and should be named here.

## Amendment 2027-01-01: no conflicts with the real packages
The decision above had the package conflict with the real ones, expecting a prompt on
machines that already had them. In practice 0.5.0 could not be installed there:
- With an Adwaita update pending in `extra`, both packages are targets of the same
  `pacman -Syu`, and pacman stops with "unresolvable package conflicts". No answer helps.
- With none pending pacman asks, defaulting to No, and `--noconfirm` takes the default.
  The update helper (ADR 0085) runs `--noconfirm`, so the Update button always failed.

`replaces` does not fix it. `[eclipseos]` is listed after `extra`, where pacman finds the
literal package first and never looks for a replacer. With the order reversed, pacman 7.1
still queues the pending upgrade of every replaced name after the first.

So `eclipseos-icon-theme` keeps `provides` and drops `conflicts`. It also stops shipping
`icons/default/index.theme`, which `default-cursors` owns. That file gave the Eclipse
pointer to clients with no `XCURSOR_THEME`; abyss now publishes `XCURSOR_THEME` and
`XCURSOR_SIZE` to user services and D-Bus activation instead.

New installs still get no Adwaita, because the installers name `eclipseos-icon-theme` as a
target. An upgraded machine keeps its copy, which nothing needs; the owner can remove it.
