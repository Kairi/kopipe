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
                            this.show_toast(format!("History search failed: {err}"), cx);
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

    pub(super) fn history_changed(&mut self, cx: &mut Context<Self>) {
        self.app.history_changed();
        self.run_work(cx);
    }

    pub(super) fn update_details(&mut self, fresh: &HistoryItem, cx: &mut Context<Self>) {
        self.app.update_details(fresh);
        cx.notify();
    }

    pub(super) fn patch_history_item(&mut self, id: Ulid, patch: impl Fn(&mut HistoryItem), cx: &mut Context<Self>) {
        self.app.patch_history_item(id, patch);
        self.run_work(cx);
    }

    pub(super) fn sync_virtual_list(&self, idx: usize, len: usize) {
        if self.virtual_list.item_count() != len {
            self.virtual_list.reset_with_uniform_height(len, px(56.));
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
            // Unmeasured rows have no reliable height for scroll_to_reveal_item.
            self.virtual_list.scroll_to(ListOffset {
                item_ix: visual,
                offset_in_item: px(0.),
            });
        } else {
            self.virtual_list.scroll_to_reveal_item(visual);
        }
    }
}

