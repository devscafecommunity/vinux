# Roadmap

Each step is one pull request. Nothing below the first line exists yet.

| | Step | What it adds |
| --- | --- | --- |
| done | **Doctor** | Recipes, USB detection, read-only checks, the app and `vinux doctor`. First recipe: HP VR1000. |
| next | **Deeper diagnosis** | Is the headset's display connected and seen as a headset? Is the USB link dropping (`error -71` in the kernel log)? Are the controllers paired? |
| | **Fix** | `vinux fix` and a button in the app: apply what a recipe asks for (udev rules, file capabilities, kernel parameters) with a backup and a `revert`. One backend per distro and bootloader. |
| | **More headsets** | The rest of the WMR family first, since Monado's driver already lists their USB ids. Then Rift, Vive and Index, PSVR, and standalone headsets over WiVRn. |
| | **Runtime patches** | Recipes can carry patches for the runtime, such as the WMR controller fixes that made the VR1000 usable, and vinux builds a runtime with them. Upstream what can be upstreamed. |
| | **Run** | Start a session from the app: runtime, environment from the recipe, OpenVR bridge, overlay. |
| | **Tune** | Calibration in the app: controller offsets, floor height, tracking mode. |
| | **Packaging** | AUR package, AppImage, CI. |
| | **Languages** | Translations, Portuguese first. |

## Where the VR1000 "ritual" goes

vinux started from the manual steps it took to get an HP VR1000 working. Each maps to a step above:

| Manual step | Step |
| --- | --- |
| udev rules that keep the headset's USB devices awake | Doctor checks it. Fix writes it. |
| `usbcore.autosuspend=-1` in the bootloader | Doctor checks it. Fix writes it. |
| `setcap cap_sys_nice` on `monado-service` after every update | Doctor checks it. Fix applies it. |
| Script that counts USB drops in the kernel log | Deeper diagnosis |
| Monado rebuilt with the WMR controller patch | Runtime patches |
| `WMR_SLAM=0`, Envision start order, overlay launcher | Run |
| Web tuner for controller offsets | Tune |
