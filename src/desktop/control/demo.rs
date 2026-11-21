use super::*;

impl Control {
    /// Demo only: puts the bar into a named state so it can be captured.
    pub(super) fn apply_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scene) = self.state.read(cx).scene.clone() else { return };
        let scene = scene.strip_suffix("-min").map_or(scene.as_str(), |base| {
            window.resize(size(components::tokens::WINDOW_WIDTH, components::tokens::WINDOW_HEIGHT));
            base
        });
        let select = |status: RunStatus, this: &mut Self, cx: &mut Context<Self>| {
            this.state.update(cx, |s, cx| {
                if let Some(i) = s.runs.iter().position(|r| r.status == status) {
                    s.open_run(i, cx);
                }
            });
        };
        match scene {
            "control-dialog" => {
                self.state.update(cx, |state, _| state.scene = None);
                open_control_dialog(&self.state, window, cx);
            }
            "blocked" => select(RunStatus::Blocked, self, cx),
            "waiting" => select(RunStatus::Waiting, self, cx),
            "done" => select(RunStatus::Done, self, cx),
            "report" => {
                select(RunStatus::Done, self, cx);
                self.sync(window, cx);
                self.open_report(window, cx);
            }
            "view-only" => self.state.update(cx, |s, cx| {
                s.runs[0].hosted = false;
                cx.notify();
            }),
            "stop" => self.ask_stop(window, cx),
            "typing" => self.input.update(cx, |s, cx| s.set_value("先把 causal 的那個失敗修好，再繼續後面的單元。", window, cx)),
            "send-failed" => {
                self.input.update(cx, |s, cx| s.set_value("先把 causal 的那個失敗修好，再繼續後面的單元。", window, cx));
                self.send(window, cx);
            }
            "sent" => {
                self.state.update(cx, |s, _| s.backend = Some(Box::new(SceneBackend)));
                self.input.update(cx, |s, cx| s.set_value("先把 causal 的那個失敗修好。", window, cx));
                self.send(window, cx);
                self.toggle_log(window, cx);
            }
            "stopping" => {
                self.state.update(cx, |s, _| s.backend = Some(Box::new(SceneBackend)));
                self.stop(cx);
            }
            "log" => self.toggle_log(window, cx),
            "log-follow" | "log-paused" => {
                self.grow_log(120, cx);
                self.toggle_log(window, cx);
                let paused = scene == "log-paused";
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(components::tokens::LOG_SETTLE).await;
                    let _ = this.update(cx, |this, cx| {
                        if paused {
                            this.log.list.scroll_by(-components::tokens::LOG_SCROLL_BACK);
                        }
                        cx.notify();
                    });
                    for _ in 0..4 {
                        cx.background_executor().timer(components::tokens::POLL_INTERVAL).await;
                        let _ = this.update(cx, |this, cx| this.grow_log(3, cx));
                    }
                })
                .detach();
            }
            _ => {}
        }
    }

    fn grow_log(&mut self, count: usize, cx: &mut Context<Self>) {
        self.state.update(cx, |s, cx| {
            let Some(run) = s.current.and_then(|i| s.runs.get_mut(i)) else { return };
            for _ in 0..count {
                let n = run.log.len();
                run.log.push(LogLine {
                    time: format!("10:{:02}:{:02}", n / 60 % 60, n % 60).into(),
                    source: "read_batch".into(),
                    text: format!("Line {n}: screened another batch of papers and kept the page references").into(),
                    level: if n % 11 == 0 { LogLevel::Warn } else if n % 17 == 0 { LogLevel::Error } else { LogLevel::Info },
                });
            }
            cx.notify();
        });
    }
}

struct SceneBackend;

impl Backend for SceneBackend {
    fn start_wish(&self, _request: WishRequest) -> Res<()> {
        Ok(())
    }
    fn interject(&self, _session: &str, _text: &str) -> Res<()> {
        Ok(())
    }
    fn stop(&self, _session: &str) -> Res<()> {
        Ok(())
    }
    fn resume(&self, _session: &str, _note: Option<&str>) -> Res<()> {
        Ok(())
    }
    fn delete_memory(&self, _id: i64) -> Res<()> {
        Ok(())
    }
    fn correct_memory(&self, _id: i64, _text: &str) -> Res<()> {
        Ok(())
    }
    fn refresh(&self) -> Res<()> {
        Ok(())
    }
    fn recheck(&self) -> Res<()> {
        Ok(())
    }
    fn follow(&self, _session: &str) -> Res<()> {
        Ok(())
    }
}
