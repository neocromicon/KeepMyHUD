# KeepMyHUD for PengVIn

Native Linux port of neocromicon's KeepMyHUD 1.2.0. Version: **1.2.0-pengvin.4**. MIT licensed.

Keeps Cash, Bank Balance, Health, Stamina and Focus visible, with independent switches. Original parent suppression and hard-hide rules retain priority. The mod supplies positive results only to the exact original component Show predicates; it does not rewrite health, money, timers or save data.

## Installation

Requires x86-64 Linux, PengVIn native mod ABI **1.6 or newer**, and the supported title build **1794606036** (1.0.2.1). Other builds are refused without installing hooks. Tested on PengVIn 0.3.3 unstable, commit `8462b442ba750466cb333be8385fb7976b5e5703`.

Extract the binary archive's `keepmyhud` folder into your PengVIn mods folder and enable **KeepMyHUD** in the launcher. Packaged mods start disabled; do not overwrite the shared `.pengvin` folder during installation.

## Controls and settings

When gameplay first becomes available, PengVIn displays a Ready notification for four seconds. It appears once per session. The seven settings and two hotkeys use PengVIn's built-in Mods interface. The Windows Native Settings plugin and its XML files are not used.

| Action | Default |
| --- | --- |
| Open / close KeepMyHUD settings | Shift + Comma |
| Toggle persistence for this session | Shift + Period |
| Select a menu row | Up / Down, controller D-pad |
| Change a row | Enter / Space / Left / Right, controller A |
| Close menu | Escape / Backspace, controller B |

All five HUD switches default to on. **Persistence now** affects only the current session; **Enabled at startup** controls the next launch. Debug logging defaults to off.

The same persistent switches are available under the title's PengVIn Mods settings. Rebind the two actions in PengVIn's Mods hotkey settings; the host manages conflicts and controller bindings. No controller opening shortcut is assigned by default.

The custom menu acquires host input focus and blocks game keyboard, mouse and controller input while open. It refuses to open when another mod holds focus, loading/fading is active, the gameplay camera is inactive, or the original HUD parent gates suppress the display. It closes when gameplay or window focus is lost.

## Migrating from Windows

Copy the **effective** Windows `KeepMyHUD.ini` into `<mods>/.pengvin/data/keepmyhud/KeepMyHUD.ini` before the first launch. A Windows install can redirect its root INI to another folder: copy that destination INI. The native adapter deliberately does not follow `ConfigFolder` paths.

The INI supplies initial values and default hotkeys. After migration, PengVIn's persisted settings and hotkey overrides are authoritative. Unlike the Windows version, this adapter does **not** reload external INI edits every second or save native menu edits back to the INI. Use the native settings UI. This prevents two competing stores from overwriting each other.

Logs: `<mods>/.pengvin/logs/keepmyhud.log`. Debug counters describe cumulative observations, not frame coverage.

## Build and verification

Rust 1.100.1 is pinned in `rust-toolchain.toml`. The MIT-licensed PengVIn SDK is vendored; the crate has no network or system development-library dependencies.

```sh
cargo build --release --locked
cargo test --release --locked
cargo fmt --check
cargo clippy --release --locked -- -D warnings
nm -D --defined-only target/release/libkeepmyhud.so
ldd target/release/libkeepmyhud.so
```

The library exports only `pengvin_mod_entry`. This build requires at most GLIBC_2.34. Build and linkage are checked locally; broader distribution compatibility has not been tested.

The Linux suite retains the portable component/config/hotkey tests and adds migration and feature-epoch tests. The original Windows MinHook integration test remains Windows-only. A real Linux game run separately verified both shared detours, all selected HUD elements, menu editing, and runtime off/on. See `TESTING.md` for evidence and limitations.

## Source and port details

The Linux port is based on KeepMyHUD 1.2.0. The source archive includes the Windows INI as a test fixture.

The native adapter replaces DllMain/ViceHook/MinHook/user32 integration with PengVIn's lifecycle, shared detour chains, memory reader, input focus, settings/actions and overlay APIs. Title callbacks explicitly use the Win64 calling convention. The 32-byte signatures, seven code-region hashes, dispatch pointers and PE metadata remain checked. Hook relocation prefixes end on whole instructions (15 and 14 bytes), after full signature verification. Original executable bytes are read through the host's shared-hook-aware reader.

Original mod: [neocromicon/KeepMyHUD](https://github.com/neocromicon/KeepMyHUD). PengVIn SDK: [official Radicle Git endpoint](https://oak.radicle.garden/z2K8fticzSEZb5PF9YDFk2GHY3V3b.git). Both licences are included. No VISE, Wine, ViceHook DLL or MinHook dependency is required for this native mod.

Physical controller navigation, mission transitions and other distributions need wider testing.
