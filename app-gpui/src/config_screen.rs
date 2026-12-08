//! Ecrã Config (porta do módulo de Configuração da app Tauri / tab
//! Configuration do PoB): adversário (boss, nível, resistências), estados do
//! inimigo (Shocked, Chilled…), condições, buffs e charges do jogador.
//!
//! Genérico: as opções vêm do `calc_config` do core (`CalcResult.config`, com
//! valor efetivo, o que o utilizador pôs, placeholder, automático e motivo).
//! Gravar = `core::calc::config::save_input` + recálculo (`apply_edit`).
//! Nada é lido do `Entity<ExileApp>` no render: os `NumberInput` são criados
//! em `sync_config_inputs`, fora do render do ecrã.

use crate::{CalcLoad, ExileApp};
use core::calc::config::OptionOut;
use gpui::{div, prelude::*, px, AnyElement, Context, Entity, SharedString};
use serde_json::Value as JsonValue;
use std::collections::HashMap;
use ui::theme::Theme;
use ui::{NumberInput, NumberInputEvent, FONT};

const NUMERIC: &[&str] = &["count", "countAllowZero", "integer", "float"];

fn is_set(o: &OptionOut) -> bool {
    !o.user.is_null()
}

/// Grava `var = value` (None = repor) e recalcula.
fn save(app: &mut ExileApp, var: String, value: Option<JsonValue>, cx: &mut Context<ExileApp>) {
    let game = crate::auth::game();
    app.apply_edit(cx, move |conn, ch| core::calc::config::save_input(conn, &game, ch, &var, value));
}

/// Cria/atualiza um `NumberInput` por opção numérica (fora do render).
pub(crate) fn sync_config_inputs(app: &mut ExileApp, cx: &mut Context<ExileApp>) {
    let CalcLoad::Done(r) = &app.calc_load else {
        return;
    };
    let opts: Vec<OptionOut> = r
        .config
        .iter()
        .filter(|o| o.var.is_some() && o.kind.as_deref().is_some_and(|k| NUMERIC.contains(&k)))
        .map(|o| OptionOut { ..clone_opt(o) })
        .collect();
    let fp: String = opts
        .iter()
        .map(|o| format!("{}={}|{}|{};", o.var.as_deref().unwrap_or(""), o.user, o.placeholder, o.auto))
        .collect();
    if fp == app.config_inputs_fp {
        return;
    }
    app.config_inputs_fp = fp;
    for o in opts {
        let var = o.var.clone().unwrap_or_default();
        let ph = if !o.auto.is_null() { o.auto.clone() } else { o.placeholder.clone() };
        let ph = match ph {
            JsonValue::Null => String::new(),
            JsonValue::String(s) => s,
            v => v.to_string(),
        };
        let user = o.user.as_f64();
        if let Some(inp) = app.config_inputs.get(&var).cloned() {
            inp.update(cx, |n, cx| {
                n.set_placeholder(ph.clone());
                match user {
                    Some(v) => n.set_value(v, cx),
                    None => n.clear(cx),
                }
            });
            continue;
        }
        let inp = NumberInput::new(cx, user.unwrap_or(0.0));
        inp.update(cx, |n, _| {
            n.set_placeholder(ph.clone());
        });
        if user.is_none() {
            // Sem valor do utilizador: campo vazio, mostra o placeholder.
            inp.update(cx, |n, cx| n.clear(cx));
        }
        let v = var.clone();
        cx.subscribe(&inp, move |app, _inp, ev, cx| {
            if let NumberInputEvent::Committed(val) = ev {
                let value = val.filter(|x| x.is_finite()).map(|x| serde_json::json!(x));
                save(app, v.clone(), value, cx);
            }
        })
        .detach();
        app.config_inputs.insert(var, inp);
    }
}

fn clone_opt(o: &OptionOut) -> OptionOut {
    OptionOut {
        var: o.var.clone(),
        section: o.section.clone(),
        kind: o.kind.clone(),
        label: o.label.clone(),
        tooltip: o.tooltip.clone(),
        list: o.list.clone(),
        value: o.value.clone(),
        user: o.user.clone(),
        placeholder: o.placeholder.clone(),
        shown: o.shown,
        auto: o.auto.clone(),
        auto_reason: o.auto_reason.clone(),
    }
}

