use gpui_kit::component::input::{
    Backspace, Delete, DeleteToBeginningOfLine, DeleteToEndOfLine, DeleteToNextWordEnd,
    DeleteToPreviousWordStart, InputState, MoveDown, MoveEnd, MoveHome, MoveLeft, MoveRight,
    MoveToEnd, MoveToNextWord, MoveToPreviousWord, MoveToStart, MoveUp, Paste, Redo,
    SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStartOfLine, TextareaState, Undo,
};
use gpui_kit::*;

const EDITOR_CONTEXTS: [&str; 5] = [
    "KopipeEditor > Input",
    "KopipeSnippetForm > Input",
    "KopipeFormInput > Input",
    "KopipeImageText > Input",
    "BundleFields > Input",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = kopipe, no_json)]
pub(crate) enum EmacsKill {
    ToEndOfLine,
    ToBeginningOfLine,
    PreviousWord,
    NextWord,
}

impl EmacsKill {
    fn is_forward(self) -> bool {
        matches!(self, Self::ToEndOfLine | Self::NextWord)
    }

    fn dispatch(self, focus: &FocusHandle, window: &mut Window, cx: &mut App) {
        match self {
            Self::ToEndOfLine => focus.dispatch_action(&DeleteToEndOfLine, window, cx),
            Self::ToBeginningOfLine => focus.dispatch_action(&DeleteToBeginningOfLine, window, cx),
            Self::PreviousWord => focus.dispatch_action(&DeleteToPreviousWordStart, window, cx),
            Self::NextWord => focus.dispatch_action(&DeleteToNextWordEnd, window, cx),
        }
    }
}

actions!(kopipe, [EmacsYank, EmacsNoop]);

pub(crate) enum EditorField {
    Input(Entity<InputState>),
    Textarea(Entity<TextareaState>),
}

impl EditorField {
    fn entity_id(&self) -> EntityId {
        match self {
            Self::Input(entity) => entity.entity_id(),
            Self::Textarea(entity) => entity.entity_id(),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Input(entity) => entity.focus_handle(cx),
            Self::Textarea(entity) => entity.focus_handle(cx),
        }
    }

    fn value(&self, cx: &App) -> SharedString {
        match self {
            Self::Input(entity) => entity.read(cx).value(),
            Self::Textarea(entity) => entity.read(cx).value(),
        }
    }

    fn cursor(&self, cx: &App) -> usize {
        match self {
            Self::Input(entity) => entity.read(cx).cursor(),
            Self::Textarea(entity) => entity.read(cx).cursor(),
        }
    }

    fn has_selection(&self, cx: &App) -> bool {
        match self {
            Self::Input(entity) => !entity.read(cx).selected_range().is_empty(),
            Self::Textarea(entity) => !entity.read(cx).selected_range().is_empty(),
        }
    }

    fn replace(&self, text: String, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(entity) => entity.update(cx, |input, cx| input.replace(text, window, cx)),
            Self::Textarea(entity) => {
                entity.update(cx, |input, cx| input.replace(text, window, cx))
            }
        }
    }
}

#[derive(PartialEq, Eq)]
struct KillState {
    entity: EntityId,
    snapshot: SharedString,
    cursor: usize,
}

#[derive(Default)]
struct KillBuffer {
    text: String,
    last: Option<KillState>,
}

impl Global for KillBuffer {}

impl KillBuffer {
    fn record(&mut self, killed: &str, forward: bool, can_chain: bool, before: &KillState, after: KillState) {
        if can_chain && self.last.as_ref() == Some(before) {
            if forward {
                self.text.push_str(killed);
            } else {
                self.text.insert_str(0, killed);
            }
        } else {
            self.text.clear();
            self.text.push_str(killed);
        }
        self.last = Some(after);
    }

    fn break_chain(&mut self) {
        self.last = None;
    }

    fn clear(&mut self) {
        self.text.clear();
        self.last = None;
    }
}

