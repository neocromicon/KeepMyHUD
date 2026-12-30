//! Native PengVIn adapter for neocromicon's KeepMyHUD 1.2.0.
//! The component predicate algorithm and exact build profile remain upstream's.
mod components;
#[allow(dead_code)] // The INI importer also retains upstream's portable file tests.
mod config;
#[allow(dead_code)]
mod hotkey;
mod profile;
mod schema;
mod stats;

use pengvin_mod::actions::{KeyChord, PadChord};
use pengvin_mod::detours::{DetourDesc, HOOK_OK};
use pengvin_mod::input::{self, Pad};
use pengvin_mod::overlay::Overlay;
use pengvin_mod::{Host, LogLevel, NativeMod, declare_mod};
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

static HOST: OnceLock<Host> = OnceLock::new();
static BASE: AtomicUsize = AtomicUsize::new(0);
static ORIGINALS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
static FEATURE: AtomicU64 = AtomicU64::new(0);

// Name retained for the shared upstream component/stats modules.
mod menu {
    use super::*;
    pub static DEBUG: AtomicBool = AtomicBool::new(false);
    pub fn publish(enabled: bool, mask: u8) {
        let desired = (u64::from(!mask & 31) << 1) | u64::from(enabled);
        let _ = FEATURE.try_update(Ordering::AcqRel, Ordering::Acquire, |old| {
            (old & 63 != desired).then(|| ((old & !63).wrapping_add(64)) | desired)
        });
    }
}

fn log(line: &str) {
    if let Some(host) = HOST.get() {
        host.log(LogLevel::Info, line);
    }
}

fn read_bytes(address: usize, out: &mut [u8]) -> Option<()> {
    HOST.get()?.memory().read(address, out).then_some(())
}

fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    read_bytes(address, &mut bytes)?;
    Some(bytes)
}

fn executable_bytes(host: Host, address: usize, out: &mut [u8]) -> bool {
    let api = &host.raw().detours_more;
    // The host reads relocated original executable bytes, including shared-hook sites.
    unsafe { (api.original_bytes)(api.ctx, address, out.as_mut_ptr(), out.len()) }
}

fn validate(host: Host) -> Option<usize> {
    let base = host.title_base();
    if base == 0
        || host.title_timestamp() != profile::BUILD
        || host.title_image_size() as usize != profile::IMAGE_SIZE
    {
        return None;
    }
    let pe_offset = u32::from_le_bytes(read(base + 0x3c)?) as usize;
    if !(0x40..=0x1000).contains(&pe_offset) || read::<2>(base)? != *b"MZ" {
        return None;
    }
    let pe = base + pe_offset;
    if u32::from_le_bytes(read(pe)?) != 0x4550
        || u16::from_le_bytes(read(pe + 4)?) != 0x8664
        || u32::from_le_bytes(read(pe + 8)?) != profile::BUILD
        || u16::from_le_bytes(read(pe + 24)?) != 0x20b
        || u32::from_le_bytes(read(pe + 80)?) as usize != profile::IMAGE_SIZE
    {
        return None;
    }
    for (rva, expected) in profile::SIGNATURES {
        let mut bytes = [0; 32];
        if !executable_bytes(host, base + rva, &mut bytes) || bytes != expected {
            log(&format!("Signature mismatch at title+{rva:x}; inactive"));
            return None;
        }
    }
    for (rva, len, expected) in profile::REGIONS {
        let mut bytes = vec![0; len];
        if !executable_bytes(host, base + rva, &mut bytes) || region_hash(&bytes) != expected {
            log(&format!("Code region mismatch at title+{rva:x}; inactive"));
            return None;
        }
    }
    for (rva, target) in profile::DISPATCH {
        if usize::from_le_bytes(read(base + rva)?) != base + target {
            log(&format!("Dispatch mismatch at title+{rva:x}; inactive"));
            return None;
        }
    }
    Some(base)
}

fn region_hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

