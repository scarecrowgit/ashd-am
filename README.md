# ashd-am

An activity monitor for Wayland, written in Rust with [GPUI](https://gpui.rs): everything
htop and btop do, plus a time cursor. Part of a niri desktop rice; follows its theme
(Ash, Ink, Midnight, Moss, Lumen).

- meters: cpu per core (bar / text / graph, usr·sys·nice·irq split, frequency, Tctl, load,
  uptime, tasks), memory (used / shared / buffers / cache / available, swap, filesystems with
  r/w), network per interface (`b` / `N`, peaks, totals), amdgpu (util, VRAM, power, sclk, fan,
  from sysfs)
- history charts for cpu, memory, gpu, network and disk with the selected process overlaid
  and an event lane (jobs you started, memory pressure, OOM kills, resume from suspend)
- **time cursor**: hover a chart to preview a moment, click to pin it, `←` `→` (`⇧` ×10) to
  step, `{` `}` for the range (5 min, 1 h, 24 h, 7 days). The table, meters and detail panel
  all show that moment
- process table: tree or list, folding, threads, kernel threads, every htop sort key, search
  that narrows the table to the matches (`F3` `/` `F4` `\` `f`, `!regex`), tags, follow, pause, one user, screens with
  their own columns (`Tab`)
- detail panel: cpu / memory over the range, state, parent, open files, environment,
  `strace -p`, file locks, cpu affinity, i/o priority
- actions: nice (`F7` `F8`), signals (`F9` `k`); falls back to `pkexec` when the kernel says no

History: totals every 2 s for 24 h and per-process samples (2 s for the last hour, 10 s for
24 h) in memory; totals every 10 s on disk in `$XDG_STATE_HOME/ashd-am/`, rolled up to 5-minute
averages after 24 h and kept for 7 days. `ashd-am --record` keeps recording without a window.

## Build and run

NixOS / Nix: everything goes through `shell.nix`.

```sh
nix-shell --run 'cargo run -- [--theme ash|ink|midnight|moss|lumen]'
nix-shell --run 'cargo test'
```

Keys: `F1` in the app. Code layout: [ARCHITECTURE.md](ARCHITECTURE.md).

## License

MIT, see [LICENSE](LICENSE). `vendor/xattr` keeps its own MIT/Apache-2.0 licence.
