//! Interactive first-run onboarding and tutorial state machine.
//!
//! Uses an isolated in-memory practice deck so the tutorial never writes to
//! the user's SQLite history database or touches the live OS clipboard.

use kopipe_core::{ContentKind, KopipeMatcher, UiLanguage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingStep {
    /// Language, theme, daemon recording status, launch shortcut, and Enter behavior.
    Setup,
    /// Hands-on fuzzy / CJK Romaji search over practice clips.
    Search,
    /// Hands-on multi-select (`Ctrl+X` / `Shift+Down`) and paste in order into a mock draft.
    MultiPaste,
    /// Try Simple <-> Detailed view toggle and keyboard guide, then start using kopipe.
    Explore,
}

impl OnboardingStep {
    pub const ALL: [Self; 4] = [Self::Setup, Self::Search, Self::MultiPaste, Self::Explore];

    pub fn index(self) -> usize {
        match self {
            Self::Setup => 0,
            Self::Search => 1,
            Self::MultiPaste => 2,
            Self::Explore => 3,
        }
    }

    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub fn prev(self) -> Option<Self> {
        self.index().checked_sub(1).map(|i| Self::ALL[i])
    }
}

/// One disposable practice item shown only inside the onboarding tutorial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PracticeClip {
    pub id: usize,
    pub body: &'static str,
    pub source_app: &'static str,
    pub kind: ContentKind,
    /// Highlighted as a suggested pick during the multi-paste step.
    pub suggested_pick: bool,
}

/// Returns the 4-item localized practice deck for `lang`.
pub fn practice_clips(lang: UiLanguage) -> [PracticeClip; 4] {
    match lang {
        UiLanguage::Ja => [
            PracticeClip {
                id: 0,
                body: "会議の日時: 金曜 14:00 (デザインレビュー)",
                source_app: "Calendar",
                kind: ContentKind::Text,
                suggested_pick: true,
            },
            PracticeClip {
                id: 1,
                body: "https://meet.example.com/design-review",
                source_app: "Browser",
                kind: ContentKind::Url,
                suggested_pick: true,
            },
            PracticeClip {
                id: 2,
                body: "検索テストのエラー: shipping_fee missing in checkout.rs:42",
                source_app: "Terminal",
                kind: ContentKind::Code,
                suggested_pick: false,
            },
            PracticeClip {
                id: 3,
                body: "議事録メモ: 次回は来週月曜の午前に確認",
                source_app: "Notes",
                kind: ContentKind::Text,
                suggested_pick: false,
            },
        ],
        UiLanguage::Zh => [
            PracticeClip {
                id: 0,
                body: "设计评审会议 · 周五 14:00",
                source_app: "Calendar",
                kind: ContentKind::Text,
                suggested_pick: true,
            },
            PracticeClip {
                id: 1,
                body: "https://meet.example.com/design-review",
                source_app: "Browser",
                kind: ContentKind::Url,
                suggested_pick: true,
            },
            PracticeClip {
                id: 2,
                body: "搜索测试报错: shipping_fee missing in checkout.rs:42",
                source_app: "Terminal",
                kind: ContentKind::Code,
                suggested_pick: false,
            },
            PracticeClip {
                id: 3,
                body: "会议纪要: 下周一上午继续确认",
                source_app: "Notes",
                kind: ContentKind::Text,
                suggested_pick: false,
            },
        ],
        UiLanguage::Ko => [
            PracticeClip {
                id: 0,
                body: "디자인 회의 · 금요일 14:00",
                source_app: "Calendar",
                kind: ContentKind::Text,
                suggested_pick: true,
            },
            PracticeClip {
                id: 1,
                body: "https://meet.example.com/design-review",
                source_app: "Browser",
                kind: ContentKind::Url,
                suggested_pick: true,
            },
            PracticeClip {
                id: 2,
                body: "검색 테스트 오류: shipping_fee missing in checkout.rs:42",
                source_app: "Terminal",
                kind: ContentKind::Code,
                suggested_pick: false,
            },
            PracticeClip {
                id: 3,
                body: "회의 메모: 다음 주 월요일 오전 재확인",
                source_app: "Notes",
                kind: ContentKind::Text,
                suggested_pick: false,
            },
        ],
        UiLanguage::En => [
            PracticeClip {
                id: 0,
                body: "Design review · Friday 2:00 pm",
                source_app: "Calendar",
                kind: ContentKind::Text,
                suggested_pick: true,
            },
            PracticeClip {
                id: 1,
                body: "https://meet.example.com/design-review",
                source_app: "Browser",
                kind: ContentKind::Url,
                suggested_pick: true,
            },
            PracticeClip {
                id: 2,
                body: "Test failure: shipping_fee missing in checkout.rs:42",
                source_app: "Terminal",
                kind: ContentKind::Code,
                suggested_pick: false,
            },
            PracticeClip {
                id: 3,
                body: "Meeting notes: confirm rollout schedule on Monday",
                source_app: "Notes",
                kind: ContentKind::Text,
                suggested_pick: false,
            },
        ],
    }
}

