use super::{BundleView, Catalog, Confirmation, ReviewCheck, Screen};
use crate::{icons, keybind_help::Help};
use gpui_kit::{App, Focusable, Window};

impl BundleView {
    pub(crate) fn keyboard_help(&self, window: &Window, cx: &App) -> Help {
        let t = self.t;
        if self.images.active() {
            return self.image_help();
        }
        if self.busy {
            return Help::new(icons::SYNC, t.pick("Working…", "処理中…", "处理中…", "처리 중…"), vec![]).note(t.pick(
                "Bundle shortcuts are paused.",
                "処理中はショートカットを使えません。",
                "上下文包快捷键暂不可用。",
                "번들 단축키를 잠시 사용할 수 없습니다.",
            ));
        }

        match self.screen {
            Screen::Library | Screen::Pick => self.result_help(),
            Screen::Edit => self.editor_help(window, cx),
            Screen::Review(_) | Screen::Shared(_) => self.review_help(),
            Screen::Confirm { action, .. } => {
                let confirm = match action {
                    Confirmation::Discard => t.pick("Discard changes", "変更を破棄", "放弃更改", "변경 사항 버리기"),
                    Confirmation::Delete => self.delete_label(),
                    Confirmation::Revoke => self.revoke_label(),
                };
                Help::new(
                    icons::SHIELD_OUTLINE,
                    t.pick("Confirm bundle action", "バンドル操作の確認", "确认上下文包操作", "번들 작업 확인"),
                    vec![("Esc", t.cancel_btn()), ("Ctrl+Shift+Enter", confirm)],
                )
            }
        }
    }

    fn result_help(&self) -> Help {
        let t = self.t;
        let library = matches!(self.screen, Screen::Library);
        let (icon, title) = if library {
            (icons::PACKAGE, t.saved_bundles())
        } else {
            (icons::PLUS, t.pick("Add from history", "履歴から追加", "从历史中添加", "기록에서 추가"))
        };
        let mut rows =
            vec![("Ctrl+A", t.pick("Select search text", "検索語を全選択", "全选搜索词", "검색어 전체 선택"))];
        if self.result_count() > 1 || self.result_count() == 1 && self.cursor.is_none() {
            rows.push(("↑ / ↓ · Ctrl+P / N", t.pick("Select a result", "検索結果を選択", "选择结果", "검색 결과 선택")));
        }
        let mut note = None;
        if self.searching() {
            note = Some(t.pick("Searching…", "検索中…", "搜索中…", "검색 중…"));
        } else if self.result_count() == 0 {
            note = Some(if !library && self.catalog_failed {
                t.pick("History unavailable", "履歴を取得できません", "无法读取历史", "기록을 읽을 수 없습니다")
            } else {
                t.empty_no_match()
            });
        } else if library {
            if let Some(bundle) = self.selected_bundle() {
                rows.push(("Enter", t.pick("Open bundle", "バンドルを開く", "打开上下文包", "번들 열기")));
                if bundle.share_id.is_some() {
                    rows.push(("Ctrl+R", self.revoke_label()));
                }
                rows.push(("Ctrl+Shift+D", self.delete_label()));
            }
        } else if self.matches_added {
            note = Some(t.pick(
                "All matches added. Try another search.",
                "すべて追加済みです。検索語を変えてください。",
                "匹配项已全部添加，请更改搜索词。",
                "모든 결과를 추가했습니다. 검색어를 바꿔 보세요.",
            ));
        } else if let Some(choice) =
            self.cursor.and_then(|i| self.matches.get(i)).and_then(|&i| self.catalog.as_ref()?.choices.get(i))
        {
            if Catalog::contains(&self.draft.entries, &choice.source) {
                rows.push((
                    "Shift+Enter",
                    t.pick(
                        "Skip to next new item",
                        "次の未追加の資料へ",
                        "跳到下一条未添加的资料",
                        "추가하지 않은 다음 자료로 이동",
                    ),
                ));
            } else {
                rows.push(("Enter", t.pick("Add and return", "追加して戻る", "添加并返回", "추가 후 돌아가기")));
                rows.push((
                    "Shift+Enter",
                    t.pick("Add and keep searching", "続けて追加", "添加并继续搜索", "추가 후 계속 검색"),
                ));
            }
        }
        rows.push(("Esc", if library { t.close() } else { self.back_to_editor() }));
        let help = Help::new(icon, title, rows);
        if let Some(text) = note { help.note(text) } else { help }
    }

