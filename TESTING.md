# Linux testing
PengVIn 0.3.3, x86-64 Linux, NVK, 1920×1080 fullscreen.

The Linux port passed 20 tests, formatting and Clippy. Gameplay checks across revisions covered HUD persistence, keyboard controls, individual component selection and coexistence with Cheat Menu and BetterMoneyTransfer. Build 1.2.0-pengvin.3 displayed “KeepMyHUD 1.2.0-pengvin ready” on entering gameplay. The host notification briefly overlaps the balance display.

Physical controllers, additional distributions and mission transitions still need wider testing.

Build 1.2.0-pengvin.4 adds four automated controller tests for per-slot button edges, disconnects, invalid slots, full input masking, direction mapping and queue bounds. No live controller test was performed for this build.
