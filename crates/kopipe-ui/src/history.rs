use super::*;
use kopipe_app::Work;

impl KopipeWindow {
    /// Does what the state asked for: background reads, and showing the cursor.
    pub(super) fn run_work(&mut self, cx: &mut Context<Self>) {
        for work in std::mem::take(&mut self.app.work) {
            match work {
                Work::Search(request) => cx.spawn(async move |this, cx| {
                    let (request, result) = cx
                        .background_executor()
                        .spawn(async move {
                            let result = request.run();
                            (request, result)
                        })
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        if let Err(err) = this.app.finish_search(&request, result) {
                            let prefix = this.l10n().pick(
                                "History search failed",
                                "履歴の検索に失敗しました",
                                "搜索历史记录失败",
                                "기록 검색에 실패했습니다",
                            );
                            this.show_toast(format!("{prefix}: {err}"), cx);
                        }
                        this.run_work(cx);
                        this.finish_pending_paste(window, cx);
                        cx.notify();
                    });
                }),
                Work::Trash(request) => cx.spawn(async move |this, cx| {
                    let (request, rows) = cx
                        .background_executor()
                        .spawn(async move {
                            let rows = kopipe_app::load_trash(&request);
                            (request, rows)
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.app.finish_trash(&request, rows);
                        this.run_work(cx);
                        cx.notify();
                    });
                }),
            }
            .detach();
        }
        if let Some(idx) = self.app.scroll.take() {
            self.scroll_list_to(idx);
        }
    }

    /// Shows what a key changed.
    pub(super) fn settle(&mut self, cx: &mut Context<Self>) {
        self.run_work(cx);
        cx.notify();
    }

    pub(super) fn refresh_history_search(&mut self, cx: &mut Context<Self>) {
        self.app.refresh_history_search();
        self.run_work(cx);
    }

    pub(super) fn update_details(&mut self, fresh: &HistoryItem, cx: &mut Context<Self>) {
        self.app.update_details(fresh);
        cx.notify();
    }

    pub(super) fn sync_virtual_list(&self, idx: usize, len: usize) {
        if self.virtual_list.item_count() != len {
            let est_row_h = (self.preview_font_size * 3.5).round().max(40.0);
            self.virtual_list.reset_with_uniform_height(len, px(est_row_h));
        }
        let idx = idx.min(len - 1);
        let visual = if self.app.layout_direction.is_reversed() {
            len - 1 - idx
        } else {
            idx
        };
        if visual + 1 == len {
            self.virtual_list.scroll_to_end();
        } else if self.virtual_list.bounds_for_item(visual).is_none() {
            // Unmeasured rows have no reliable height for scroll_to_reveal_item. A few rows
            // stay above, so it is still clear where in the list this one is.
            self.virtual_list.scroll_to(ListOffset {
                item_ix: visual.saturating_sub(3),
                offset_in_item: px(0.),
            });
        } else {
            self.virtual_list.scroll_to_reveal_item(visual);
        }
    }
}