    fn editor_help(&self, window: &Window, cx: &App) -> Help {
        let t = self.t;
        let count = self.draft.entries.len();
        let list = self.focus.is_focused(window);
        let mut rows = vec![
            (
                "Tab / Shift+Tab",
                t.pick(
                    "Cycle fields and items",
                    "入力欄と資料を移動",
                    "切换输入框和资料列表",
                    "입력란과 자료 목록 이동",
                ),
            ),
            ("Ctrl+Shift+I", t.pick("Add from history", "履歴から追加", "从历史中添加", "기록에서 추가")),
        ];
        if list {
            if count > 1 {
                rows.push(("↑ / ↓ · Ctrl+P / N", t.pick("Select an item", "資料を選択", "选择资料", "자료 선택")));
            }
            if count > 0 {
                rows.push((
                    "Del / Backspace",
                    t.pick("Remove from bundle", "資料から外す", "从包中移除", "번들에서 빼기"),
                ));
                rows.push((
                    "PgUp / PgDn / Space",
                    t.pick("Page through preview", "プレビューをスクロール", "预览翻页", "미리보기 스크롤"),
                ));
                rows.push((
                    "Home / End",
                    t.pick("Start / end of preview", "プレビューの先頭・末尾", "预览开头或末尾", "미리보기 처음 / 끝"),
                ));
            }
            rows.push(("Enter", t.pick("Focus task name", "作業名に移動", "移至任务名称", "작업 이름으로 이동")));
        } else if self.fields.tried.focus_handle(cx).is_focused(window)
            || self.fields.next.focus_handle(cx).is_focused(window)
        {
            rows.push(("Enter", t.pick("New line", "改行", "换行", "줄 바꿈")));
        }
        if count > 1 {
            rows.push((
                "Alt+↑ / ↓",
                t.pick("Move selected item", "資料を並べ替え", "移动所选资料", "선택한 자료 이동"),
            ));
        }
        let mut actions = Vec::new();
        if !self.preparing {
            actions.push(("Ctrl+S", t.pick("Save privately", "自分用に保存", "私密保存", "비공개 저장")));
            if count > 0 {
                actions.push((
                    "Ctrl+Enter",
                    t.pick("Review before sharing", "共有内容を確認", "预览共享内容", "공유 전 검토"),
                ));
            }
        }
        if self.draft.share_id.is_some() {
            if list {
                actions.push(("Ctrl+G", self.shared()));
            }
            actions.push(("Ctrl+R", self.revoke_label()));
        }
        if self.draft.revision != 0 {
            actions.push(("Ctrl+Shift+D", self.delete_label()));
        }
        let back = if self.dirty(cx) {
            t.pick("Ask before discarding", "破棄するか確認", "确认是否放弃更改", "변경 사항 삭제 여부 확인")
        } else if self.from_library {
            t.saved_bundles()
        } else {
            t.close()
        };
        actions.push(("Esc", back));
        let title = if self.draft.revision == 0 {
            t.cmd_agent_bundle()
        } else {
            t.pick("Edit bundle", "バンドルを編集", "编辑上下文包", "번들 편집")
        };
        if list {
            Help::new(icons::LIST_VIEW, t.pick("Bundle items", "バンドルの資料", "上下文包资料", "번들 자료"), rows)
                .section(icons::PENCIL, title, actions)
        } else {
            rows.extend(actions);
            Help::new(icons::PENCIL, title, rows)
        }
    }

