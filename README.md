# vinux

Get old and new VR headsets running on Linux, including the ones nobody supports any more.

Getting a headset to work on Linux usually means collecting udev rules, kernel parameters, runtime patches
and environment variables from forum posts until it runs. vinux turns that into data: one recipe per headset
that says how to recognise it and what the machine needs, and tools that read those recipes.

vinux does not replace [Monado](https://monado.dev), [Envision](https://gitlab.com/gabmus/envision) or
WiVRn. It sits on top of them and knows what each headset needs from them.

![The vinux doctor showing an HP WMR headset on a machine that is not set up yet](docs/img/doctor.png)

*The app running against the built-in demo machine (see [Try it without a headset](#try-it-without-a-headset)).*

## Status

Early. Today vinux has one tool, the **doctor**: it detects the headset that is plugged in, checks everything
its recipe asks for and tells you what to fix. It is read-only and changes nothing on the machine.

Applying the fixes for you, launching sessions and calibration come next. See the [roadmap](docs/roadmap.md).

| Headset | Runtime | Recipe |
| --- | --- | --- |
| HP Windows Mixed Reality Headset (VR1000) | Monado, `wmr` driver | [`devices/hp-vr1000.toml`](devices/hp-vr1000.toml) |

Your headset is not there? A recipe is one TOML file: [Adding a device](docs/adding-a-device.md).

## Build

Needs a recent stable Rust toolchain (edition 2024).

```sh
cargo build --release
./target/release/vinux
```

## Use

```sh
vinux                 # open the app; it rescans every few seconds
vinux doctor          # the same report in the terminal
vinux doctor --json   # for scripts
```

`vinux doctor` exits with:

| Code | Meaning |
| --- | --- |
| 0 | The headset should work. There may be warnings. |
| 1 | Something the headset requires is missing. |
| 3 | No headset vinux knows is plugged in. |

### Try it without a headset

vinux can read a captured machine instead of the real one. This writes a demo machine with an HP VR1000
plugged into a fresh install and points the doctor at it:

```sh
cargo run -p vinux-core --features fixture --example fixture -- /tmp/vr fresh
env VINUX_SYSROOT=/tmp/vr HOME=/home/vr PATH=/usr/bin ./target/release/vinux doctor
```

Use `ready` instead of `fresh` for a machine that is fully set up.

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features
cargo test --workspace
```

How the pieces fit: [Architecture](docs/architecture.md).

## License

[MIT](LICENSE).