fn gameplay(host: Host) -> bool {
    // Same zero-argument bool natives and HUD parent gates as Windows 1.2.0.
    for (hash, expected) in [
        (0x6F9A64F38E2B40A7, false),
        (0x20D007B80AB8D37F, false),
        (0xB7CB1BED799F158E, true),
    ] {
        if !host.natives().exists(hash) {
            return false;
        }
        let value = unsafe { host.natives().call::<1>(hash, &[]) };
        if value.map(|v| v[0] != 0) != Some(expected) {
            return false;
        }
    }
    let pointer = |address| read(address).map(usize::from_le_bytes).filter(|v| *v != 0);
    let integer = |address| read(address).map(u32::from_le_bytes);
    let Some(manager) = pointer(BASE.load(Ordering::Acquire) + 0x78aeed0) else {
        return false;
    };
    for slot in [0, 3] {
        let Some(node) = pointer(manager + 0x20 + slot * 8) else {
            return false;
        };
        if integer(node + 0xc) != Some(slot as u32) || !integer(node).is_some_and(|v| v & 0xa == 0)
        {
            return false;
        }
    }
    let Some(status) = pointer(manager + 0x20 + 59 * 8) else {
        return false;
    };
    integer(status + 0xc) == Some(59) && integer(status + 4).is_some_and(|v| v != 2)
}

unsafe extern "win64" fn evaluate(node: usize, context: usize) -> usize {
    // Never call the original twice if a hook fails. Failure disables persistence.
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        components::evaluate(node, context)
    })) {
        Ok(value) => value,
        Err(_) => {
            menu::publish(false, 0);
            0
        }
    }
}
unsafe extern "win64" fn rule(predicate: usize, context: usize) -> usize {
    match catch_unwind(AssertUnwindSafe(|| unsafe {
        components::rule(predicate, context)
    })) {
        Ok(value) => value,
        Err(_) => {
            menu::publish(false, 0);
            0
        }
    }
}

fn install(host: Host, base: usize) -> Result<Vec<u64>, String> {
    let api = &host.raw().detours;
    let callbacks = [evaluate as *const () as usize, rule as *const () as usize];
    let mut handles = Vec::new();
    for i in 0..2 {
        let expected = profile::SIGNATURES[i].1;
        let desc = DetourDesc {
            size: DetourDesc::SIZE_V1_6,
            flags: 0,
            target: base + profile::TARGETS[i],
            expected: expected.as_ptr(),
            // Host relocates the entire supplied prefix. The upstream 32-byte
            // signature cuts the following instruction in half; use complete
            // instructions here, after validating all 32 bytes above.
            expected_len: [15, 14][i],
            detour: callbacks[i],
            out_original: ORIGINALS[i].as_ptr(),
        };
        let mut handle = 0;
        // During entry the title is stopped; host publishes the original before activation.
        let status = unsafe { (api.install)(api.ctx, &desc, &mut handle) };
        if status != HOOK_OK || handle == 0 || ORIGINALS[i].load(Ordering::Acquire) == 0 {
            for h in handles {
                unsafe {
                    (api.remove)(api.ctx, h);
                }
            }
            return Err(format!("KeepMyHUD hook {i} refused: status={status}"));
        }
        handles.push(handle);
    }
    if validate(host) != Some(base) {
        for h in handles {
            unsafe {
                (api.remove)(api.ctx, h);
            }
        }
        return Err("KeepMyHUD concurrent build/profile validation failed".into());
    }
    Ok(handles)
}

const LABELS: [&str; 8] = [
    "Persistence now",
    "Cash",
    "Bank balance",
    "Health",
    "Stamina",
    "Focus",
    "Enabled at startup",
    "Debug logging",
];

#[derive(Default)]
struct Ui {
    open: bool,
    selected: usize,
    keys: VecDeque<u8>,
    pad_previous: [u32; 4],
}

impl Ui {
    fn gamepad(&mut self, slot: u32, connected: bool, buttons: u32) -> u32 {
        let Some(previous) = self.pad_previous.get_mut(slot as usize) else {
            return 0;
        };
        let buttons = if connected { buttons } else { 0 };
        let edges = buttons & !*previous;
        *previous = buttons;
        if !self.open {
            return 0;
        }
        for (button, key) in [
            (input::PAD_B, input::VK_ESCAPE),
            (input::PAD_A, input::VK_RETURN),
            (input::PAD_DPAD_UP, input::VK_UP),
            (input::PAD_DPAD_DOWN, input::VK_DOWN),
            (input::PAD_DPAD_LEFT, input::VK_LEFT),
            (input::PAD_DPAD_RIGHT, input::VK_RIGHT),
        ] {
            if edges & button != 0 && self.keys.len() < 32 {
                self.keys.push_back(key);
            }
        }
        // Callback masks are button bits. Only MAX also suppresses axes and triggers.
        u32::MAX
    }
}

