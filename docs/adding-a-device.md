# Adding a device

A headset is one TOML file in [`devices/`](../devices). Start from
[`hp-vr1000.toml`](../devices/hp-vr1000.toml).

## Try a recipe without rebuilding

Put the file in `~/.config/vinux/devices/` and run `vinux doctor`. Recipes there are loaded on every run,
and one with the same `id` as a built-in recipe replaces it. If the file has a mistake, the doctor lists it
under "Skipped recipes" with the reason.

## The format

```toml
schema = 1                    # recipe format version
id = "hp-vr1000"              # lowercase letters, digits and dashes; also the file name
name = "HP Windows Mixed Reality Headset (VR1000)"
vendor = "HP"
family = "Windows Mixed Reality"
released = 2017               # optional
runtime = "Monado"            # the OpenXR runtime that drives it
driver = "wmr"                # the driver inside that runtime
```

### `[[usb]]`: the devices the headset exposes

Run `lsusb` with the headset plugged in and unplugged to find them.

```toml
[[usb]]
id = "03f0:0367"              # vid:pid as lsusb prints it
name = "Headset control"
role = "hmd"                  # hmd | sensors | controller | audio | hub
identifies = true             # seeing this device means the headset is plugged in
required = true               # the headset cannot work without it
min_speed_mbps = 5000         # optional: slowest link it works on (5000 = USB 3)
```

- At least one entry needs `identifies = true`. Leave it off for parts shared between models, such as hubs
  or the sensor board every WMR headset uses.
- `role` matters for access checks: the runtime opens `hmd`, `sensors` and `controller` devices itself.

### `[[require]]`: what must be true on the machine

```toml
[[require]]
id = "monado"                 # unique within the recipe
kind = "command"              # which probe to run
name = "monado-service"       # fields of that probe
severity = "fail"             # fail | warn | info: what it means when this is not met
title = "Monado is installed"
why = "Monado is the OpenXR runtime that carries the WMR driver for this headset."
fix = "Install Monado from your distro, or let Envision build it with its WMR profile."
```

| `severity` | Use it when |
| --- | --- |
| `fail` | The headset will not work. |
| `warn` | It works, but badly or unreliably. |
| `info` | It is a suggestion. |

Probe kinds and their fields are listed in [Architecture](architecture.md#requirements-and-probes), along
with which ones `vinux fix` can satisfy by itself.

Write `title` as the state you want ("Monado is installed"), `why` as what goes wrong without it, and `fix`
as what the user should do. Text between backticks is shown as code.

Always write `fix`, also for a requirement vinux can satisfy itself. It is what the user sees as the way to
do it by hand, and what is left when vinux cannot make the change on their machine.

### What `vinux fix` does with a recipe

Nothing in a recipe is run or written as it stands. vinux derives its changes from the entries:

- `device-access` and `usb-power-on` produce udev rules for the ids under `[[usb]]`: access for the devices
  whose `role` the runtime opens, and no autosuspend for all of them.
- `file-capability` grants the capability to the command, and only `cap_sys_nice`. Ask for another one and
  the requirement becomes a step the user does by hand.
- `kernel-param` sets the parameter now and at every boot.

`vinux fix --dry-run` with the headset plugged in shows what your recipe leads to, without changing
anything.

### `[[mode]]`: the ways to run it

Optional. Each mode is a name for the environment the runtime is started with by `vinux run` and **Start VR**.
The first one is the default, so put the one that works first.

```toml
[[mode]]
id = "rotation-only"                 # what `vinux run --mode` takes: lowercase, digits, dashes
name = "Rotation only"               # what the app shows
description = "Follows where you look, not where you walk."
env = { WMR_SLAM = "0" }             # optional; variable names in capitals

[[mode]]
id = "room-scale"
name = "Room scale"
description = "Follows you through the room."
env = { WMR_SLAM = "1" }
needs = ["basalt"]                   # optional; ids of `[[require]]` entries
```

Say in the description what the user gets and what they give up. Give every mode the variables that make it
what it is, also when that is the runtime's default today: defaults differ between versions and patched
builds, and a mode that relies on one silently becomes another mode.

`needs` lists the requirements the mode cannot work without. A tracker can be a warning for the headset,
which still works without it, and a need of the one mode that is about tracking: `vinux run` then refuses to
start that mode while the requirement is unmet, and says what the doctor saw, instead of starting a session
that is not what was asked for. A mode may not set `PATH`, `HOME` or the
`LD_*` variables that decide what code the runtime loads. A recipe without modes gets one, *Default*, that
starts the runtime as it comes.

### `[[controller]]`: motion controllers that pair over Bluetooth

Optional. List the controllers that pair with the PC's own Bluetooth (not through the headset), one per
hand, by the name they announce. The app's Controllers page and `vinux controllers` use them to show whether each one
is paired and connected, and to connect or disconnect it.

```toml
[[controller]]
hand = "left"                               # left or right, each at most once
bluetooth_name = "Motion controller - Left" # what the controller announces; take it from the driver

[[controller]]
hand = "right"
bluetooth_name = "Motion controller - Right"
```

Take the names from the runtime's driver, the way it tells the hands apart (for WMR, Monado's
`wmr_common.h`), not from your own controllers' aliases.

### `[[known_issue]]`: what goes wrong even when every check passes

```toml
[[known_issue]]
title = "Controllers are rotation-only"
detail = "Monado's WMR driver tracks these controllers with their IMU alone."
workaround = "..."            # optional
seen_on = "Monado 25.1.0"     # optional, the setup you saw it on
```

## Before opening a pull request

- State in a comment at the top of the recipe where the facts come from: driver source, udev rules, your
  own machine. Only list what you have checked.
- Run `cargo test --workspace`. The tests load every recipe in `devices/`.
- Paste the output of `vinux doctor` and `vinux fix --dry-run` with the headset plugged in into the pull
  request.
