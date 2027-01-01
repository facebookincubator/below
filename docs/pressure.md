# Pressure stall information (PSI)

The cgroup view shows the pressure stall information that the kernel reports
in each cgroup's `cpu.pressure`, `memory.pressure` and `io.pressure` files. See
the kernel's [PSI documentation](https://www.kernel.org/doc/html/latest/accounting/psi.html)
for details.

* **Some** is the share of time in which at least one task was stalled waiting
  for the resource.
* **Full** is the share of time in which all non-idle tasks were stalled on the
  resource at the same time.

Each value is the kernel's `avg10` figure: a percentage tracked over a
ten-second window, as read when below takes the sample.

## Pressure columns in the cgroup view

* The **General** tab shows full pressure only: `CPU Pressure`, `Mem Pressure`
  and `I/O Pressure`.
* The **Pressure** tab shows both: `CPU Some Pressure`, `CPU Pressure`,
  `Mem Some Pressure`, `Mem Pressure`, `I/O Some Pressure` and `I/O Pressure`.

Values above 40% are highlighted. A column shows `?` when the kernel does not
report the value, for example when `cpu.pressure` has no `full` line.

## Why CPU Pressure can be 0.00% on a busy machine

`CPU Pressure` on the General tab is CPU full pressure. It rises when all
runnable tasks in a cgroup are waiting for a CPU at once, for example when a
`cpu.max` limit holds the cgroup back or when other cgroups keep the CPUs
busy. A cgroup that simply has more runnable tasks than there are CPUs keeps
some of its tasks running, so that wait shows up as CPU some pressure instead.

To see CPU some pressure, switch to the Pressure tab and read
`CPU Some Pressure`. In `below dump cgroup`, the default `pressure` fields
already include `pressure.cpu_some_pct`. Add `--detail` to get both some and
full pressure for every resource:

```bash
$ below dump cgroup -b "10:00" -e "10:10" -f name pressure --detail
```
