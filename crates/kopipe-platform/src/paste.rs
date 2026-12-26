use anyhow::Result;
use kopipe_core::{PasteBackend, PasteStrategy, WindowContext};
use std::thread;
use std::time::Duration;

/// An app reads the clipboard only after it has handled the paste key, and
/// nothing reports when it is done. Replacing the content sooner would paste
/// the next step twice.
const SETTLE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 300 });

/// Pastes what the clipboard holds now, then writes and pastes each of `rest`.
pub fn paste_in_order<T>(
    window: &impl PasteBackend,
    target: Option<&WindowContext>,
    strategy: PasteStrategy,
    rest: impl IntoIterator<Item = T>,
    write: impl Fn(T) -> Result<()>,
) -> Result<()> {
    window.paste_into(target, strategy)?;
    for next in rest {
        thread::sleep(SETTLE);
        write(next)?;
        window.paste_into(target, strategy)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Window<'a>(&'a Mutex<Vec<String>>);

    impl PasteBackend for Window<'_> {
        fn paste_into(&self, target: Option<&WindowContext>, _: PasteStrategy) -> Result<()> {
            anyhow::ensure!(target.is_none(), "the window is gone");
            self.0.lock().unwrap().push("paste".into());
            Ok(())
        }
    }

    #[test]
    fn each_step_is_written_and_pasted_before_the_next() {
        let log = Mutex::new(Vec::new());
        let write = |text: &str| {
            log.lock().unwrap().push(text.into());
            Ok(())
        };
        paste_in_order(&Window(&log), None, PasteStrategy::Auto, ["image", "text"], write).unwrap();
        assert_eq!(*log.lock().unwrap(), ["paste", "image", "paste", "text", "paste"]);
    }

    #[test]
    fn a_closed_window_stops_the_rest() {
        let log = Mutex::new(Vec::new());
        let gone = WindowContext { address: None, app_class: "editor".into(), title: String::new() };
        let write = |text: &str| {
            log.lock().unwrap().push(text.into());
            Ok(())
        };
        assert!(paste_in_order(&Window(&log), Some(&gone), PasteStrategy::Auto, ["image"], write).is_err());
        assert!(log.lock().unwrap().is_empty());
    }
}
