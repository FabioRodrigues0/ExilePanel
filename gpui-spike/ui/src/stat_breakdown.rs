//! Tooltip de breakdown de um stat (porta do `tipHtml` do Calculator Tauri):
//! de onde vem o valor — linhas BASE / INC / MORE por origem (árvore, items,
//! gems, base, configuração…), ordenadas como no PoB, + rodapé com totais.
//!
//! Sem dependência do `core`: o chamador converte as contribuições do cálculo
//! em [`BreakdownRow`]. Usar com `.tooltip(stat_breakdown_tooltip(...))` num
//! elemento com `.id(...)`.

use gpui::{div, prelude::*, px, AnyElement, AnyView, App, Hsla, SharedString, Window};

use crate::theme::{Theme, FONT};

/// Uma contribuição: `kind` = "BASE" | "INC" | "MORE" (outros mostram-se crus).
/// "VAL" = passo de um cálculo (ex. pool, nº de hits): valor simples, sem
/// sinal nem %, mantém a ordem dada e não entra no rodapé de totais.
#[derive(Clone, Debug)]
pub struct BreakdownRow {
    pub kind: SharedString,
    pub source: SharedString,
    pub value: f64,
}

/// Máximo de linhas visíveis (o resto resume-se numa linha "+N").
const MAX_ROWS: usize = 18;
/// Acima disto, as linhas "Passive: …" do mesmo tipo juntam-se numa só.
const TREE_MERGE_AT: usize = 4;

fn kind_rank(k: &str) -> usize {
    match k {
        "BASE" => 0,
        "INC" => 1,
        "MORE" => 2,
        _ => 3,
    }
}

fn kind_label(k: &str) -> &str {
    match k {
        "BASE" => "base",
        "INC" => "inc",
        "MORE" => "more",
        "VAL" => "",
        other => other,
    }
}