fn btn(
    cx: &mut Context<ExileApp>,
    th: &Theme,
    id: String,
    label: String,
    active: bool,
    on: impl Fn(&mut ExileApp, &mut Context<ExileApp>) + 'static,
) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .px_2()
        .py_0p5()
        .bg(if active { th.bg_3 } else { th.bg_2 })
        .border_1()
        .border_color(if active { th.focus } else { th.line_1 })
        .rounded_xs()
        .cursor_pointer()
        .hover(|s| s.bg(th.bg_hover))
        .text_color(if active { th.focus } else { th.fg_0 })
        .font_family(FONT)
        .text_size(px(11.0))
        .child(SharedString::from(label))
        .on_click(cx.listener(move |app, _, _, cx| {
            on(app, cx);
            cx.notify();
        }))
        .into_any_element()
}

fn row(cx: &mut Context<ExileApp>, th: &Theme, o: &OptionOut, inputs: &HashMap<String, Entity<NumberInput>>) -> Option<AnyElement> {
    let var = o.var.clone()?;
    let kind = o.kind.clone().unwrap_or_default();
    let label = o.label.clone().unwrap_or_else(|| var.clone());
    let label = label.trim_end_matches(|c| c == ':' || c == '?').trim().to_string();
    let set = is_set(o);
    let auto = !set && !o.auto.is_null();

    // Label numa coluna fixa que nunca passa para baixo do campo: a ajuda (do
    // PoB) e o motivo do valor automático vão para a tooltip do ícone «i».
    let mut lab = div()
        .flex()
        .items_center()
        .gap_1()
        .w(px(320.0))
        .flex_none()
        .overflow_hidden()
        .text_color(if set { th.c_rare } else { th.ramp_2 })
        .font_family(FONT)
        .text_size(px(12.0))
        .child(div().min_w_0().truncate().child(SharedString::from(label)));
    if let Some(help) = help_text(o, auto) {
        lab = lab.child(ui::info_tip(format!("cfg-help-{var}"), th, help));
    }
    if auto {
        lab = lab.child(
            div()
                .flex_none()
                .px_1()
                .rounded_xs()
                .bg(th.bg_3)
                .text_color(th.ok)
                .text_size(px(10.0))
                .child(ui::t("auto")),
        );
    }

    let control: AnyElement = match kind.as_str() {
        "check" => {
            let on = o.value.as_bool().unwrap_or(false);
            let v = var.clone();
            btn(cx, th, format!("cfg-chk-{var}"), if on { "✔".into() } else { "—".into() }, on, move |app, cx| {
                save(app, v.clone(), Some(JsonValue::Bool(!on)), cx);
            })
        }
        "list" => {
            let mut chips = div().flex().flex_wrap().gap_1();
            for (i, it) in o.list.as_array().into_iter().flatten().enumerate() {
                let val = it["val"].clone();
                let lbl = it["label"].as_str().map(String::from).unwrap_or_else(|| match &val {
                    JsonValue::String(s) => s.clone(),
                    v => v.to_string(),
                });
                let active = val == o.value;
                let v = var.clone();
                chips = chips.child(btn(cx, th, format!("cfg-l-{var}-{i}"), lbl, active, move |app, cx| {
                    save(app, v.clone(), Some(val.clone()), cx);
                }));
            }
            chips.into_any_element()
        }
        k if NUMERIC.contains(&k) => match inputs.get(&var) {
            Some(inp) => div().w(px(110.0)).child(inp.clone()).into_any_element(),
            None => div().into_any_element(),
        },
        _ => return None,
    };

    let mut r = div()
        .id(SharedString::from(format!("cfg-row-{var}")))
        .flex()
        .items_center()
        .gap_3()
        .py_0p5()
        .child(lab)
        .child(control);
    if set {
        let v = var.clone();
        r = r.child(btn(cx, th, format!("cfg-rst-{var}"), "✕".into(), false, move |app, cx| {
            save(app, v.clone(), None, cx);
        }));
    }
    Some(r.into_any_element())
}