    fn back_to_editor(&self) -> &'static str {
        self.t.pick("Back to editor", "編集に戻る", "返回编辑", "편집으로 돌아가기")
    }

    fn review_help(&self) -> Help {
        let t = self.t;
        let shared = matches!(self.screen, Screen::Shared(_));
        let title = if shared {
            self.shared()
        } else {
            t.pick("Review what you'll share", "共有する内容を確認", "确认共享内容", "공유할 내용 확인")
        };
        let mut rows = vec![("Esc", self.back_to_editor())];
        let mut note = None;
        if shared {
            let (command, mcp) = if cfg!(target_os = "macos") {
                ("Ctrl+C / ⌘C", "Ctrl+Shift+C / ⌘⇧C")
            } else {
                ("Ctrl+C", "Ctrl+Shift+C")
            };
            rows.push((command, t.pick("Copy CLI command", "CLI コマンドをコピー", "复制 CLI 命令", "CLI 명령 복사")));
            rows.push((mcp, t.pick("Copy MCP request", "MCP の依頼文をコピー", "复制 MCP 请求", "MCP 요청 복사")));
            if self.draft.share_id.is_some() {
                rows.push(("Ctrl+R", self.revoke_label()));
            }
            if self.draft.revision != 0 {
                rows.push(("Ctrl+Shift+D", self.delete_label()));
            }
        } else {
            match &self.review_check {
                Some(ReviewCheck::Ready(locations)) if locations.any() => {
                    note = Some(t.pick(
                        "Possible secrets. Review before sharing.",
                        "機密情報の疑いがあります。共有前に確認してください。",
                        "可能包含敏感信息，请在共享前检查。",
                        "민감한 정보가 있을 수 있습니다. 공유 전에 확인하세요.",
                    ));
                    rows.push((
                        "Ctrl+Alt+Enter",
                        t.pick("Share anyway", "警告を確認して共有", "仍然共享", "경고를 확인하고 공유"),
                    ));
                }
                Some(ReviewCheck::Ready(_)) => rows
                    .push(("Ctrl+Shift+Enter", t.pick("Save and share", "保存して共有", "保存并共享", "저장 후 공유"))),
                _ => {
                    note = Some(t.pick(
                        "Checking for secrets…",
                        "機密情報を確認中…",
                        "正在检查敏感信息…",
                        "민감한 정보 확인 중…",
                    ))
                }
            }
        }
        if self.images.has_images() {
            rows.push(("I", t.pick("Inspect images", "画像を拡大表示", "放大查看图片", "이미지 확대")));
        }
        rows.push(("↑ / ↓", t.pick("Scroll", "スクロール", "滚动", "스크롤")));
        rows.push(("PgUp / PgDn / Space", t.pick("Scroll by page", "ページ移動", "翻页", "페이지 이동")));
        rows.push(("Home / End", t.pick("Start / end", "先頭・末尾", "开头或末尾", "처음 / 끝")));
        let help = Help::new(icons::EYE, title, rows);
        if let Some(text) = note { help.note(text) } else { help }
    }

    fn image_help(&self) -> Help {
        let t = self.t;
        let mut rows = vec![
            ("← ↑ ↓ →", t.pick("Pan image", "画像を移動", "平移图片", "이미지 이동")),
            ("PgUp / PgDn", t.pick("Scroll by page", "ページ移動", "翻页", "페이지 이동")),
            ("Space", t.pick("Zoom 100% / 200%", "倍率 100% / 200%", "缩放 100% / 200%", "확대 100% / 200%")),
        ];
        if self.images.has_multiple() {
            rows.push((
                "Tab / Shift+Tab",
                t.pick("Next / previous image", "次の画像・前の画像", "下一张或上一张", "다음 / 이전 이미지"),
            ));
        }
        rows.push(("Esc", t.pick("Close image", "画像を閉じる", "关闭图片", "이미지 닫기")));
        Help::new(icons::IMAGE, t.pick("Bundle image", "バンドルの画像", "上下文包图片", "번들 이미지"), rows)
    }
}