/// Pure, GPUI-independent state machine for the interactive onboarding walkthrough.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardingState {
    pub step: OnboardingStep,
    /// Focused control row in Step 1 (`Setup`): 0=Language, 1=Theme, 2=Shortcut, 3=Recording, 4=Enter action.
    pub setup_focus_row: usize,
    pub search_query: String,
    pub search_completed: bool,
    pub cursor_idx: usize,
    pub picked_ids: Vec<usize>,
    pub pasted_output: Option<String>,
    pub multi_paste_completed: bool,
    pub details_preview_open: bool,
    pub tried_details_preview: bool,
    pub tried_key_guide: bool,
}

impl Default for OnboardingState {
    fn default() -> Self {
        Self::new()
    }
}

impl OnboardingState {
    pub const SETUP_ROWS: usize = 5;

    pub fn new() -> Self {
        Self {
            step: OnboardingStep::Setup,
            setup_focus_row: 0,
            search_query: String::new(),
            search_completed: false,
            cursor_idx: 0,
            picked_ids: Vec::new(),
            pasted_output: None,
            multi_paste_completed: false,
            details_preview_open: false,
            tried_details_preview: false,
            tried_key_guide: false,
        }
    }

    pub fn step_setup_focus(&mut self, delta: isize) {
        let len = Self::SETUP_ROWS;
        self.setup_focus_row = if delta >= 0 {
            (self.setup_focus_row + delta as usize) % len
        } else {
            let step = (-delta) as usize % len;
            (self.setup_focus_row + len - step) % len
        };
    }

    pub fn filtered_practice_indices(&self, lang: UiLanguage, romaji: bool) -> Vec<usize> {
        let clips = practice_clips(lang);
        let q = self.search_query.trim();
        if q.is_empty() {
            return (0..clips.len()).collect();
        }
        let matcher = KopipeMatcher::with_romaji(q, romaji);
        clips
            .iter()
            .enumerate()
            .filter_map(|(idx, clip)| {
                (matcher.matches_text(clip.body) || matcher.matches_text(clip.source_app))
                    .then_some(idx)
            })
            .collect()
    }

    pub fn set_search_query(&mut self, query: String, lang: UiLanguage, romaji: bool) {
        self.search_query = query;
        let clips_len = practice_clips(lang).len();
        let hits = self.filtered_practice_indices(lang, romaji);
        if !self.search_query.trim().is_empty() && !hits.is_empty() && hits.len() < clips_len {
            self.search_completed = true;
        }
        self.cursor_idx = 0;
    }

    pub fn move_cursor(&mut self, delta: isize, lang: UiLanguage, romaji: bool) {
        let len = match self.step {
            OnboardingStep::Search => self.filtered_practice_indices(lang, romaji).len(),
            OnboardingStep::MultiPaste => practice_clips(lang).len(),
            _ => return,
        };
        if len == 0 {
            self.cursor_idx = 0;
            return;
        }
        if delta >= 0 {
            self.cursor_idx = (self.cursor_idx + delta as usize) % len;
        } else {
            let step = (-delta) as usize % len;
            self.cursor_idx = (self.cursor_idx + len - step) % len;
        }
    }

    pub fn toggle_pick_id(&mut self, id: usize) {
        if let Some(pos) = self.picked_ids.iter().position(|&existing| existing == id) {
            self.picked_ids.remove(pos);
        } else {
            self.picked_ids.push(id);
        }
    }

    /// Toggles the current cursor row in Step 3 (`MultiPaste`) and advances cursor, matching `Ctrl+X`.
    pub fn toggle_pick_current(&mut self, lang: UiLanguage) {
        let clips = practice_clips(lang);
        if clips.is_empty() {
            return;
        }
        let idx = self.cursor_idx.min(clips.len() - 1);
        let id = clips[idx].id;
        self.toggle_pick_id(id);
        if idx + 1 < clips.len() {
            self.cursor_idx = idx + 1;
        }
    }

    /// Extends selection with `Shift+Down` / `Shift+Up` in Step 3 (`MultiPaste`).
    pub fn extend_pick(&mut self, down: bool, lang: UiLanguage) {
        let clips = practice_clips(lang);
        if clips.is_empty() {
            return;
        }
        let cur = self.cursor_idx.min(clips.len() - 1);
        if !self.picked_ids.contains(&clips[cur].id) {
            self.picked_ids.push(clips[cur].id);
        }
        let next = if down {
            (cur + 1).min(clips.len() - 1)
        } else {
            cur.saturating_sub(1)
        };
        self.cursor_idx = next;
        if !self.picked_ids.contains(&clips[next].id) {
            self.picked_ids.push(clips[next].id);
        }
    }

