//! A disposable demo with the same sample data and clipboard stub as the UI tests.
use kopipe_app::{CategoryTab, testing::TempKopipeEnv};

fn main() -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    let demo = TempKopipeEnv::for_process("preview");
    #[cfg(target_os = "linux")]
    {
        // Keep the path shown in Settings stable for screenshots.
        std::env::set_current_dir(&demo.root)?;
        // SAFETY: The preview is still single-threaded before GPUI starts.
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", "config");
            // Resolve the display socket against the original runtime directory.
            if let (Some(dir), Some(display)) = (runtime, std::env::var_os("WAYLAND_DISPLAY"))
                && !display.is_empty()
            {
                std::env::set_var("WAYLAND_DISPLAY", std::path::Path::new(&dir).join(display));
            }
        }
    }
    demo.seed_sample_store();
    kopipe_ui::run_ui(None, CategoryTab::All)
}
