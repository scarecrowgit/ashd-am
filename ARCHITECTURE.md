# ashd-am — architecture

Rust + GPUI 0.2.2 (crates.io). The design reference is the Lumen "Monitor" board.

## Build

    nix-shell --run 'cargo build'
    nix-shell --run 'cargo clippy --all-targets -- -D warnings'
    nix-shell --run 'cargo test'          # no display needed

`vendor/xattr` + `[patch.crates-io]` only fix a libc incompatibility in a gpui dependency
(same as ashd-fm). `ASHD_AM_PCI_IDS` (set by shell.nix and the Nix package) points at
hwdata's `pci.ids` for the GPU's marketing name.

Test seams (read once at start; for development on a machine without a battery):

| variable | replaces | |
|---|---|---|
| `ASHD_AM_POWER_SUPPLY_ROOT` | `/sys/class/power_supply` | a directory of fake supplies with the same files (`type`, `status`, `capacity`, `energy_*` or `charge_*`, `power_now` or `current_now`, `voltage_now`, `cycle_count`, `online`) |
| `ASHD_AM_RAPL` | `/run/ashd-power/rapl.json` | `{"t_ms":…,"package_w":…,"cores_w":…,"gpu_w":…,"psys_w":…\|null}`; stale after 15 s |
| `ASHD_AM_DRM_ROOT` | `/sys/class/drm` | connectors `cardN-eDP-1/dpms` (`On` / `Off`) |
| `ASHD_AM_CPU_ROOT` | `/sys/devices/system/cpu` | `online`, `cpuN/cache/index3/shared_cpu_list`, `cpuN/topology/thread_siblings_list`: a processor of several dies, for the loads, the history and the Cores tab |
| `ASHD_AM_HWMON_ROOT` | `/sys/class/hwmon` | `hwmonN/{name,tempI_label,tempI_input}`: the processor's temperatures (`Tctl`, `Tccd1` …) |
| `ASHD_AM_BOOTS` | `journalctl --list-boots --output=json` | a file with that output |