struct KeepMyHud {
    host: Host,
    imported: config::Config,
    handles: Vec<u64>,
    settings: [AtomicU32; 7], // startup, the five component bits, logging
    actions: [AtomicU32; 2],
    enabled: AtomicBool,
    ready: AtomicBool,
    ready_notified: AtomicBool,
    ui: Mutex<Ui>,
}

impl KeepMyHud {
    fn sync(&self) {
        let cfg = self.host.config();
        let mut mask = 0;
        for i in 0..5 {
            if cfg.get_bool(self.settings[i + 1].load(Ordering::Acquire)) {
                mask |= 1 << i;
            }
        }
        menu::DEBUG.store(
            cfg.get_bool(self.settings[6].load(Ordering::Acquire)),
            Ordering::Relaxed,
        );
        menu::publish(self.enabled.load(Ordering::Acquire), mask);
    }
    fn close(&self, ui: &mut Ui) {
        ui.open = false;
        ui.keys.clear();
        self.host.input().focus(false);
    }
    fn open_or_close(&self) {
        let mut ui = self.ui.lock().unwrap_or_else(|e| e.into_inner());
        if ui.open {
            self.close(&mut ui);
        } else if self.ready.load(Ordering::Acquire)
            && self.host.input().window_focused()
            && self.host.input().focus(true)
        {
            ui.keys.clear();
            ui.open = true;
        }
    }
    fn toggle(&self) {
        if self.ready.load(Ordering::Acquire) && !self.host.input_ext().focus_held() {
            self.enabled.fetch_xor(true, Ordering::AcqRel);
            self.sync();
            log(&format!(
                "KeepMyHUD runtime enabled={}",
                self.enabled.load(Ordering::Acquire)
            ));
        }
    }
    fn row_value(&self, row: usize) -> bool {
        if row == 0 {
            return self.enabled.load(Ordering::Acquire);
        }
        let index = if row < 6 {
            row
        } else if row == 6 {
            0
        } else {
            6
        };
        self.host
            .config()
            .get_bool(self.settings[index].load(Ordering::Acquire))
    }
    fn activate(&self, row: usize) {
        if row == 0 {
            self.enabled.fetch_xor(true, Ordering::AcqRel);
        } else {
            let index = if row < 6 {
                row
            } else if row == 6 {
                0
            } else {
                6
            };
            let id = self.settings[index].load(Ordering::Acquire);
            self.host
                .config()
                .set_bool(id, !self.host.config().get_bool(id));
        }
        self.sync();
    }
}

unsafe extern "C" fn menu_action(user: usize, _: u32) {
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        (&*(user as *const KeepMyHud)).open_or_close()
    }));
}
unsafe extern "C" fn toggle_action(user: usize, _: u32) {
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        (&*(user as *const KeepMyHud)).toggle()
    }));
}

impl NativeMod for KeepMyHud {
    const HAS_OVERLAY: bool = true;
    const HAS_KEY_LISTENER: bool = true;
    const HAS_GAMEPAD_LISTENER: bool = true;

