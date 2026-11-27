use super::*;
const TABLE: Table = &[
    ("Open PDF", "開啟 PDF"),
    ("Previous", "上一頁"),
    ("Next", "下一頁"),
];
fn preview_layout<E: Styled>(element: E, width: u32, height: u32) -> E {
    element.flex_none().w_full().max_w(px(width as f32)).aspect_ratio(width as f32 / height.max(1) as f32)
}

#[::core::prelude::v1::test]
fn review_paper_preview_preserves_aspect_ratio_as_the_sidebar_shrinks() {
    let mut preview = preview_layout(div(), 720, 960);
    let style = preview.style();
    assert_eq!(style.aspect_ratio, Some(0.75),
        "the Paper preview must shrink into the sidebar with its original aspect ratio");
    assert_eq!(style.flex_shrink, Some(0.0), "the scrollable preview must reserve space for the whole page");
}
pub fn render(
    preview: Option<&PreviewView>,
    has_pdf: bool,
    lang: Lang,
    cx: &mut Context<PaperPage>,
) -> Option<AnyElement> {
    let t = cx.tokens();
    let (page, pages, document) = match preview {
        Some(PreviewView::Ready(p)) => {
            let preview = preview_layout(div(), p.width_px, p.height_px)
                .id("paper-preview")
                .test_support()
                .child(img(Arc::new(Image::from_bytes(ImageFormat::Png, p.png.clone()))).size_full());
            (p.page, p.pages, Some(preview.into_any_element()))
        }
        Some(PreviewView::Unavailable { reason, .. }) => {
            (0, 0, Some(marked("paper-preview-unavailable", reason.clone()).into_any_element()))
        }
        None => (0, 0, None),
    };
    let content = v_flex().gap(theme::space(theme::density(cx), theme::Step::Xs)).child(
        gpui_kit::component::h_flex()
            .child(
                div()
                    .id("action:paper.preview.previous")
                    .test_support()
                    .child(
                        Button::new(
                            "paper-prev-page",
                            i18n::translate(lang, TABLE, "Previous"),
                            &t,
                        )
                        .variant(if page > 1 {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if page > 1 {
                                this.load_preview(page - 1, cx);
                            }
                        })),
                    ),
            )
            .child(format!("{page} / {pages}").test_text(format!("{page} / {pages}")))
            .child(
                div().id("action:paper.preview.next").test_support().child(
                    Button::new("paper-next-page", i18n::translate(lang, TABLE, "Next"), &t)
                        .variant(if page > 0 && page < pages {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if page > 0 && page < pages {
                                this.load_preview(page + 1, cx);
                            }
                        })),
                ),
            )
            .child(
                div()
                    .id("action:paper.preview.open-pdf")
                    .test_support()
                    .child(
                        Button::new(
                            "paper-open-pdf",
                            i18n::translate(lang, TABLE, "Open PDF"),
                            &t,
                        )
                        .variant(if has_pdf {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Secondary
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if has_pdf {
                                this.action(cx, |s, id| s.open_pdf(&id).map(|_| None));
                            }
                        })),
                    ),
            ),
    );
    Some(content.children(document).into_any_element())
}