pub(crate) fn bind_keys(cx: &mut App) {
    for context in EDITOR_CONTEXTS {
        let ctx = Some(context);
        cx.bind_keys([
            // Cursor movement and selection extension
            KeyBinding::new("ctrl-f", MoveRight, ctx),
            KeyBinding::new("ctrl-b", MoveLeft, ctx),
            KeyBinding::new("ctrl-n", MoveDown, ctx),
            KeyBinding::new("ctrl-p", MoveUp, ctx),
            KeyBinding::new("ctrl-a", MoveHome, ctx),
            KeyBinding::new("ctrl-e", MoveEnd, ctx),
            KeyBinding::new("alt-f", MoveToNextWord, ctx),
            KeyBinding::new("alt-b", MoveToPreviousWord, ctx),
            KeyBinding::new("alt-shift-,", MoveToStart, ctx),
            KeyBinding::new("alt-shift-.", MoveToEnd, ctx),
            KeyBinding::new("alt-<", MoveToStart, ctx),
            KeyBinding::new("alt->", MoveToEnd, ctx),
            KeyBinding::new("ctrl-shift-a", SelectToStartOfLine, ctx),
            KeyBinding::new("alt-shift-b", SelectToPreviousWordStart, ctx),
            KeyBinding::new("alt-shift-f", SelectToNextWordEnd, ctx),
            // Deletion and kill/yank
            KeyBinding::new("ctrl-d", Delete, ctx),
            KeyBinding::new("ctrl-h", Backspace, ctx),
            KeyBinding::new("ctrl-k", EmacsKill::ToEndOfLine, ctx),
            KeyBinding::new("ctrl-u", EmacsKill::ToBeginningOfLine, ctx),
            KeyBinding::new("ctrl-w", EmacsKill::PreviousWord, ctx),
            KeyBinding::new("alt-backspace", EmacsKill::PreviousWord, ctx),
            KeyBinding::new("alt-d", EmacsKill::NextWord, ctx),
            KeyBinding::new("ctrl-y", EmacsYank, ctx),
            // Undo / Redo (Ctrl+Shift+Z replaces Ctrl+Y Redo on Linux/Windows)
            KeyBinding::new("ctrl-/", Undo, ctx),
            KeyBinding::new("ctrl-_", Undo, ctx),
            KeyBinding::new("ctrl-shift-_", Undo, ctx),
            KeyBinding::new("ctrl-shift--", Undo, ctx),
            KeyBinding::new("ctrl-shift-z", Redo, ctx),
            // Suppress browse/chord keys inside text editing fields
            KeyBinding::new("ctrl-space", EmacsNoop, ctx),
            KeyBinding::new("ctrl-g", EmacsNoop, ctx),
        ]);
    }
}

pub(crate) fn kill(
    field: EditorField,
    kind: EmacsKill,
    secret: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let entity = field.entity_id();
    let focus = field.focus_handle(cx);
    let before_state = KillState {
        entity,
        snapshot: field.value(cx),
        cursor: field.cursor(cx),
    };
    let can_chain = !field.has_selection(cx);

    kind.dispatch(&focus, window, cx);

    let after_state = KillState {
        entity,
        snapshot: field.value(cx),
        cursor: field.cursor(cx),
    };
    let buf = cx.default_global::<KillBuffer>();
    if secret {
        buf.break_chain();
        return;
    }
    if let Some(killed) =
        extract_deleted_slice(&before_state.snapshot, &after_state.snapshot, after_state.cursor)
    {
        buf.record(killed, kind.is_forward(), can_chain, &before_state, after_state);
    }
}

pub(crate) fn yank(field: EditorField, window: &mut Window, cx: &mut App) {
    let killed = {
        let buf = cx.default_global::<KillBuffer>();
        buf.break_chain();
        (!buf.text.is_empty()).then(|| buf.text.clone())
    };
    if let Some(text) = killed {
        field.replace(text, window, cx);
    } else {
        let focus = field.focus_handle(cx);
        focus.dispatch_action(&Paste, window, cx);
    }
}

pub(crate) fn clear_kill_buffer(cx: &mut App) {
    if cx.has_global::<KillBuffer>() {
        cx.global_mut::<KillBuffer>().clear();
    }
}

fn extract_deleted_slice<'a>(before: &'a str, after: &str, after_cursor: usize) -> Option<&'a str> {
    let deleted_len = before.len().checked_sub(after.len())?;
    if deleted_len == 0 {
        return None;
    }
    let end = after_cursor.checked_add(deleted_len)?;
    if end <= before.len()
        && before.is_char_boundary(after_cursor)
        && before.is_char_boundary(end)
        && after.is_char_boundary(after_cursor)
        && before[..after_cursor] == after[..after_cursor]
        && before[end..] == after[after_cursor..]
    {
        return Some(&before[after_cursor..end]);
    }
    None
}
