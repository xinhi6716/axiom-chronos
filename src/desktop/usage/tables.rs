use super::*;
use crate::desktop::components::FRAME_BORDER_OPACITY;
use gpui_kit::base::{TableCell as BaseCell, TableHead as BaseHead, TableHeader as BaseHeader};

/// A table column: a fixed width, or the room left over.
#[derive(Clone, Copy)]
pub(super) struct Col {
    width: Option<f32>,
    right: bool,
}

pub(super) const fn grow() -> Col {
    Col { width: None, right: false }
}

const fn left(width: f32) -> Col {
    Col { width: Some(width), right: false }
}

pub(super) const fn right(width: f32) -> Col {
    Col { width: Some(width), right: true }
}

pub(super) const RUN_COLS: [Col; 7] = [left(144.), left(120.), grow(), right(88.), right(72.), right(104.), right(104.)];

fn sized<E: Styled>(element: E, col: Col, d: theme::Density) -> E {
    let element = element.flex().items_center().overflow_hidden().px(theme::space(d, Step::Sm)).text_size(theme::font(d, TypeSize::Body));
    let element = match col.width {
        Some(width) => element.w(px(width)).flex_none(),
        None => element.flex_1().min_w_0(),
    };
    if col.right {
        element.justify_end()
    } else {
        element
    }
}

pub(super) fn header_row(t: Tokens, cols: &[Col], labels: &[&'static str], cx: &App) -> BaseHeader {
    BaseHeader::new("head").child(
        BaseRow::new("row", 1)
            .flex()
            .flex_row()
            .h(theme::row_height(theme::density(cx)))
            .border_b_1()
            .border_color(t.border)
            .text_color(t.muted)
            .children(cols.iter().zip(labels).enumerate().map(|(ix, (col, label))| {
                sized(BaseHead::new(("th", ix), ix + 1), *col, theme::density(cx)).text_size(theme::font(theme::density(cx), TypeSize::Caption)).child(tr(cx, TEXT, label))
            })),
    )
}

pub(super) fn data_cell(ix: usize, col: Col, child: impl IntoElement, d: theme::Density) -> BaseCell {
    sized(BaseCell::new(("td", ix), ix + 1), col, d).child(child)
}

fn cost_table(id: &'static str, name_label: &'static str, rows: &[CostRow], cx: &App) -> BaseTable {
    let t = cx.tokens();
    let lang = *cx.global::<i18n::Lang>();
    let roles = name_label == "Role";
    let shown = |row: &CostRow| -> (SharedString, SharedString) {
        if roles {
            (role_name(lang, &row.name), logic::role_tip(lang, &row.name, &row.ids).into())
        } else {
            (logic::model_label(&row.name).into(), row.name.clone())
        }
    };
    let cols = if roles {
        vec![grow(), Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }]
    } else {
        vec![grow(), Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }, Col { width: None, right: true }]
    };
    let labels: &[&str] = if roles { &[name_label, "API cost", "Input", "Cached", "Output"] }
        else { &[name_label, "Input", "Cached input", "Cache writes", "Output", "Total", "API cost"] };
    BaseTable::new(id)
        .row_count(rows.len() + 1)
        .column_count(cols.len())
        .child(header_row(t, &cols, labels, cx))
        .child(BaseBody::new("body").children(rows.iter().enumerate().map(|(ix, row)| {
            let (name, tip) = shown(row);
            let values = [row.input, row.cached, row.cache_write, row.output, row.total];
            let token = |i: usize| values[i].label();
            let mut cells: Vec<AnyElement> = vec![data_cell(0, cols[0],
                h_flex().id(("name", ix)).gap(theme::space(theme::density(cx), Step::Sm)).min_w_0().tooltip(tooltip_text(tip))
                    .child(div().min_w_0().truncate().child(name))
                    .when(row.tokens_only(), |name| name.child(Tag::new(("tokens-only", ix), tr(cx, TEXT, "Tokens only"), &t))), theme::density(cx)).into_any_element()];
            let cost = |i: usize| data_cell(i, cols[i], div().min_w_0().truncate().text_color(if row.usd.known.is_some() { t.text } else { t.muted }).child(fmt_dollars(row.usd)), theme::density(cx)).into_any_element();
            if roles { cells.push(cost(1)); }
            let indices: &[usize] = if roles { &[0, 1, 3] } else { &[0, 1, 2, 3, 4] };
            for &index in indices {
                let col = cells.len();
                cells.push(data_cell(col, cols[col], div().min_w_0().truncate().text_color(t.muted).child(token(index)), theme::density(cx)).into_any_element());
            }
            if !roles { cells.push(cost(6)); }
            BaseRow::new(("tr", ix), ix + 2).flex().flex_row().h(theme::row_height(theme::density(cx)))
                .when(ix > 0, |this| this.border_t_1().border_color(t.border.opacity(FRAME_BORDER_OPACITY)))
                .children(cells)
        })))
}

pub(super) fn cost_panel(id: &'static str, title: &'static str, name_label: &'static str, rows: &[CostRow], unpriced: bool, cx: &App) -> Div {
    let t = cx.tokens();
    panel(t, theme::density(cx))
        .flex_1()
        .child(panel_title(t, tr(cx, TEXT, title)))
        .map(|panel| {
            if rows.is_empty() {
                panel.child(div().text_size(theme::font(theme::density(cx), TypeSize::Body)).text_color(t.muted).child(tr(cx, TEXT, "No model has reported usage yet.")))
            } else {
                panel.child(cost_table(id, name_label, rows, cx))
            }
        })
        .when(name_label == "Model" && unpriced, |panel| {
            panel.child(
                div().text_size(theme::font(theme::density(cx), TypeSize::Caption)).text_color(t.muted)
                    .child(format!("{} · {}", tr(cx, TEXT, "Unpriced models are excluded from the total."), tr(cx, TEXT, "Incomplete"))),
            )
        })
}
