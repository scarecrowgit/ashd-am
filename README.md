# ashd-am

An activity monitor for Wayland, written in Rust with [GPUI](https://gpui.rs): everything
htop and btop do, plus a time cursor. Part of a niri desktop rice; follows its theme
(Lumen, Ash; Ash also keeps the layout from before Lumen).

- loads: the processor core by core and by die (curves / lines / numbers, frequency,
  temperatures, load), memory (used / shared / buffers / cache / free, swap), network per
  interface (menu or `n`: in, out, totals), graphics from sysfs (video, VRAM, power, clock,
  heat, fan; on an Intel laptop 3D, video and copy of your own programs), disks (how full,
  read and write, how busy, heat), and on a laptop the battery (time left or to full, draw or
  charge rate, average, the processor's share from RAPL when the `ashd-power` helper writes
  it, cycles, health). `1` to `7` show and hide the parts, `Ctrl+1` to `Ctrl+4` pick a layout
- history of the processor, memory, network, graphics and disks, a colour each, with the
  selected process in white, or every core over time (`g`, or a click on "Processor"); hover
  shows a moment, click pins it, drag moves it. Under it the jobs you started, each a line from
  its beginning to its end, when memory was short, what the kernel stopped, and when the
  machine was off, asleep or simply not measured. On a laptop also the battery's level and
  draw (on the charger: what goes into the battery); the lines break where nothing was measured
- battery view (`b`, in place of the whole window): time left; what is in the pack, its
  health, cycles and voltage; time awake and asleep, screen on and off, energy used and
  charged and how long a full pack lasts, since the last full charge, today and over seven
  days; where the draw goes (RAPL); each day by the hour; the last nights with their drain and
  the last stretches from one charger to the next. Hours with no samples stay empty, they are
  never counted as idle
- **time cursor**: hover the history to preview a moment, click to pin it, `←` `→` (`⇧` ×10) to
  step, `{` `}` for the range (5 min, 1 h, 24 h, 7 days). The list, the loads and the panel
  all show that moment
- process list: tree or list, folding (a folded branch shows the sum of what is inside),
  threads (`h`), kernel threads (`K`), any order (`F6`, `i` turns it over), a search that
  leaves a flat list of the matches (`F3` `/` `f`, `!pattern`, `n` for the next one), tags,
  follow, pause, one user, tables with their own columns (`Tab`): Main, and Disk with the
  read and write rates of every process
- panel of the chosen process: processor, memory, graphics and disk over the range, its facts,
  systemd unit and what it started; open files, environment, system calls (`strace`, from a
  button: calls a second and where the time goes), file locks and who waits for them, the
  cores it may use (by die), its disk class
- actions: nice (`F7` `F8`), signals (`F9` `k`); falls back to `pkexec` when the kernel says no

History: totals every 2 s for 24 h and per-process samples (2 s for the last hour, 10 s for
24 h) in memory; totals every 10 s on disk in `$XDG_STATE_HOME/ashd-am/`, rolled up to 5-minute
averages after 24 h and kept for 7 days. `ashd-am --record` keeps recording without a window.
On a laptop the battery samples (`power.jsonl`, 8 days) are what the battery view counts;
`ashd-am --record-power` records only those, every 30 s, for a user service:

```ini
[Service]
ExecStart=/path/to/ashd-am --record-power 30
Restart=on-failure
```

It wakes once per 30 s (aligned to the clock), reads a dozen sysfs files and nothing in
/proc, and steps aside while the app or `--record` is writing the same file.

## Build and run

NixOS / Nix: everything goes through `shell.nix`.

```sh
nix-shell --run 'cargo run -- [--theme lumen|ash]'
nix-shell --run 'cargo test'
```

Keys: `F1` in the app. Code layout: [ARCHITECTURE.md](ARCHITECTURE.md).

## License

MIT, see [LICENSE](LICENSE). `vendor/xattr` keeps its own MIT/Apache-2.0 licence.
