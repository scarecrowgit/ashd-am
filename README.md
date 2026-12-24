# ashd-am

An activity monitor for Wayland, written in Rust with [GPUI](https://gpui.rs): everything
htop and btop do, plus a time cursor. Part of a niri desktop rice; follows its theme
(Lumen, Ash).

- meters: cpu per core (bar / text / graph, usr·sys·nice·irq split, frequency, Tctl, load,
  uptime, tasks), memory (used / shared / buffers / cache / available, swap, filesystems with
  r/w), network per interface (`n`, peaks, totals), amdgpu (util, VRAM, power, sclk, fan,
  from sysfs), and on a laptop the battery (level, draw from the battery or charge rate, time
  left or to full at the 5-minute average, the CPU package's share from RAPL when the
  `ashd-power` helper writes it; it takes the gpu box's place when there is no amdgpu)
- history charts for cpu, memory, gpu, network and disk with the selected process overlaid
  and an event lane (jobs you started, memory pressure, OOM kills, resume from suspend); on a
  laptop also battery level and power (draw / charge rate, time on the charger tinted, suspends
  and unrecorded stretches bridged by a dashed line, never an invented draw) and lane marks
  for charger plugged in / unplugged, 20 % and 10 %, and each suspend with its drain
- battery view (`b`): usage today, yesterday, each of the last 7 days, since unplugged and
  since the last full charge — screen on, awake with the screen off, asleep, on battery, on
  the charger, Wh and % spent, average draw with the screen on, drain while asleep, Wh charged
  and plug-ins — then each suspend, the last discharges, where the draw goes (RAPL) and the
  pack's health, cycles and voltage. Time with no samples is shown as no data, not as idle
- **time cursor**: hover a chart to preview a moment, click to pin it, `←` `→` (`⇧` ×10) to
  step, `{` `}` for the range (5 min, 1 h, 24 h, 7 days). The table, meters and detail panel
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
