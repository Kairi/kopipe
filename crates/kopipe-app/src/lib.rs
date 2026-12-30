//! What the popup needs besides drawing. Nothing here may depend on a UI library.

pub mod backend;
mod drafts;
mod folders;
pub mod i18n;
mod list;
pub mod onboarding;
mod search;
mod selection;
mod state;
mod tabs;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
#[cfg(test)]
mod tests;
mod text;
mod trash;

pub use drafts::{Destination, Draft, DraftKind, Missing, SavedRow};
pub use folders::FolderFilter;
pub use list::{ListRows, PromptRoleFilter, TimelineEntry, TimelineSource, filter_history_indices, is_saved};
pub use onboarding::{OnboardingState, OnboardingStep, PracticeClip, practice_clips};
pub use search::{HistorySearch, STATIC_ROWS, SearchRequest, search};
pub use selection::{Enter, OnMatch, Paste, PendingPaste, Picked, Row, SelectionProblem};
pub use state::{AppState, Work};
pub use tabs::{CategoryTab, SearchScope};
pub use text::{
    HitOffsets, address_under_title, compact_preview, compact_url, display_text, excerpt,
    is_structured_filter_token, remote_hostname, row_metadata, row_title, search_hits, source_name,
};
pub use trash::{Load, Undo, load_trash};

use kopipe_core::{
    BuiltinContext, ContentKind, FolderEdit, HistoryItem, KopipeConfig, KopipeMatcher, MultiJoinMode, PasteStrategy,
    SecretSummary, Snippet, SnippetBundle, SnippetFolder, WindowContext, snippet_match_rank,
};
use kopipe_platform::{RecentFile, ShellHistoryEntry, shorten_display_dir};
use kopipe_store::now_ms;
use list::{filter_snippets, merge_initial_rows};
use std::collections::HashMap;
use ulid::Ulid;
