# 0135 — Game launchers run on the discrete GPU in hybrid mode; panes stay on the iGPU by power preference
Status: proposed
Date: 2026-12-07
Deciders: chase (owner), Claude (advisory)
Relies on: 0084, 0086, 0104

## Context

On alayna-laptop-2 (Intel Raptor Lake iGPU primary, RTX 4050 Mobile) games never
reached the NVIDIA GPU in `hybrid` mode. Steam was started by the taskbar, no
desktop entry asked for the discrete GPU, and `misc.discrete-gpu-apps` was empty,
so ADR 0084's PRIME offload environment was never added.

Two hand-written systemd drop-ins made it worse. Each set
`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/intel_icd.json` on `ec-hyperion-bar`,
`ec-desktop`, `ec-wallpaper` and `ec-toasts`, presumably to keep the iced panes
off the NVIDIA card (ADR 0104: iced_wgpu defaults to `HighPerformance`). The taskbar
launches Steam, so Steam and every Proton game inherited the pin. The Vulkan
loader then offered only the Intel driver: DXVK logged `Found device: Intel` and
`Skipping: Device filter`, and no offload variable could change that.

Switching to `dedicated` ran games on the RTX but moves all compositing onto it,
and every output on the iGPU becomes a copy target (ADR 0086; KNOWNBUGS GPU-03).
That is a high price for running games.

## Decision

1. **Launcher ids offload in `hybrid`.** `ec-services::apps` treats Steam, Lutris,
   Heroic, Bottles and Prism Launcher as if their desktop entry carried
   `PrefersNonDefaultGPU`. The whole process tree inherits the offload
   environment, so Proton and Wine games reach the dGPU without per-game launch
   options. `integrated` still never offloads, and `misc.gpu-mode` otherwise
   decides as in ADR 0084.
2. **An offloaded launch drops Vulkan driver pins.** `VK_DRIVER_FILES`,
   `VK_ICD_FILENAMES` and `VK_LOADER_DRIVERS_SELECT` are removed from the child's
   environment, because they hide the dGPU from the loader.
3. **Panes choose the iGPU by power preference.** The four pane units set
   `WGPU_POWER_PREF=low` (the unit-`Environment=` option of ADR 0104 §5) so no
   one needs a Vulkan pin. Every launch removes `WGPU_POWER_PREF` from the child's
   environment: it is a setting of the panes and must not steer an app that was
   offloaded.

## Consequences

- Steam's own UI runs on the dGPU in `hybrid`, which keeps the card awake while
  Steam is open. A per-game setup (Steam launch options) would avoid that and is
  not automatic. To check on the laptop: whether the dGPU returns to D3 after
  Steam exits (ADR 0084 owes the same check).
- A pin set outside the launch path (a shell, a script, a unit of the user's own)
  is untouched; only launches through `ec-services::apps` are cleaned.
- Apps started outside the launcher and bar do not offload; that is unchanged.
- External-monitor artifacts on the NVIDIA port are the CPU-copy route
  (GPU-03, GPU-04) and are not addressed here.
- The installer seed (`ec-setup-helper::seed`) is unchanged: it drops every
  `misc.*` key by design, and the launcher list needs no config.

## Revisit when

- Steam's UI on the dGPU costs noticeable battery in `hybrid`.
- A game launcher outside the list needs offloading often enough to want a
  user setting more than the existing `misc.discrete-gpu-apps`.
