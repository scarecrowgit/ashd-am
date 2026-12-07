# ashd-am — architecture

Rust + GPUI 0.2.2 (crates.io). The design reference is the "Tasks — htop and btop, with
history" board; its colours are the Ash theme.

## Build

    nix-shell --run 'cargo build'
    nix-shell --run 'cargo clippy --all-targets -- -D warnings'
    nix-shell --run 'cargo test'          # no display needed

`vendor/xattr` + `[patch.crates-io]` only fix a libc incompatibility in a gpui dependency
(same as ashd-fm). `ASHD_AM_PCI_IDS` (set by shell.nix and the Nix package) points at
hwdata's `pci.ids` for the GPU's marketing name.

## Threads and data flow

    sampler thread ── reads /proc, /sys every interval (100 ms … 5 s)
        │  counters → rates (live, and separately per 2 s / 10 s history frame)
        ├─ Arc<RwLock<History>>  ← writes a frame every 2 s / 10 s (brief write lock)
        ├─ Store (flock'd)       ← appends 10 s frames, rollups, events (outside the lock)
        └─ smol channel (bounded 2) → Arc<Snapshot> → UI
    UI thread (GPUI) ── renders the latest Snapshot (live) or reads History under a read
        lock for the moment under the cursor (table, totals, bucketed series; cached per
        window and history version). Detail-panel reads (/proc/<pid>/fd, environ, locks,
        affinity, ioprio) and pkexec run on GPUI's background executor.

The UI never reads /proc for the table or meters and never blocks on a subprocess.

## Modules

Pure (unit-tested, no display):

| file | what |
|---|---|
| `format.rs` | number/time formatting (`31.3G`, TIME+, uptime, clocks, cpu lists) |
| `sys/procfs.rs` | parsers for every /proc and /sys file used |
| `model.rs` | `ProcRow`, `SysFrame`, `Snapshot`, `Event`, `IoPrio` |
| `history.rs` | the time machine: sys frames (24 h), 5-min rollups (7 d), per-process tiers (keyframe + delta encoded; 2 s × 1 h, 10 s × 24 h), metas, events, bucketing (`Window`, `sys_series`, `proc_series`, `rows_at`) |
| `store.rs` | jsonl persistence, trimming, single-writer lock |
| `table.rs` | hide / user / filter (`!regex`) / sort / tree with folding, search, tag-with-children |
| `columns.rs` | column definitions, sort order, screens |
| `keymap.rs` | every key → `Action` per mode (main, prompt, dialogs), the help text |
| `settings.rs` | Setup state (`$XDG_CONFIG_HOME/ashd-am/settings.json`), ranges, presets |
| `theme.rs` | palettes from the embedded `assets/tokens.json`; state-file path |

System access: `sys/process.rs` (all processes / threads), `sys/system.rs` (sensors,
mounts, interfaces, amdgpu sysfs, machine facts), `sys/inspect.rs` (detail panel reads),
`sys/act.rs` (kill, renice, affinity, ioprio, pkexec, strace), `sampler.rs` (the thread,
rates, event detectors).

GPUI: `app/mod.rs` (`AmApp`: state, `Moment` = what is on screen, action handling),
`app/{top,meters,charts,procs,detail,overlays}.rs` (regions), `app/paint.rs` (canvas
lines/areas), `app/kit.rs` (small styled pieces).

## Theme

`--theme NAME` fixes the theme. Otherwise the app reads `$XDG_STATE_HOME/ashd/theme` (the
shell's current theme) at start and polls its mtime once a second. Setup → Colors switches
for the session. Views use `theme(cx)` fields; the mock's extra greys (#7A776F, #4A4842,
#22221E) are derived (`ctx`, `dim`, `area`).

## Known gaps

- per-process network rates are not tracked (the NET column shows —)
- per-core temperatures are not shown (k10temp only exposes Tctl / Tccd)
- open files, environment, locks, affinity and i/o priority are live data even when the
  cursor is in the past; per-process history does not include threads
- per-process GPU % comes from DRM fdinfo, so only your own processes have it