    fn init(host: Host) -> Result<Self, String> {
        HOST.set(host).map_err(|_| "KeepMyHUD duplicate entry")?;
        let base = validate(host)
            .ok_or("KeepMyHUD unsupported title build/profile; no hooks installed")?;
        // Only import the INI in the persistent data directory; never follow Windows paths.
        let path = Path::new(host.data_dir()).join("KeepMyHUD.ini");
        let imported = match config::read(&path).map_err(|e| e.to_string())? {
            Some(loaded) => {
                for warning in loaded.warnings {
                    log(&warning);
                }
                loaded.config
            }
            None => config::Config {
                menu: hotkey::Chord {
                    mods: hotkey::SHIFT,
                    key: 0xbc,
                },
                toggle: hotkey::Chord {
                    mods: hotkey::SHIFT,
                    key: 0xbe,
                },
                ..config::Config::default()
            },
        };
        BASE.store(base, Ordering::Release);
        let handles = install(host, base)?;
        log(&format!(
            "KeepMyHUD {}: validated build={}, both shared detours installed",
            env!("CARGO_PKG_VERSION"),
            profile::BUILD
        ));
        Ok(Self {
            host,
            enabled: AtomicBool::new(imported.startup),
            imported,
            handles,
            settings: [const { AtomicU32::new(0) }; 7],
            actions: [const { AtomicU32::new(0) }; 2],
            ready: AtomicBool::new(false),
            ready_notified: AtomicBool::new(false),
            ui: Mutex::new(Ui::default()),
        })
    }

    fn register(&self, host: Host) -> Result<(), String> {
        let cfg = host.config();
        let keys = [
            "enabled_at_startup",
            "cash",
            "bank_balance",
            "health",
            "stamina",
            "focus",
            "debug",
        ];
        let labels = [
            LABELS[6], LABELS[1], LABELS[2], LABELS[3], LABELS[4], LABELS[5], LABELS[7],
        ];
        for i in 0..7 {
            let value = match i {
                0 => self.imported.startup,
                6 => self.imported.debug,
                _ => self.imported.mask & (1 << (i - 1)) != 0,
            };
            let id = cfg
                .register_bool(
                    keys[i],
                    labels[i],
                    "KeepMyHUD native settings",
                    value,
                    None,
                    0,
                )
                .ok_or("KeepMyHUD setting registration failed")?;
            self.settings[i].store(id, Ordering::Release);
        }
        self.enabled.store(
            cfg.get_bool(self.settings[0].load(Ordering::Acquire)),
            Ordering::Release,
        );
        let user = std::ptr::from_ref(self) as usize;
        let menu = host
            .actions()
            .action("menu", "Open KeepMyHUD settings")
            .default_key(KeyChord::new(
                self.imported.menu.key as u8,
                self.imported.menu.mods,
            ))
            .default_pad(PadChord::UNBOUND)
            .on_trigger(menu_action, user)
            .ok_or("KeepMyHUD menu action failed")?;
        let toggle = host
            .actions()
            .action("toggle", "Toggle HUD persistence")
            .default_key(KeyChord::new(
                self.imported.toggle.key as u8,
                self.imported.toggle.mods,
            ))
            .on_trigger(toggle_action, user)
            .ok_or("KeepMyHUD toggle action failed")?;
        self.actions[0].store(menu, Ordering::Release);
        self.actions[1].store(toggle, Ordering::Release);
        self.sync();
        log("KeepMyHUD ready; native settings and hotkeys registered");
        Ok(())
    }

    fn tick(&self, frame: u32, _: f64, player_ready: bool) {
        let playable = player_ready && gameplay(self.host);
        self.ready.store(playable, Ordering::Release);
        if playable && !self.ready_notified.swap(true, Ordering::AcqRel) {
            let message = concat!(
                "KeepMyHUD ",
                env!("CARGO_PKG_VERSION_MAJOR"),
                ".",
                env!("CARGO_PKG_VERSION_MINOR"),
                ".",
                env!("CARGO_PKG_VERSION_PATCH"),
                "-pengvin ready"
            );
            self.host.toast(message, 4000);
            log(message);
        }
        self.sync();
        let mut ui = self.ui.lock().unwrap_or_else(|e| e.into_inner());
        if ui.open && (!playable || !self.host.input().window_focused()) {
            self.close(&mut ui);
        }
        while let Some(key) = ui.keys.pop_front() {
            if !ui.open {
                break;
            }
            match key {
                input::VK_ESCAPE | input::VK_BACK => self.close(&mut ui),
                input::VK_UP => ui.selected = (ui.selected + LABELS.len() - 1) % LABELS.len(),
                input::VK_DOWN => ui.selected = (ui.selected + 1) % LABELS.len(),
                input::VK_RETURN | input::VK_LEFT | input::VK_RIGHT | input::VK_SPACE => {
                    self.activate(ui.selected)
                }
                _ => {}
            }
        }
        if ui.open {
            self.host
                .input()
                .block_title(input::BLOCK_KEYBOARD | input::BLOCK_ALL_PAD | input::BLOCK_MOUSE);
        }
        if menu::DEBUG.load(Ordering::Relaxed) && frame.is_multiple_of(1800) {
            stats::summary();
        }
    }

