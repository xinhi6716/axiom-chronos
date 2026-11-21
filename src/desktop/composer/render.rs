use super::*;

impl Composer {
    pub(super) fn fill(&mut self, dialog: Dialog, cx: &mut Context<Self>) -> Dialog {
        let view = cx.entity().downgrade();
        dialog
            .w(px(DIALOG_W))
            .overlay_closable(false)
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| this.cancel(window, cx));
                false
            })
            .entrance(motion::DIALOG_ENTRANCE)
            .title(tr(cx, T, "New wish"))
            .child(motion::settle_in(
                "composer-form",
                div()
                    .id("dialog.composer.form")
                    .p_1()
                    .child(self.form(cx))
                    .test_support(),
            ))
            .footer(self.footer(cx))
    }

    fn label(&self, text: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        div().text_size(theme::font(theme::density(cx), TypeSize::Body)).font_weight(FontWeight::MEDIUM).child(tr(cx, T, text))
    }

    fn form(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("composer.form")
            .w_full()
            .p_1()
            .gap_4()
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if action.secondary {
                    cx.stop_propagation();
                    this.start(cx);
                } else if !action.shift && this.mention_open() && this.accept_mention(None, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                cx.stop_propagation();
                if !(this.mention_open() && this.accept_mention(None, window, cx)) {
                    window.focus_next(cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.mention_open() {
                    cx.stop_propagation();
                    this.step_mention(-1, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.mention_open() {
                    cx.stop_propagation();
                    this.step_mention(1, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.mention.is_some() {
                    cx.stop_propagation();
                    this.close_mention(cx);
                }
            }))
            .capture_action(|_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.focus_prev(cx);
            })
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter" && event.keystroke.modifiers.control {
                    cx.stop_propagation();
                    this.start(cx);
                }
            }))
            // ux:begin composer-mode-ui
            .children(self.mode_ui(cx))
            // ux:end composer-mode-ui
            .child(self.folder_section(cx))
            .child(self.wish_section(cx))
            // ux:begin composer-panel-ui
            .child(self.panel_ui(cx))
            // ux:end composer-panel-ui
            .child(self.creative_row(cx))
            .child(self.research_card(cx))
            .child(self.advanced_section(cx))
            .test_support()
    }

    fn folder_section(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let tip = self.folder.as_ref().map(|f| f.display().to_string());
        let current = self.folder.clone();
        let recents: Vec<_> = recent_projects(&self.state.read(cx).runs);
        v_flex()
            .gap_2()
            .child(self.label("Project folder", cx))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .id("composer-path")
                            .flex_1()
                            .min_w_0()
                            .h_8()
                            .px_2()
                            .gap_1p5()
                            .rounded(theme::RADIUS)
                            .border_1()
                            .border_color(t.border)
                            .bg(t.canvas)
                            .text_size(theme::font(theme::density(cx), TypeSize::Body))
                            .when_some(tip.clone(), |this, tip| {
                                let tip: SharedString = tip.into();
                                this.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            })
                            .child(Icon::new(IconName::Folder).size(px(ICON_LARGE)).text_color(t.muted))
                            .child(match tip {
                                Some(path) => div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis_start()
                                    .child(path)
                                    .into_any_element(),
                                None => div().text_color(t.muted).child(tr(cx, T, "No folder chosen yet")).into_any_element(),
                            }),
                    )
                    .child(
                        Button::new("composer-choose")
                            .outline()
                            .small()
                            .icon(IconName::FolderOpen)
                            .label(tr(cx, T, "Choose folder…"))
                            .tooltip(tr(cx, T, "Choose the project folder"))
                            .track_focus(&self.choose_focus)
                            .on_click(cx.listener(|this, _, window, cx| this.pick_folder(window, cx))),
                    ),
            )
            .when(!recents.is_empty(), |this| {
                this.child(
                    h_flex()
                        .gap_1p5()
                        .flex_wrap()
                        .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "Recent")))
                        .children(recents.into_iter().enumerate().map(|(i, (name, path))| {
                            let tip = fill(tr(cx, T, "Open recent project: {}"), &[&path.display().to_string()]);
                            let selected = current.as_ref() == Some(&path);
                            Button::new(("composer-recent", i))
                                .outline()
                                .xsmall()
                                .min_h(theme::TARGET_MIN)
                                .label(name)
                                .selected(selected)
                                .tooltip(tip)
                                .on_click(cx.listener(move |this, _, _, cx| this.set_folder(Some(path.clone()), cx)))
                        })),
                )
            })
            .child(self.git_line(cx))
    }

    fn git_line(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let mono = cx.theme().mono_font_family.clone();
        let warn = |text: String, cx: &mut Context<Self>| -> AnyElement {
            let _ = &cx;
            h_flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap_1p5()
                .px_2()
                .py_1()
                .rounded(theme::RADIUS)
                .bg(t.review.opacity(0.12))
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.review)
                .child(div().pt(theme::space(theme::density(cx), Step::Xs)).child(Icon::new(IconName::TriangleAlert).size(px(ICON_MEDIUM))))
                .child(div().min_w_0().child(text))
                .into_any_element()
        };
        let branch = |head: &Head, cx: &mut Context<Self>| -> AnyElement {
            let name = match head {
                Head::Branch(name) => name.clone(),
                Head::Unborn(name) => format!("{name} ({})", tr(cx, T, "no commits yet")),
                Head::Detached(sha) => tr(cx, T, "detached at {head}").replace("{head}", sha),
            };
            h_flex()
                .gap_1p5()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.muted)
                .child(tr(cx, T, "branch"))
                .child(
                    div()
                        .px_1p5()
                        .rounded(theme::RADIUS)
                        .border_1()
                        .border_color(t.border)
                        .bg(t.canvas)
                        .text_color(t.text)
                        .font_family(mono.clone())
                        .child(name),
                )
                .into_any_element()
        };
        let line: AnyElement = match &self.check {
            FolderCheck::Idle => div().into_any_element(),
            FolderCheck::Checking => div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "Checking this folder…")).into_any_element(),
            FolderCheck::Repo { head, changes } => {
                let warning = match (head, changes) {
                    (Head::Unborn(_), _) => Some(tr(cx, T, "No commits yet. Commit first so this can be undone.").to_owned()),
                    (_, 0) => None,
                    (_, n) => Some(tr(cx, T, "{n} uncommitted changes. Commit first so this can be undone.").replace("{n}", &n.to_string())),
                };
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(div().pt_1().child(branch(head, cx)))
                    .child(match warning {
                        Some(text) => warn(text, cx),
                        None => h_flex()
                            .gap_1()
                            .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                            .text_color(t.muted)
                            .child(Icon::new(IconName::Check).size(px(ICON_SMALL)).text_color(t.ok))
                            .child(tr(cx, T, "No uncommitted changes"))
                            .into_any_element(),
                    })
                    .into_any_element()
            }
            FolderCheck::NotRepo => warn(tr(cx, T, "Not a git repository. You can still start, but changes cannot be undone with git.").to_owned(), cx),
            FolderCheck::Unknown(error) => warn(tr(cx, T, "Could not read the git state: {error}").replace("{error}", error), cx),
            FolderCheck::Missing => h_flex()
                .gap_1p5()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.fail)
                .child(Icon::new(IconName::CircleX).size(px(ICON_MEDIUM)))
                .child(tr(cx, T, "This folder does not exist."))
                .into_any_element(),
        };
        div().min_h_6().child(line)
    }

    fn wish_section(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let popup = self.mention_popup(cx);
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .gap_3()
                    .child(self.label("Wish", cx))
                    .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "Type @ to point at a file or folder."))),
            )
            .child(
                div()
                    .relative()
                    // ux:begin composer-wish-id
                    .child(div().id("composer-wish").child(Textarea::new(&self.wish).h(px(WISH_H)).readonly(self.panel.wish_locked())).test_support())
                    // ux:end composer-wish-id
                    .child({
                        // Measures how far down the window the wish box ends, so the list can stay inside it.
                        let room = self.mention_room.clone();
                        let this = cx.entity();
                        canvas(
                            move |bounds, window, cx| {
                                // The list read the old measurement while drawing, so a changed one needs another frame.
                                if note_room(&room, f32::from(window.viewport_size().height - bounds.bottom())) {
                                    let this = this.clone();
                                    cx.defer(move |cx| this.update(cx, |_, cx| cx.notify()));
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full()
                    })
                    .children(popup),
            )
    }

    /// The `@` list, drawn over the controls below the wish box.
    pub(super) fn mention_popup(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mention = self.mention.as_ref()?;
        let t = cx.tokens();
        let caption = theme::font(theme::density(cx), TypeSize::Caption);
        let note = |text: String| div().px_3().py_2().text_size(caption).text_color(t.muted).child(text);
        let mut rows: Vec<AnyElement> = vec![];
        let header: Option<String>;
        let mut footer = false;
        match (&self.files, &mention.listing) {
            (Files::None, _) => header = Some(tr(cx, T, "Choose a project folder first to point at its files.").to_owned()),
            (Files::Failed(_, error), _) => header = Some(fill(tr(cx, T, "The project's files could not be listed: {}"), &[error])),
            (Files::Loading(_), None) | (Files::Ready(..), None) => header = Some(tr(cx, T, "Reading the project's files…").to_owned()),
            (files, Some(listing)) => {
                let folder = match files {
                    Files::Ready(folder, _) | Files::Loading(folder) => folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    _ => String::new(),
                };
                if mention.hits.is_empty() {
                    header = Some(fill(tr(cx, T, "No file or folder matches “{}”."), &[&mention.query]));
                } else {
                    let mut text = fill(tr(cx, T, "Files in {}"), &[&folder]);
                    if listing.truncated {
                        text = format!("{text} {}", fill(tr(cx, T, "Showing the first {} files."), &[&listing.entries.len().to_string()]));
                    }
                    header = Some(text);
                    footer = true;
                    for (ix, hit) in mention.hits.iter().enumerate() {
                        rows.push(self.mention_row(ix, ix == mention.selected, &listing.entries[hit.entry], &hit.marks, cx).into_any_element());
                    }
                }
            }
        }
        let panel = v_flex()
            .id("composer-mention")
            .absolute()
            .top(px(WISH_H) + theme::space(theme::density(cx), Step::Xs))
            .left_0()
            .right_0()
            .occlude()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(t.border)
            .bg(t.surface)
            .shadow_md()
            .py_1()
            .children(header.map(note))
            .when(!rows.is_empty(), |this| {
                this.child(
                    div()
                        .id("composer-mention-rows")
                        .max_h(px(mention_rows_height(self.mention_room.get())))
                        .overflow_y_scroll()
                        .track_scroll(&self.mention_scroll)
                        .children(rows),
                )
            })
            .when(footer, |this| {
                this.child(
                    h_flex()
                        .mt_1()
                        .px_3()
                        .pt_1()
                        .gap_4()
                        .border_t_1()
                        .border_color(t.border)
                        // The same rows the shortcuts overlay shows, so the two never disagree.
                        .children(in_area(Area::Files).map(|shortcut| {
                            h_flex()
                                .gap_1()
                                .children(shortcut.keys.iter().map(|&keys| key_cap(keys)))
                                .child(div().pl_1().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, palette::T, shortcut.does)))
                        })),
                )
            });
        // Above the dialog, which is itself drawn late, at priority 10 and up.
        // `test_support` lets the headless keyboard tests see the list; it is nothing in the app.
        Some(deferred(panel.test_support()).with_priority(gpui_kit::base::POPUP_PRIORITY).into_any_element())
    }

    fn mention_row(&self, ix: usize, selected: bool, path: &str, marks: &[usize], cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let folder = path.ends_with('/');
        let trimmed = path.trim_end_matches('/');
        let name_at = trimmed.rfind('/').map_or(0, |slash| slash + 1);
        let (dir, name) = (&path[..name_at], &path[name_at..]);
        let dir_marks: Vec<usize> = marks.iter().copied().filter(|&m| m < name_at).collect();
        let name_marks: Vec<usize> = marks.iter().filter(|&&m| m >= name_at).map(|&m| m - name_at).collect();
        let strong = if selected { t.gold } else { t.text };
        h_flex()
            .id(("composer-mention-row", ix))
            .relative()
            .h(px(MENTION_ROW_H))
            .px_3()
            .gap_2()
            .cursor_pointer()
            .when(selected, |this| this.bg(t.raised))
            .hover(|this| this.bg(t.raised))
            .when(selected, |this| this.child(div().absolute().left_0().top(theme::space(theme::density(cx), Step::Sm)).w(theme::RADIUS_SMALL).h(theme::space(theme::density(cx), Step::Lg)).bg(t.gold)))
            // On mouse down, before the wish box hears that it lost the keyboard and closes the list.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.accept_mention(Some(ix), window, cx);
                }),
            )
            .child(Icon::new(if folder { IconName::Folder } else { IconName::File }).size(px(ICON_MEDIUM)).text_color(t.muted))
            .child(
                h_flex()
                    .min_w_0()
                    .text_size(theme::font(theme::density(cx), TypeSize::Body))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().flex_shrink(1.).min_w_0().truncate().text_color(t.muted).child(marked(dir.to_owned().into(), &dir_marks, t.text)))
                    .child(div().flex_none().text_color(strong).child(marked(name.to_owned().into(), &name_marks, strong))),
            )
    }

    fn creative_row(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        h_flex()
            .gap_2()
            .child(
                Switch::new("composer-creative")
                    .checked(self.creative)
                    .accessibility_label(tr(cx, T, "Creative"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.creative = *checked;
                        cx.notify();
                    })),
            )
            .child(div().text_size(theme::font(theme::density(cx), TypeSize::Body)).font_weight(FontWeight::MEDIUM).child(tr(cx, T, "Creative")))
            .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "Let Chronos find one small, evidence-backed improvement.")))
    }

    fn research_card(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let look = self.research.look(motion::now(cx), self.state.read(cx).reduce_motion);
        let summary = self.research.is_on().then(|| match Self::research_rounds(cx) {
            Ok(rounds) => fill(
                tr(cx, T, "{} rounds per phase · Every member is metered"),
                &[&rounds.to_string()],
            ),
            Err(reason) => tr(cx, T, reason).to_owned(),
        });
        let review = tr(cx, T, "Astra and Fable discuss the plan. Argon reviews in every round. Objections get a reply before the core rules.");
        let shortfall = self.members.and_then(Members::shortfall).map(|text| tr(cx, T, text));
        div()
            .id("composer-research")
            .relative()
            .w_full()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(superswitch::border(look, &t))
            .bg(t.canvas)
            .overflow_hidden()
            .child(superswitch::backdrop(look, t))
            .child(
                h_flex()
                    .relative()
                    .min_h(px(RESEARCH_CARD_MIN_H))
                    .pl(px(superswitch::EMBLEM_GUTTER))
                    .pr_4()
                    .py_3()
                    .gap_4()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_size(theme::font(theme::density(cx), TypeSize::Body)).font_weight(FontWeight::MEDIUM).child(tr(cx, T, "Advanced research")))
                            .child(div()
                                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                                .text_color(t.muted)
                                .child(review.test_text(review)))
                            .children(summary.map(|summary| {
                                div().id("composer-research-summary")
                                    .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                                    .text_color(t.muted)
                                    .child(summary.clone().test_text(summary))
                                    .test_support()
                            }))
                            .when(self.research.is_on(), |row| {
                                let link = match *cx.global::<Lang>() {
                                    Lang::En => "Change budgets in Settings",
                                    Lang::ZhTw => "到設定調整預算",
                                };
                                let caps = "Fable $5.00 · Astra 200k · Argon 400k tokens";
                                row.child(div().id("composer-budget-summary").child(caps.test_text(caps)).test_support())
                                    .child(div().id("composer-budget-settings").child(link.test_text(link)).test_support())
                            })
                            .children(shortfall.map(|text| {
                                h_flex()
                                    .gap_1p5()
                                    .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                                    .text_color(t.review)
                                    .child(Icon::new(IconName::TriangleAlert).size(px(ICON_SMALL)))
                                    .child(text)
                            })),
                    )
                    .child(
                        Switch::new("composer-research-switch")
                            .checked(self.research.is_on())
                            .accessibility_label(tr(cx, T, "Advanced research"))
                            .tooltip(tr(cx, T, "Advanced research"))
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.research.set(*checked, motion::now(cx));
                                cx.notify();
                            })),
                    ),
            )
    }

    fn advanced_section(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let turns = self.turns.read(cx).value();
        let summary = (!self.advanced && !turns.trim().is_empty()).then(|| tr(cx, T, "Maximum turns: {n}").replace("{n}", turns.trim()));
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("composer-advanced")
                            .ghost()
                            .xsmall()
                            .min_h(theme::TARGET_MIN)
                            .tooltip(tr(cx, T, "Show or hide advanced options"))
                            .icon(if self.advanced { IconName::ChevronDown } else { IconName::ChevronRight })
                            .label(tr(cx, T, "Advanced"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.advanced = !this.advanced;
                                cx.notify();
                            })),
                    )
                    .children(summary.map(|text| div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(text))),
            )
            .when(self.advanced, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .pl_5()
                        .child(div().text_size(theme::font(theme::density(cx), TypeSize::Body)).child(tr(cx, T, "Maximum turns")))
                        .child(div().w(px(TURNS_INPUT_W)).child(Input::new(&self.turns).small()))
                        .child(div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted).child(tr(cx, T, "Leave blank for no limit."))),
                )
            })
    }

    fn footer(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let verdict = self.verdict(cx);
        let blocked = verdict.as_ref().err().copied();
        let reason: AnyElement = if self.not_connected {
            h_flex()
                .gap_1p5()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.fail)
                .child(Icon::new(IconName::CircleAlert).size(px(ICON_MEDIUM)))
                .child(tr(cx, T, "Not connected to a session, so this wish cannot start."))
                .into_any_element()
        } else if let Some(blocked) = blocked {
            h_flex()
                .gap_1p5()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.muted)
                .child(Icon::new(IconName::Info).size(px(ICON_MEDIUM)))
                .child(tr(cx, T, blocked))
                .into_any_element()
        } else {
            h_flex()
                .gap_1p5()
                .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                .text_color(t.muted)
                .child(Kbd::new(Keystroke::parse("ctrl-enter").expect("valid keystroke")))
                .child(tr(cx, T, "Start"))
                .into_any_element()
        };
        DialogFooter::new()
            .justify_between()
            .gap_3()
            .child(div().flex_1().min_w_0().child(reason))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div().id("action:composer.cancel").child(
                            div().id("action:dialog.composer.cancel").child(
                                Button::new("composer-cancel")
                                    .label(tr(cx, T, "Cancel"))
                                    .tooltip(tr(cx, T, "Cancel"))
                                    .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                            ).test_support(),
                        ).test_support(),
                    )
                    .child(
                        div().id("action:composer.start").child(
                            div().id("action:dialog.composer.start").child(
                                Button::new("composer-start")
                                    .map(|b| theme::gold_leaf(b, &cx.tokens()))
                                    .label(tr(cx, T, "Start"))
                                    .tooltip(tr(cx, T, "Start"))
                                    .disabled(blocked.is_some())
                                    .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                            ).test_support(),
                        ).test_support(),
                    ),
            )
    }

}