## Threads and data flow

    sampler thread ── reads /proc, /sys every interval (100 ms … 5 s)
        │  counters → rates (live, and separately per 2 s / 10 s history frame)
        ├─ Arc<RwLock<History>>  ← writes a frame every 2 s / 10 s (brief write lock)
        ├─ Store (flock'd)       ← appends 10 s frames, rollups, events (outside the lock)
        └─ smol channel (bounded 2) → Arc<Snapshot> → UI
        └─ every 2 s: battery, mains, panel dpms, RAPL → PowerFrame → History (2 s tier);
           every 10 s → the 8-day tier and power.jsonl (when it holds power.lock)
    `--record-power` ── its own loop: PowerFrame every 30 s (clock-aligned) → power.jsonl
    UI thread (GPUI) ── renders the latest Snapshot (live) or reads History under a read
        lock for the moment under the cursor (table, totals, bucketed series; cached per
        window and history version). Detail-panel reads (/proc/<pid>/fd, environ, locks,
        affinity, ioprio) and pkexec run on GPUI's background executor.

The UI never reads /proc for the table or meters and never blocks on a subprocess.

## Modules

Pure (unit-tested, no display):

| file | what |
|---|---|
| `format.rs` | number/time formatting (`31.3G`, TIME+, clocks, cpu lists) |
| `sys/procfs.rs` | parsers for every /proc and /sys file used |
| `model.rs` | `ProcRow`, `SysFrame`, `Snapshot`, `Event`, `IoPrio` |
| `history.rs` | the time machine: sys frames (24 h), 5-min rollups (7 d), per-process tiers (keyframe + delta encoded; 2 s × 1 h, 10 s × 24 h), metas, events, power samples (2 s × 1 h, 10 s / 30 s × 8 d), bucketing (`Window`, `sys_series`, `proc_series`, `rows_at`) |
| `power.rs` | battery accounting over power samples: spans between samples (boot clock for elapsed time, BOOTTIME − MONOTONIC for time asleep, > 3 min awake without a sample or a reboot = no data), usage per period, sessions since unplug / full, suspends, discharges, average draw, time left, derived lane events, chart series with gaps |
| `store.rs` | jsonl persistence, trimming, single-writer locks (`lock` for sys / events, `power.lock` for `power.jsonl`) |
| `table.rs` | hide / user (a flat list) / sort / tree with folding (sums of folded branches) / search (`!regex`, a flat list, where it matched), tag-with-children |
| `columns.rs` | columns, orders, the default tables and what a narrow table drops; the name is always the first column |
| `keymap.rs` | every key → `Action` per mode (main, search, dialogs and dropdowns), the help text |
| `settings.rs` | Setup state (`$XDG_CONFIG_HOME/ashd-am/settings.json`), ranges, layouts, row density; `version` + `fix()` migrate older files |
| `strict.rs` | the corners of the Lumen design by role, and which icons go with them (`ASHD_STRICT`) |
| `theme.rs` | palettes from the embedded `assets/tokens.json`; state-file path |

System access: `sys/process.rs` (all processes / threads; the unit of each is read once and kept, for the UNIT column), `sys/system.rs` (sensors,
mounts, interfaces, amdgpu sysfs, machine facts, `PowerSources`: the system battery and mains
found by `type`, the internal panel by connector name, the RAPL file), `sys/inspect.rs` (detail panel reads),
`sys/act.rs` (kill, renice, affinity, ioprio, pkexec, strace), `sampler.rs` (the thread,
rates, event detectors).

Dialogs: `app/signal.rs`, `app/setup.rs`, `app/keys.rs`. The signal dialog fixes its targets
when it opens (`Stop`: pid and start time, and what a single target had started); `act::kill_exact`
checks the start time through a pidfd, so a process that took a pid over is never signalled. In
setup every control is a `Ctl` with a place on its page: a click presses it, the arrows walk the
places and Space presses. The keys sheet is `keymap::HELP`; a test presses every key on it.

GPUI: `app/mod.rs` (`AmApp`: state, `Moment` = what is on screen, action handling),
`app/{top,meters,charts,procs,detail,overlays,signal,setup,keys,battery}.rs` (regions; `battery.rs` is the
`B` view), `app/paint.rs` (canvas
lines/areas), `app/kit.rs` (small styled pieces), `app/classic/` (the design of the theme Ash, see Look).

## Loads

`meters.rs` draws the parts 1 to 5 and 7 as columns of six rows; what the machine cannot tell
is left out, a moment nobody measured (`Moment::gone`) shows "—". In the past the numbers are
the mean of the cursor's bucket (`History::sys_over`), the same the curves draw. Each column
knows its room in px: where it is short, lines, units and facts of the head give way (`RowFmt`,
`fit_facts`), names and values stay whole.

- Dies (`Machine::dies`) are the CPUs that share an L3 cache; the loads, the every-core rows of
  the history and the Cores tab all go by them. A die has its temperature
  (`SysFrame::dtemp`) only when k10temp has as many `Tccd` sensors as there are dies.
- `SysFrame::disk` is the busiest whole disk: the one under `/`, unless another is more than
  2 points busier. Its temperature is read every 10 s at most. How full each mount is, and its
  own rates, are live only, so in the past the column keeps the totals.
- amdgpu's video engine comes from `gpu_metrics`. An integrated Intel GPU has no load in sysfs:
  its 3D, video and copy times are added up from the DRM fdinfo of the user's own processes.
- Watts of the processor need the RAPL file.

## History

`app/charts.rs` draws the rows, the job lanes, the ticks and one layer over them all with the
time cursor and the pointer handling. `AmApp::past_sentence` says in the top line what a past
moment was like, `Moment::gone` that nothing was measured then (`Blank::explain` for the empty
list). `settings.every_core` turns the processor row into one line per core.

- **Jobs.** An `Event` has an optional `end`: the last moment it was seen. While a job's root
  process lives (or memory is short) the sampler moves the end with every 2 s frame, and writes
  the event to `events.jsonl` again once a minute and when it is over; `merge_events` keeps the
  latest end of each. Events from older stores have none and are short marks. An app started
  again takes a job up only if the store knows it.
- **Stretches without frames** (`History::blanks`, holes over 90 s): *off* between two boots of
  the journal (read once, on its own thread), *asleep* from the suspend clock while the app
  runs or from the power samples, everything else *not measured*: the app was closed, so
  nothing is claimed about the machine. Holes up to 90 s hold the last value.

## Battery

Everything battery-related appears only when `PowerSources` finds a system battery (`type`
Battery, `scope` not Device): a desktop gets no box, chart rows, toolbar button, key hint,
help section or `power.jsonl`.

On disk, `power.jsonl` holds one `PowerFrame` per line (`t`, `up` CLOCK_BOOTTIME, `sl`
seconds suspended since boot, `l` %, `s` status, optional `w` W, `e` / `ef` Wh, `ac`, `scr`,
`pk` / `co` / `gp` RAPL W). It was added after the other files and the sys / event lines did
not change, so an older store loads as before, just without battery history. Its own lock
lets the light recorder and the app take turns without writing a sample twice.

Wording: on battery the battery's `power_now` is the whole machine's **draw**; on the charger
it is the **charge rate** into the battery and there is no measured total. RAPL's package is
shown as a part of the draw on battery and alone on the charger. `psys` is read but never
shown (on the Surface Laptop 4 it reads about half the battery's draw).

The battery view (`battery::view`) is drawn instead of the window's content while the modal is
`Modal::Battery`; the arrows, PgUp / PgDn, Home and End scroll it. Its numbers come from one
`power::Report`. A day's bar (`power::segments`) follows the same rules as its totals
(`power::usage`), so the two agree. The charger may come or go during a suspend: nobody saw
when, so such a span is time asleep but neither on battery nor on the charger, and what the
pack gained counts as charged.

## Look

There are two designs, and the design is a property of the theme (`ThemeName::design`). Lumen is
the design described here. Ash is drawn as the window was before Lumen: `app/classic` is that
drawing code, on today's state. State, keys, what an action does, its words and its checks are
one for both; `classic::act` holds the few keys that must follow the picture (the order dialog
lists the table's columns, the signals stand in two columns of sixteen). `Settings::use_design`
swaps what the designs keep apart: the tables, the look of the cores, the battery part (which
the classic design shows only when its key asks for it). `AmApp::wear` changes theme and design
while the window is open. What Lumen gains, the classic design has to get too: in its own style
if it warns or protects, else by its key alone.

`--theme NAME` fixes the theme, else one picked in Setup (`theme` in `settings.json`) does.
Otherwise the app reads `$XDG_STATE_HOME/ashd/theme` (the
shell's current theme) at start and polls its mtime once a second; a name it does not have
leaves the current one. Views use the roles of `theme(cx)` (documented on `Theme`), never hex
values. The five load colours are `prism`: colour is always a load, never a state.

Corners of Lumen are named by role in `strict.rs`, and so is the folder the icons come from:
`ASHD_STRICT=0|1|2`, read once at the start like in the shell, picks how strict they are. 2, also
when unset, is the look in use: 0 to 4 px, square switches and tick boxes, icons with square ends
(`assets/icons-2`); the classic design has square corners of its own and `assets/icons-ash`. 0 is the first Lumen look (`assets/icons`), 1 lies between (`assets/icons-1`).
Views never write a radius themselves, except for what is round at every level: the mark of "one
of several" and points of light. An icon is added to all three folders; the stricter ones are the
shell's files of the same name where it has them.

Everything drawn more than once is in `app/kit.rs`: the window's width
classes (`Widths`, `app.widths`), segmented controls, text / icon / bordered buttons, keycaps,
the switch, tooltips, the light line, the lit edge of dialogs, and dropdowns. A dropdown is a
`Modal` for which `is_menu()` holds: `keymap` moves and picks, `AmApp::menu_item` draws its
lines, `kit::menu` places it under its button, a click anywhere else closes it.

In a window up to 860 px the panel of the chosen process takes the list's place
(`side_open`): a click on a row, Enter or a tab key opens it, Esc or its arrow closes it.

Text of processes and files may hold line breaks, and GPUI panics on them when it shapes a
single line: such text goes through `format::one_line`, as `kit::{mono, sans, clipped, fitted}` do.

The chosen process stays chosen (`AmApp::sel`) at a moment of the past when it did not run: no
row is marked, the panel says so, and it is there again when the cursor moves on. One that ends
in the live view stays chosen too (`Chosen`, `find_chosen`): the panel keeps its last row and says
when it ended, until the user moves.

While the view is paused nothing on screen changes by itself: it shows the snapshot and the
events of that moment (`Frozen`), though the history goes on. Only a trace the user started runs on.

## The panel of one process

`app/detail.rs`; what it keeps between frames is `AmApp::panel` (`detail::Panel`), and
`detail::sync` runs before every frame: it reads the unit (`/proc/<pid>/cgroup`) for the Info
tab and ends a trace that is out of sight (another tab or process, the panel closed, the battery
view). The other tabs show `AmApp::inspect`,
read again every 2 s. What the kernel does not tell (disk traffic and graphics of other
users' processes, waiting for the disk while `kernel.task_delayacct` is off) is a "—".

A trace starts only from its button. `Strace` runs `strace -tt -T -f`; `TraceLog` counts the
calls (rate over the last 3 s) and adds up what `-T` measured per call: the shares under the
list are of the time spent inside calls, waiting included, over all threads. strace gets
SIGINT when the trace stops and, through PR_SET_PDEATHSIG, when the app ends. One started
through `pkexec` runs as root and cannot be signalled: the app closes its pipe, and it ends
at the next line it writes.

## Known gaps

- per-process network rates are not tracked (the NET column shows —)
- per-core temperatures are not shown (k10temp only exposes Tctl / Tccd)
- the load of an integrated Intel GPU misses what other users' processes do on it; `xe` is not read
- the Cores and Disk tabs and nice set a process's main thread, like `taskset`, `ionice` and
  `renice` without their "all threads" options
- open files, environment, locks, affinity and i/o priority are live data even when the
  cursor is in the past; per-process history does not include threads
- per-process GPU % comes from DRM fdinfo, so only your own processes have it
- only the first system battery is read (no dual-battery laptops); the screen-on time comes
  from the internal panel's DRM `dpms`, so an external monitor with the lid closed counts as
  "screen off"
- the state of a sample holds until the next one, so with `--record-power 30` screen and
  plug changes are placed within 30 s
