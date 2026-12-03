//! Sending a response to another session or target, or saving it to an Obsidian note.
use super::*;
use crate::obsidian::{CHOOSE_NOTE, DAILY_NOTE, NotePickerEvent, SaveMenu, VaultNotePicker};

const NO_VAULT: &str = "No Obsidian vault is ready.";

/// Save to Obsidian, open at one reply: the reply to save and where its menu shows.
pub(super) struct ObsidianSave {
    turn: usize,
    text: String,
    anchor: AnchorSlot,
    pub(super) surface: SaveMenu,
    _events: Subscription,
}

impl Conversation {
    pub(crate) fn install_transfer(
        &mut self,
        settings: Settings,
        prompt: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.editing_last_turn.pending() {
            self.defer_edit_transfer(settings, prompt, cx);
            return;
        }
        if self.needs_history_restore() || self.is_stopping() {
            self.defer_history_action(
                move |this, cx| {
                    // Bot callers may configure their live context immediately
                    // after installing a transfer. Keep that context at replay.
                    let bot = this.settings.bot.take();
                    let environment = std::mem::take(&mut this.settings.environment);
                    let mut settings = settings;
                    if settings.bot.is_none() {
                        settings.bot = bot;
                    }
                    settings.environment.extend(environment);
                    match prompt {
                        Some(prompt) if this.preserve_new_composer(cx) => {
                            this.install_transfer(settings, None, cx);
                            this.enqueue_restored_prompt(prompt, cx);
                        }
                        prompt => this.install_transfer(settings, prompt, cx),
                    }
                },
                cx,
            );
            return;
        }
        self.model = settings.model.clone();
        self.replace_settings(settings, cx);
        self.attach_account(cx);
        self.loaded = true;
        self.status = "Ready".into();
        self.refresh_catalog(cx);
        self.refresh_git(cx);
        if let Some(prompt) = prompt {
            self.input.update(cx, |i, cx| i.set_text(prompt, cx));
            self.send(cx);
        } else {
            cx.notify();
        }
    }
    pub(super) fn close_response_menu(&mut self, cx: &mut Context<Self>) {
        self.response_menu = None;
        self.response_request = None;
        self.transcript.update(cx, |view, cx| {
            view.target_action = None;
            cx.notify();
        });
        cx.notify();
    }
    pub(super) fn response_request(
        &mut self,
        request: &ResponseRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Saving elsewhere leaves the session as it is, so a read-only history allows it.
        if self.user_read_only()
            && !matches!(
                request,
                ResponseRequest::SaveNote { .. } | ResponseRequest::SaveObsidian { .. }
            )
        {
            return;
        }
        if self.history_partial && !matches!(request, ResponseRequest::QuoteSelection { .. }) {
            self.status = "Loading complete history; please retry the action".into();
            self.load_complete(cx);
            return;
        }
        match request {
            ResponseRequest::QuoteSelection { text } => self.bot_quote(text, window, cx),
            ResponseRequest::EditLastTurn { turn } => self.begin_edit_last_turn(*turn, window, cx),
            ResponseRequest::Draft { send } => self.draft_action(*send, cx),
            ResponseRequest::EditDraft {
                id,
                edit_id,
                text,
                finish,
                cancel,
            } => self.edit_saved_draft(id, edit_id, text, *finish, *cancel, cx),
            ResponseRequest::SaveNote {
                turn,
                text,
                selection,
            } => {
                let turn = *turn;
                let note = foundry_core::response::Note {
                    id: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos() as u64,
                    title: {
                        let title = self.display_title();
                        if *selection || title.trim().is_empty() || title == "New session" {
                            foundry_core::notes::title(text)
                        } else {
                            title
                        }
                    },
                    body: text.clone(),
                    tags: Vec::new(),
                    source_session: self.summary.id,
                    source_cwd: self.summary.cwd.clone(),
                };
                let store = self.store.clone();
                let work = cx
                    .background_executor()
                    .spawn(async move { locked(&store)?.save_note(&note) });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |this, cx| {
                        this.transcript
                            .update(cx, |view, cx| view.note_result(turn, result, cx))
                    });
                })
                .detach();
            }
            ResponseRequest::SaveObsidian { turn, text, anchor } => {
                self.open_obsidian_save(*turn, text.clone(), anchor.clone(), window, cx)
            }
            ResponseRequest::Target { turn, kind, anchor } => {
                if self
                    .response_request
                    .is_some_and(|(at, k, _)| at == *turn && k == *kind)
                {
                    self.close_response_menu(cx);
                    return;
                }
                let turn = *turn;
                let kind = *kind;
                let token = Instant::now();
                let anchor = anchor.clone();
                self.menu = None;
                self.git_picker = None;
                self.obsidian_save = None;
                self.response_request = Some((turn, kind, token));
                self.transcript.update(cx, |view, cx| {
                    view.target_action = Some((turn, kind));
                    cx.notify();
                });
                self.open_response_menu(turn, kind, token, anchor, window, cx);
                cx.notify();
            }
        }
    }
    pub(super) fn finish_response_target(
        &mut self,
        turn: usize,
        kind: foundry_core::response::TransferKind,
        id: &str,
        cx: &mut Context<Self>,
    ) {
        let Ok(target) = serde_json::from_str::<foundry_core::response::Target>(id) else {
            return;
        };
        let from = self
            .transcript
            .read(cx)
            .turns
            .get(&turn)
            .map(|t| t.provider.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.summary.provider)
            .to_owned();
        let (rows, through) = self.transcript.read(cx).response_rows(turn);
        let transfer = Transfer {
            kind,
            target,
            from,
            turn: rows,
            through,
            cwd: self.summary.cwd.clone(),
            title: self.summary.title.clone(),
            settings: self.settings.clone(),
        };
        self.close_response_menu(cx);
        cx.emit(transfer);
    }
    /// Save to Obsidian's button opens where to save, at the button. Pressed again, it closes.
    fn open_obsidian_save(
        &mut self,
        turn: usize,
        text: String,
        anchor: AnchorSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .obsidian_save
            .as_ref()
            .is_some_and(|open| open.turn == turn)
        {
            self.close_obsidian_save(window, cx);
            return;
        }
        // Another menu gives way at once rather than overlapping this one.
        if self.response_menu.is_some() || self.response_request.is_some() {
            self.close_response_menu(cx);
        }
        self.menu = None;
        self.git_picker = None;
        let menu = SaveMenu::destinations(window, cx);
        let events =
            cx.subscribe_in(
                &menu,
                window,
                |this, _, event: &MenuEvent, window, cx| match event {
                    MenuEvent::Picked(id, _) if id.as_ref() == CHOOSE_NOTE => {
                        this.choose_obsidian_note(window, cx)
                    }
                    MenuEvent::Picked(id, _) if id.as_ref() == DAILY_NOTE => {
                        this.save_obsidian_today(window, cx)
                    }
                    _ => this.close_obsidian_save(window, cx),
                },
            );
        self.obsidian_save = Some(ObsidianSave {
            turn,
            text,
            anchor,
            surface: SaveMenu::Destinations(menu),
            _events: events,
        });
        cx.notify();
    }
    /// "Choose note…" swaps the menu for the note picker at the same button.
    fn choose_obsidian_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = crate::obsidian::vault(cx).read(cx).index() else {
            self.fail_obsidian_save(NO_VAULT.into(), window, cx);
            return;
        };
        let Some(open) = self.obsidian_save.as_mut() else {
            return;
        };
        let picker = cx.new(|cx| VaultNotePicker::new(index, cx));
        open._events = cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &NotePickerEvent, window, cx| match event {
                NotePickerEvent::NotePicked(relative) => {
                    this.save_obsidian_note(relative.clone(), window, cx)
                }
                NotePickerEvent::PickerDismissed => this.close_obsidian_save(window, cx),
            },
        );
        window.focus(&picker.read(cx).search_focus(cx), cx);
        open.surface = SaveMenu::Notes(picker);
        cx.notify();
    }
    /// Append the reply to the picked note off the main thread. The vault is read here, at
    /// the pick: it may have changed or gone while the picker was open.
    fn save_obsidian_note(
        &mut self,
        relative: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vault = crate::obsidian::vault(cx).read(cx);
        let root = match (vault.root(), vault.index()) {
            (Some(root), Some(index)) if index.note(&relative).is_some() => root.to_path_buf(),
            (Some(_), Some(_)) => {
                let error = format!("{relative} is no longer in the vault.");
                self.fail_obsidian_save(error, window, cx);
                return;
            }
            _ => {
                self.fail_obsidian_save(NO_VAULT.into(), window, cx);
                return;
            }
        };
        let Some(ObsidianSave { turn, text, .. }) = self.obsidian_save.take() else {
            return;
        };
        window.focus(&self.input.focus_handle(cx), cx);
        let title = self.display_title();
        self.transcript
            .update(cx, |view, cx| view.obsidian_saving(turn, cx));
        let work = cx.background_executor().spawn(async move {
            crate::obsidian::save_reply(&root, &relative, &text, &title, chrono::Local::now())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.transcript
                    .update(cx, |view, cx| view.obsidian_result(turn, result, cx))
            });
        })
        .detach();
        cx.notify();
    }
    /// "Today's daily note" appends the reply through Obsidian, which creates today's note
    /// when it is missing. The append is a write, so it runs detached.
    fn save_obsidian_today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ObsidianSave { turn, text, .. }) = self.obsidian_save.take() else {
            return;
        };
        window.focus(&self.input.focus_handle(cx), cx);
        let title = self.display_title();
        self.transcript
            .update(cx, |view, cx| view.obsidian_saving(turn, cx));
        let work = crate::obsidian::save_reply_to_today(&text, &title, chrono::Local::now(), cx);
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.transcript
                    .update(cx, |view, cx| view.obsidian_result(turn, result, cx))
            });
        })
        .detach();
        cx.notify();
    }
    fn fail_obsidian_save(&mut self, error: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.obsidian_save.take() else {
            return;
        };
        window.focus(&self.input.focus_handle(cx), cx);
        self.transcript.update(cx, |view, cx| {
            view.obsidian_result(open.turn, Err(error), cx)
        });
        cx.notify();
    }
    fn close_obsidian_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.obsidian_save.take().is_some() {
            window.focus(&self.input.focus_handle(cx), cx);
            cx.notify();
        }
    }
    pub(super) fn obsidian_popover(&self, cx: &gpui::App) -> Option<crate::popover::Popover> {
        let open = self.obsidian_save.as_ref()?;
        Some(open.surface.popover(open.anchor.clone(), cx))
    }
}