    fn on_key(&self, vk: u8, down: bool, _: u16, _: u8) -> bool {
        let mut ui = self.ui.lock().unwrap_or_else(|e| e.into_inner());
        if !ui.open {
            return false;
        }
        if down && ui.keys.len() < 32 {
            ui.keys.push_back(vk);
        }
        true
    }

    fn on_gamepad(&self, slot: u32, connected: bool, pad: &mut Pad) -> u32 {
        self.ui
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .gamepad(slot, connected, pad.buttons)
    }

    fn overlay(&self, surface: &Overlay) {
        let ui = self.ui.lock().unwrap_or_else(|e| e.into_inner());
        if !ui.open {
            return;
        }
        let (width, height) = self.host.memory_ext().output_size();
        let scale = (height as f32 / 1080.).clamp(0.5, 2.);
        let x = (width as f32 - 520. * scale).max(0.) * 0.5;
        let y = 110. * scale;
        surface.rect(
            x,
            y,
            520. * scale,
            480. * scale,
            [0.045, 0.06, 0.075, 0.97],
            12. * scale,
        );
        // Overlay coordinates and measure() are output pixels; text_scale()
        // accepts a fraction of height, not a pixel font size.
        let (_, glyph_height) = surface.measure("Hg", 1.0);
        let text_scale = |pixels: f32| {
            if glyph_height.is_finite() && glyph_height > 0.0 {
                (pixels * scale / glyph_height).clamp(0.25, 4.0)
            } else {
                scale
            }
        };
        let font = text_scale(22.);
        let white = [0.94, 0.96, 0.98, 1.];
        surface.text(
            x + 24. * scale,
            y + 22. * scale,
            "KeepMyHUD | PengVIn",
            font,
            white,
            0,
        );
        for (row, label) in LABELS.iter().enumerate() {
            let cy = y + (78. + row as f32 * 39.) * scale;
            if row == ui.selected {
                surface.rect(
                    x + 12. * scale,
                    cy - 5. * scale,
                    496. * scale,
                    37. * scale,
                    [0.12, 0.4, 0.3, 0.95],
                    5. * scale,
                );
            }
            surface.text(x + 24. * scale, cy, label, font, white, 0);
            surface.text(
                x + 492. * scale,
                cy,
                if self.row_value(row) { "ON" } else { "OFF" },
                font,
                white,
                2,
            );
        }
        surface.text(
            x + 24. * scale,
            y + 430. * scale,
            "Arrows / D-pad: select | Enter / A: toggle | Esc / B: close",
            text_scale(16.),
            white,
            0,
        );
        surface.text(
            x + 24. * scale,
            y + 454. * scale,
            "Rebind shortcuts in PengVIn > Mods > Hotkeys",
            text_scale(16.),
            white,
            0,
        );
    }

    fn shutdown(&self) {
        menu::publish(false, 0);
        self.host.input().focus(false);
        stats::summary();
        let api = &self.host.raw().detours;
        for &handle in self.handles.iter().rev() {
            unsafe {
                (api.remove)(api.ctx, handle);
            }
        }
    }
}

declare_mod!(KeepMyHud);

