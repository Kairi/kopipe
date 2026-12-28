use super::L10n;

/// Shared short UI labels and action phrases reused across popup views,
/// reader, command palette, bundles, settings, and keyboard guides.
impl L10n {
    pub fn paste_label(self) -> &'static str {
        self.pick("Paste", "貼り付け", "粘贴", "붙여넣기")
    }

    pub fn searching(self) -> &'static str {
        self.pick("Searching…", "検索中…", "搜索中…", "검색 중…")
    }

    pub fn working(self) -> &'static str {
        self.pick("Working…", "処理中…", "处理中…", "처리 중…")
    }

    pub fn loading_label(self) -> &'static str {
        self.pick("Loading…", "読み込み中…", "加载中…", "불러오는 중…")
    }

    pub fn save_label(self) -> &'static str {
        self.pick("Save", "保存", "保存", "저장")
    }

    pub fn edit_label(self) -> &'static str {
        self.pick("Edit", "編集", "编辑", "편집")
    }

    pub fn hold_ctrl(self) -> &'static str {
        self.pick("Hold Ctrl", "Ctrl 長押し", "长按 Ctrl", "Ctrl 길게")
    }

    pub fn clear_search(self) -> &'static str {
        self.pick("Clear search", "検索をクリア", "清空搜索", "검색어 지우기")
    }

    pub fn restore_label(self) -> &'static str {
        self.pick("Restore", "復元", "恢复", "복원")
    }

    pub fn command_copied(self) -> &'static str {
        self.pick("Command copied", "コマンドをコピーしました", "已复制命令", "명령을 복사했습니다")
    }

    pub fn bin_empty(self) -> &'static str {
        self.pick("Bin is empty", "ゴミ箱は空です", "回收站为空", "휴지통이 비어 있습니다")
    }

    pub fn discard_label(self) -> &'static str {
        self.pick("Discard", "破棄", "放弃", "버리기")
    }

    pub fn discard_changes(self) -> &'static str {
        self.pick("Discard changes", "変更を破棄", "放弃更改", "변경 사항 버리기")
    }

    pub fn keep_editing(self) -> &'static str {
        self.pick("Keep editing", "編集を続ける", "继续编辑", "계속 편집")
    }

    pub fn select_result(self) -> &'static str {
        self.pick("Select a result", "検索結果を選択", "选择结果", "검색 결과 선택")
    }

    pub fn select_search_text(self) -> &'static str {
        self.pick("Select search text", "検索語を全選択", "全选搜索词", "검색어 전체 선택")
    }

    pub fn unsaved_badge(self) -> &'static str {
        self.pick("● Unsaved", "● 未保存", "● 未保存", "● 저장 안 됨")
    }
}
