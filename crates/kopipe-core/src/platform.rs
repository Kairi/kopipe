use crate::model::{ClipboardPayload, ColorValue, PasteStrategy, WindowContext};
use anyhow::Result;

pub trait ClipboardBackend: Send + Sync {
    fn set_content(&self, payload: &ClipboardPayload) -> Result<()>;
}

pub trait WindowContextBackend: Send + Sync {
    fn active_window(&self) -> Result<Option<WindowContext>>;
}

pub trait PasteBackend: Send + Sync {
    fn paste_into(&self, target: Option<&WindowContext>, strategy: PasteStrategy) -> Result<()>;
}

pub trait ColorPickerBackend: Send + Sync {
    fn pick_color(&self) -> Result<Option<ColorValue>>;
}