fn trim_num(v: f64, dec: usize) -> String {
    let s = format!("{:.*}", dec, v);
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn signed(v: f64, dec: usize) -> String {
    let s = trim_num(v, dec);
    if v > 0.0 {
        format!("+{s}")
    } else {
        s
    }
}

fn fmt_row_value(kind: &str, v: f64) -> String {
    if kind == "BASE" {
        signed(v, 2)
    } else if kind == "VAL" {
        let a = v.abs();
        if a >= 100.0 {
            fmt_thousands(v.round())
        } else {
            trim_num(v, if a >= 10.0 { 1 } else { 3 })
        }
    } else {
        format!("{}%", signed(v, 1))
    }
}

fn fmt_thousands(v: f64) -> String {
    let s = (v.abs() as i64).to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if v < 0.0 {
        format!("-{out}")
    } else {
        out
    }
}

/// Ordena (BASE→INC→MORE, depois |valor| desc) e junta os nós da árvore
/// quando há muitos do mesmo tipo ("Árvore passiva (N nós)").
pub fn normalize_rows(rows: &[BreakdownRow]) -> Vec<BreakdownRow> {
    let mut out: Vec<BreakdownRow> = Vec::new();
    for kind in ["BASE", "INC", "MORE"] {
        let passives: Vec<&BreakdownRow> = rows
            .iter()
            .filter(|r| r.kind.as_ref() == kind && r.source.starts_with("Passive: "))
            .collect();
        if passives.len() > TREE_MERGE_AT {
            let total = if kind == "MORE" {
                (passives.iter().fold(1.0, |a, r| a * (1.0 + r.value / 100.0)) - 1.0) * 100.0
            } else {
                passives.iter().map(|r| r.value).sum()
            };
            out.push(BreakdownRow {
                kind: kind.into(),
                source: crate::i18n::tf("Passive tree ({} nodes)", &[&passives.len()]).into(),
                value: total,
            });
            out.extend(
                rows.iter()
                    .filter(|r| r.kind.as_ref() == kind && !r.source.starts_with("Passive: "))
                    .cloned(),
            );
        } else {
            out.extend(rows.iter().filter(|r| r.kind.as_ref() == kind).cloned());
        }
    }
    out.extend(
        rows.iter()
            .filter(|r| kind_rank(r.kind.as_ref()) == 3)
            .cloned(),
    );
    out.sort_by(|a, b| {
        let by_value = if a.kind.as_ref() == "VAL" && b.kind.as_ref() == "VAL" {
            std::cmp::Ordering::Equal
        } else {
            b.value.abs().total_cmp(&a.value.abs())
        };
        kind_rank(a.kind.as_ref()).cmp(&kind_rank(b.kind.as_ref())).then(by_value)
    });
    out
}

/// Rodapé "base +X · inc +Y% · more ×Z" (só os tipos presentes).
pub fn totals_line(rows: &[BreakdownRow]) -> String {
    let mut parts = Vec::new();
    for kind in ["BASE", "INC", "MORE"] {
        let l: Vec<&BreakdownRow> = rows.iter().filter(|r| r.kind.as_ref() == kind).collect();
        if l.is_empty() {
            continue;
        }
        parts.push(match kind {
            "MORE" => format!(
                "more ×{:.2}",
                l.iter().fold(1.0, |a, r| a * (1.0 + r.value / 100.0))
            ),
            "BASE" => crate::i18n::tf("base {}", &[&signed(l.iter().map(|r| r.value).sum(), 2)]),
            _ => format!("inc {}%", signed(l.iter().map(|r| r.value).sum(), 1)),
        });
    }
    parts.join(" · ")
}

/// Corpo do tooltip (puro). `title` = nome do stat, `value` já formatado.
pub fn stat_breakdown(
    th: &Theme,
    title: &str,
    value: &str,
    accent: Hsla,
    rows: &[BreakdownRow],
) -> AnyElement {
    let norm = normalize_rows(rows);
    let header = div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap_4()
        .px_3()
        .py_1p5()
        .border_b_1()
        .border_color(th.line_1)
        .child(
            div()
                .text_color(th.fg_0)
                .font_family(FONT)
                .text_size(px(13.0))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_color(accent)
                .font_family(FONT)
                .text_size(px(15.0))
                .child(value.to_string()),
        );

    let mut body = div().flex().flex_col().gap_0p5().px_3().py_1p5();
    if norm.is_empty() {
        body = body.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(crate::i18n::t("No detailed contributions for this value.")),
        );
    }
    for r in norm.iter().take(MAX_ROWS) {
        let neg = r.value < 0.0;
        body = body.child(
            div()
                .flex()
                .items_baseline()
                .gap_2()
                .child(
                    div()
                        .w(px(34.0))
                        .flex_shrink_0()
                        .text_color(th.ramp_3)
                        .font_family(FONT)
                        .text_size(px(10.0))
                        .child(kind_label(r.kind.as_ref()).to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(th.ramp_1)
                        .font_family(FONT)
                        .text_size(px(11.5))
                        .child(crate::i18n::tr(&r.source)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(if neg { th.bad } else { th.fg_0 })
                        .font_family(FONT)
                        .text_size(px(11.5))
                        .child(fmt_row_value(r.kind.as_ref(), r.value)),
                ),
        );
    }
    if norm.len() > MAX_ROWS {
        body = body.child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(crate::i18n::tf("+{} other sources", &[&(norm.len() - MAX_ROWS)])),
        );
    }

    let mut card = div()
        .flex()
        .flex_col()
        .min_w(px(260.0))
        .max_w(px(420.0))
        .bg(th.surface_elevated)
        .border_1()
        .border_color(th.line_2)
        .rounded_sm()
        .shadow_lg()
        .child(header)
        .child(body);
    let totals = totals_line(&norm);
    if !totals.is_empty() {
        card = card.child(
            div()
                .mx_3()
                .mb_1p5()
                .pt_1()
                .border_t_1()
                .border_color(th.line_1)
                .flex()
                .justify_center()
                .text_color(th.ramp_2)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(totals),
        );
    }
    card.into_any_element()
}

/// View para o `.tooltip()` do gpui.
pub struct StatBreakdownTip {
    pub theme: Theme,
    pub title: String,
    pub value: String,
    pub accent: Hsla,
    pub rows: Vec<BreakdownRow>,
}

impl Render for StatBreakdownTip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        stat_breakdown(&self.theme, &self.title, &self.value, self.accent, &self.rows)
    }
}

/// Builder pronto para `.tooltip(...)` (clona os dados para cada abertura).
pub fn stat_breakdown_tooltip(
    theme: Theme,
    title: String,
    value: String,
    accent: Hsla,
    rows: Vec<BreakdownRow>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_w, app| {
        let (theme, title, value, rows) = (theme.clone(), title.clone(), value.clone(), rows.clone());
        app.new(|_| StatBreakdownTip { theme, title, value, accent, rows })
            .into()
    }
}