/// Texto da tooltip do ícone «i»: a ajuda da opção e, se o valor é
/// automático, de onde vem. `None` = sem ícone.
fn help_text(o: &OptionOut, auto: bool) -> Option<String> {
    let mut parts: Vec<String> = vec![];
    if let Some(t) = o.tooltip.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        parts.push(ui::i18n::tr(t));
    }
    if auto {
        if let Some(r) = o.auto_reason.as_deref().filter(|r| !r.is_empty()) {
            parts.push(ui::tf("Automatic value: {}", &[&ui::i18n::tr(r)]));
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

pub fn render(
    th: &Theme,
    calc: &CalcLoad,
    show_all: bool,
    inputs: &HashMap<String, Entity<NumberInput>>,
    cx: &mut Context<ExileApp>,
) -> AnyElement {
    let CalcLoad::Done(r) = calc else {
        return div()
            .p_4()
            .text_color(th.ramp_3)
            .font_family(FONT)
            .child(ui::t("Open a build in the Builds tab."))
            .into_any_element();
    };
    let user_count = r.config.iter().filter(|o| is_set(o)).count();
    let head = div()
        .flex()
        .items_center()
        .gap_3()
        .pb_2()
        .border_b_1()
        .border_color(th.line_0)
        .child(div().text_color(th.c_rare).font_family(FONT).text_size(px(20.0)).child(ui::t("Configuration")))
        .child(
            div()
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(11.0))
                .child(SharedString::from(ui::tf("{} changed", &[&user_count]))),
        )
        .child(btn(cx, th, "cfg-all".into(), ui::t("show all").into(), show_all, |app, _| {
            app.config_show_all = !app.config_show_all;
        }))
        .child(btn(cx, th, "cfg-reset".into(), ui::t("Reset all").into(), false, |app, cx| {
            save(app, String::new(), None, cx);
        }));

    // Secções (uma opção sem `var` com `section` abre secção, como no PoB).
    let mut sections: Vec<(String, Vec<&OptionOut>)> = vec![];
    for o in &r.config {
        if let (None, Some(sec)) = (&o.var, &o.section) {
            sections.push((sec.clone(), vec![]));
        } else if o.var.is_some() && (o.shown || show_all) {
            if let Some(last) = sections.last_mut() {
                last.1.push(o);
            }
        }
    }
    let mut body = div().flex().flex_col().gap_3().pt_2();
    for (title, items) in sections.into_iter().filter(|s| !s.1.is_empty()) {
        let mut sec = div().flex().flex_col().child(
            div()
                .pt_1()
                .pb_0p5()
                .mb_1()
                .border_b_1()
                .border_color(th.line_0)
                .text_color(th.ramp_3)
                .font_family(FONT)
                .text_size(px(10.0))
                .child(SharedString::from(ui::i18n::tr(&title).to_uppercase())),
        );
        for o in items {
            if let Some(el) = row(cx, th, o, inputs) {
                sec = sec.child(el);
            }
        }
        body = body.child(sec);
    }
    div()
        .id("config-screen")
        .size_full()
        .overflow_y_scroll()
        .p_4()
        .child(head)
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(tooltip: Option<&str>, reason: Option<&str>) -> OptionOut {
        OptionOut {
            var: Some("x".into()),
            section: None,
            kind: Some("count".into()),
            label: Some("X".into()),
            tooltip: tooltip.map(String::from),
            list: JsonValue::Null,
            value: JsonValue::Null,
            user: JsonValue::Null,
            placeholder: JsonValue::Null,
            shown: true,
            auto: JsonValue::Null,
            auto_reason: reason.map(String::from),
        }
    }

    #[test]
    fn help_text_joins_help_and_auto_reason() {
        assert_eq!(help_text(&opt(None, None), false), None);
        assert_eq!(help_text(&opt(Some("  "), Some("r")), false), None);
        assert_eq!(help_text(&opt(Some("Help."), Some("r")), false).as_deref(), Some("Help."));
        let both = help_text(&opt(Some("Help."), Some("from quests")), true).unwrap();
        assert!(both.starts_with("Help.\n\n") && both.ends_with("from quests"), "{both}");
        assert!(help_text(&opt(None, Some("from quests")), true).is_some());
    }
}