    /// Pastes the selected practice rows (or current row) into the in-window mock draft.
    /// Returns `true` when at least 2 items were pasted in numbered order, completing Step 3.
    pub fn paste_picked_to_mock(&mut self, lang: UiLanguage) -> bool {
        let clips = practice_clips(lang);
        let ids: Vec<usize> = if self.picked_ids.is_empty() {
            vec![clips[self.cursor_idx.min(clips.len() - 1)].id]
        } else {
            self.picked_ids.clone()
        };
        let lines: Vec<&str> = ids
            .iter()
            .filter_map(|&id| clips.iter().find(|c| c.id == id).map(|c| c.body))
            .collect();
        if lines.is_empty() {
            return false;
        }
        self.pasted_output = Some(lines.join("\n"));
        if lines.len() >= 2 {
            self.multi_paste_completed = true;
            true
        } else {
            false
        }
    }

    pub fn toggle_details_preview(&mut self) {
        self.details_preview_open = !self.details_preview_open;
        self.tried_details_preview = true;
    }

    pub fn mark_key_guide_opened(&mut self) {
        self.tried_key_guide = true;
    }

    pub fn step_completed(&self, step: OnboardingStep) -> bool {
        match step {
            OnboardingStep::Setup => true,
            OnboardingStep::Search => self.search_completed,
            OnboardingStep::MultiPaste => self.multi_paste_completed,
            OnboardingStep::Explore => self.tried_details_preview || self.tried_key_guide,
        }
    }

    pub fn next_step(&mut self) -> bool {
        if let Some(next) = self.step.next() {
            self.go_to_step(next);
            true
        } else {
            false
        }
    }

    pub fn prev_step(&mut self) -> bool {
        if let Some(prev) = self.step.prev() {
            self.go_to_step(prev);
            true
        } else {
            false
        }
    }

    pub fn go_to_step(&mut self, step: OnboardingStep) {
        self.step = step;
        self.cursor_idx = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn localized_practice_decks_support_romaji_pinyin_hangul_and_english_search() {
        for (lang, query, expected_idx) in [
            (UiLanguage::Ja, "kaigi", 0),
            (UiLanguage::Ja, "kensaku", 2),
            (UiLanguage::Zh, "huiyi", 0),
            (UiLanguage::Zh, "sousuo", 2),
            (UiLanguage::Ko, "검ㅅ", 2),
            (UiLanguage::Ko, "rjator", 2),
            (UiLanguage::En, "fri", 0),
            (UiLanguage::En, "shipping", 2),
        ] {
            let mut state = OnboardingState::new();
            state.go_to_step(OnboardingStep::Search);
            state.set_search_query(query.to_owned(), lang, true);
            let hits = state.filtered_practice_indices(lang, true);
            assert!(
                hits.contains(&expected_idx),
                "lang={lang:?} query={query:?} hits={hits:?}"
            );
            assert!(
                state.search_completed,
                "expected search completion for lang={lang:?} query={query:?}"
            );
        }
    }

    #[test]
    fn multi_paste_preserves_numbered_selection_order_without_touching_store() {
        let mut state = OnboardingState::new();
        state.go_to_step(OnboardingStep::MultiPaste);
        // Pick row 1 first, then row 0 -> pasted output must preserve [1, 0] order!
        state.move_cursor(1, UiLanguage::En, true);
        state.toggle_pick_current(UiLanguage::En);
        assert_eq!(state.picked_ids, vec![1]);
        // Single item paste shows output but requires >= 2 items to complete multi-paste.
        assert!(!state.paste_picked_to_mock(UiLanguage::En));
        assert!(!state.multi_paste_completed);

        state.toggle_pick_id(0);
        assert_eq!(state.picked_ids, vec![1, 0]);
        assert!(state.paste_picked_to_mock(UiLanguage::En));
        assert!(state.multi_paste_completed);
        assert_eq!(
            state.pasted_output.as_deref(),
            Some("https://meet.example.com/design-review\nDesign review · Friday 2:00 pm")
        );
    }

    #[test]
    fn extend_pick_and_explore_steps_transition_cleanly() {
        let mut state = OnboardingState::new();
        assert_eq!(state.step, OnboardingStep::Setup);
        assert!(!state.prev_step());
        assert!(state.next_step());
        assert_eq!(state.step, OnboardingStep::Search);
        assert!(state.next_step());
        assert_eq!(state.step, OnboardingStep::MultiPaste);

        state.extend_pick(true, UiLanguage::Ja);
        assert_eq!(state.picked_ids, vec![0, 1]);
        assert!(state.paste_picked_to_mock(UiLanguage::Ja));
        assert!(state.step_completed(OnboardingStep::MultiPaste));

        assert!(state.next_step());
        assert_eq!(state.step, OnboardingStep::Explore);
        assert!(!state.step_completed(OnboardingStep::Explore));
        state.toggle_details_preview();
        assert!(state.details_preview_open);
        assert!(state.step_completed(OnboardingStep::Explore));
        state.mark_key_guide_opened();
        assert!(state.tried_key_guide);
        assert!(!state.next_step());
    }
}