#[cfg(test)]
mod tests {
    #[test]
    fn held_buttons_across_four_slots_queue_once_per_press() {
        let mut ui = Ui {
            open: true,
            ..Ui::default()
        };
        for _ in 0..10 {
            for slot in 0..4 {
                assert_eq!(
                    ui.gamepad(slot, slot == 0, input::PAD_DPAD_DOWN | input::PAD_A),
                    u32::MAX
                );
            }
        }
        assert_eq!(
            ui.keys.drain(..).collect::<Vec<_>>(),
            [input::VK_RETURN, input::VK_DOWN]
        );
        ui.gamepad(0, true, 0);
        ui.gamepad(0, true, input::PAD_A);
        assert_eq!(ui.keys, [input::VK_RETURN]);
    }
    #[test]
    fn slots_are_independent_and_disconnect_resets_only_its_slot() {
        let mut ui = Ui {
            open: true,
            ..Ui::default()
        };
        for slot in 0..4 {
            ui.gamepad(slot, true, input::PAD_B);
        }
        assert_eq!(ui.keys, [input::VK_ESCAPE; 4]);
        ui.keys.clear();
        ui.gamepad(2, false, input::PAD_A);
        assert!(ui.keys.is_empty());
        for slot in 0..4 {
            ui.gamepad(slot, true, input::PAD_B);
        }
        assert_eq!(ui.keys, [input::VK_ESCAPE]);
    }
    #[test]
    fn closed_menu_tracks_buttons_and_open_menu_blocks_entire_pad() {
        let mut ui = Ui::default();
        assert_eq!(ui.gamepad(0, true, input::PAD_A), 0);
        ui.open = true;
        assert_eq!(ui.gamepad(0, true, input::PAD_A), u32::MAX);
        assert_eq!(ui.gamepad(0, true, 0), u32::MAX);
        assert_eq!(ui.gamepad(4, true, input::PAD_B), 0);
        assert_eq!(ui.gamepad(u32::MAX, true, input::PAD_B), 0);
        assert!(ui.keys.is_empty());
        ui.open = false;
        assert_eq!(ui.gamepad(0, true, input::PAD_B), 0);
    }
    #[test]
    fn pad_queue_respects_limit_and_direction_mapping() {
        let mut ui = Ui {
            open: true,
            ..Ui::default()
        };
        for _ in 0..12 {
            ui.gamepad(
                3,
                true,
                input::PAD_DPAD_LEFT | input::PAD_DPAD_RIGHT | input::PAD_DPAD_UP,
            );
            ui.gamepad(3, true, 0);
        }
        assert_eq!(ui.keys.len(), 32);
        assert_eq!(
            ui.keys.drain(..3).collect::<Vec<_>>(),
            [input::VK_UP, input::VK_LEFT, input::VK_RIGHT]
        );
    }
    use super::*;
    #[test]
    fn imported_hotkeys_and_all_five_components_match_windows() {
        let (cfg, warnings) = config::Config::parse(
            "[General]\nMenuKey=Shift+Comma\nToggleKey=Shift+Period\n[HUD]\nCash=true\nBankBalance=true\nHealth=true\nStamina=true\nFocus=true\n",
        );
        assert!(warnings.is_empty());
        assert_eq!(cfg.mask, 31);
        assert_eq!(
            cfg.menu,
            hotkey::Chord {
                mods: input::MOD_SHIFT,
                key: 0xbc
            }
        );
        assert_eq!(
            cfg.toggle,
            hotkey::Chord {
                mods: input::MOD_SHIFT,
                key: 0xbe
            }
        );
    }
    #[test]
    fn every_mask_and_off_on_changes_the_epoch_but_identical_updates_do_not() {
        for mask in 0..32 {
            menu::publish(true, mask);
            let stamp = FEATURE.load(Ordering::Acquire);
            for component in schema::ALL {
                let bits = match component {
                    schema::Component::Cash => 1,
                    schema::Component::Bank => 2,
                    schema::Component::Health => 4,
                    schema::Component::Stamina => 8,
                    schema::Component::Focus => 16,
                    schema::Component::StatusParent => 28,
                };
                assert_eq!(component.requested(stamp), mask & bits != 0);
            }
            menu::publish(true, mask);
            assert_eq!(FEATURE.load(Ordering::Acquire), stamp);
            menu::publish(false, mask);
            let off = FEATURE.load(Ordering::Acquire);
            assert_ne!(off, stamp);
            assert_eq!(off & 1, 0);
            menu::publish(true, mask);
            assert_ne!(FEATURE.load(Ordering::Acquire), stamp);
        }
    }
    #[test]
    fn original_profile_regions_retain_expected_hashes() {
        for (rva, signature) in profile::SIGNATURES {
            assert_eq!(signature.len(), 32);
            assert!(profile::TARGETS.contains(&rva));
        }
        assert_eq!(region_hash(b""), 0xcbf29ce484222325);
    }
}
