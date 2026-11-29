//! Candidatos a support: listar da gamedata, filtrar por compatibilidade e
//! pontuar por delta de dano (headline CombinedDPS→…). O calc é imperfeito —
//! usamos na mesma; não tenta corrigir o motor.

use crate::calc::{self, contribution_deltas, top_skill, CalcResult, StatDelta};
use crate::build_edit;
use rusqlite::{params, Connection};
use serde_json::Value as JsonValue;
use std::collections::HashSet;

/// Gem support disponível na BD de jogo.
#[derive(Clone, Debug)]
pub struct SupportGemInfo {
    pub name: String,
    pub granted_effect_id: String,
    pub natural_max_level: i64,
}

/// Candidato pontuado (ordenado por `delta` descendente).
#[derive(Clone, Debug)]
pub struct SupportCandidate {
    pub name: String,
    pub granted_effect_id: String,
    pub natural_max_level: i64,
    pub delta: f64,
    pub pct: f64,
    /// Passou o filtro de tags/tipos da skill activa.
    pub compatible: bool,
}

/// Lista supports da gamedata. PoE2: `gem_type='Support'`. PoE1: tags com
/// `support` (gem_type costuma vir vazio).
pub fn list_support_gems(game_db: &Connection, game: &str) -> Result<Vec<SupportGemInfo>, String> {
    let sql = if game == "poe2" {
        "SELECT name, granted_effect_id, COALESCE(natural_max_level, 20) \
         FROM gems WHERE game = ?1 AND lower(COALESCE(gem_type,'')) = 'support' \
           AND granted_effect_id IS NOT NULL AND granted_effect_id != '' \
         ORDER BY name"
    } else {
        "SELECT name, granted_effect_id, COALESCE(natural_max_level, 20) \
         FROM gems WHERE game = ?1 AND granted_effect_id IS NOT NULL AND granted_effect_id != '' \
           AND (lower(COALESCE(gem_type,'')) = 'support' \
                OR lower(COALESCE(tag_string, tags, '')) LIKE '%support%') \
         ORDER BY name"
    };
    let mut st = game_db.prepare(sql).map_err(|e| e.to_string())?;
    let rows = st
        .query_map(params![game], |r| {
            Ok(SupportGemInfo {
                name: r.get(0)?,
                granted_effect_id: r.get(1)?,
                natural_max_level: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(rows)
}

fn names(v: Option<&JsonValue>) -> Vec<String> {
    match v {
        Some(JsonValue::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        Some(JsonValue::Object(o)) => o
            .iter()
            .filter(|(_, v)| v.as_bool() != Some(false))
            .map(|(k, _)| k.clone())
            .collect(),
        _ => vec![],
    }
}

fn type_expr_match(check: &[String], types: &HashSet<String>, minion: Option<&HashSet<String>>) -> bool {
    let mut stack: Vec<bool> = vec![];
    for t in check {
        match t.as_str() {
            "OR" | "AND" => {
                let (Some(b), Some(a)) = (stack.pop(), stack.pop()) else {
                    continue;
                };
                stack.push(if t == "OR" { a || b } else { a && b });
            }
            "NOT" => {
                if let Some(a) = stack.last_mut() {
                    *a = !*a;
                }
            }
            _ => stack.push(types.contains(t) || minion.is_some_and(|m| m.contains(t))),
        }
    }
    stack.into_iter().any(|x| x)
}

fn can_support(sd: &JsonValue, types: &HashSet<String>, minion: &HashSet<String>) -> bool {
    let exc = names(sd.get("excludeSkillTypes"));
    if !exc.is_empty() && type_expr_match(&exc, types, None) {
        return false;
    }
    let req = names(sd.get("requireSkillTypes"));
    if req.is_empty() || type_expr_match(&req, types, None) {
        return true;
    }
    let ignore = sd.get("ignoreMinionTypes").and_then(|v| v.as_bool()) == Some(true);
    if !ignore && !minion.is_empty() && type_expr_match(&req, types, Some(minion)) {
        return true;
    }
    false
}

fn skill_data(game_db: &Connection, game: &str, geid: &str) -> Option<JsonValue> {
    let data: String = game_db
        .query_row(
            "SELECT data FROM skills WHERE game = ?1 AND granted_effect_id = ?2",
            params![game, geid],
            |r| r.get(0),
        )
        .ok()?;
    serde_json::from_str(&data).ok()
}

/// Filtra candidatos: `(compatíveis, resto)`. Espelha `can_support` do calc
/// (sem o loop `addSkillTypes` — filtro conservador). Sem `skills.data` da
/// activa → tudo vai para «resto».
pub fn partition_compatible(
    game_db: &Connection,
    game: &str,
    active_granted_effect_id: Option<&str>,
    candidates: &[SupportGemInfo],
) -> (Vec<SupportGemInfo>, Vec<SupportGemInfo>) {
    let Some(geid) = active_granted_effect_id.filter(|s| !s.is_empty()) else {
        return (vec![], candidates.to_vec());
    };
    let Some(active) = skill_data(game_db, game, geid) else {
        return (vec![], candidates.to_vec());
    };
    if active.get("cannotBeSupported").and_then(|v| v.as_bool()) == Some(true) {
        return (vec![], candidates.to_vec());
    }
    let types: HashSet<String> = names(active.get("skillTypes")).into_iter().collect();
    let minion: HashSet<String> = names(active.get("minionSkillTypes")).into_iter().collect();

    let mut ok = Vec::new();
    let mut rest = Vec::new();
    for c in candidates {
        let Some(sd) = skill_data(game_db, game, &c.granted_effect_id) else {
            rest.push(c.clone());
            continue;
        };
        if can_support(&sd, &types, &minion) {
            ok.push(c.clone());
        } else {
            rest.push(c.clone());
        }
    }
    (ok, rest)
}

/// Extrai o delta da métrica headline (CombinedDPS→…) entre `with` e `base`
/// para o grupo. `delta = with − base` (ganho positivo = melhoria).
pub fn headline_delta(base: &CalcResult, with: &CalcResult, group: i64) -> (f64, f64) {
    let head = |r: &CalcResult| -> f64 {
        let sk = r.skills.iter().filter(|s| s.group == group).max_by(|a, b| {
            let hv = |s: &calc::skills::SkillOut| {
                for k in ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"] {
                    if let Some(v) = s.stats.get(k) {
                        return v.value;
                    }
                }
                0.
            };
            hv(a).total_cmp(&hv(b))
        });
        let Some(s) = sk else { return 0. };
        for k in ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"] {
            if let Some(v) = s.stats.get(k) {
                return v.value;
            }
        }
        0.
    };
    let b = head(base);
    let w = head(with);
    let delta = w - b;
    let pct = if b.abs() > 1e-9 { delta / b * 100. } else { 0. };
    (delta, pct)
}

/// Ordena por delta descendente (ganho primeiro). Empate: nome.
pub fn sort_by_delta(cands: &mut [SupportCandidate]) {
    cands.sort_by(|a, b| {
        b.delta
            .total_cmp(&a.delta)
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Delta a partir de `contribution_deltas` (headline da skill / top_skill).
pub fn delta_from_stats(deltas: &[StatDelta]) -> (f64, f64) {
    for k in ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"] {
        if let Some(d) = deltas.iter().find(|x| x.stat == k) {
            // contribution_deltas: delta = base − without. Aqui base=com, without=sem
            // → positivo = ganho. Usamos directo.
            return (d.delta, d.pct);
        }
    }
    (0., 0.)
}

/// Corre `f` dentro dum SAVEPOINT e faz sempre ROLLBACK (nunca suja a BD).
fn with_savepoint<T, F>(conn: &Connection, f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String>,
{
    conn.execute_batch("SAVEPOINT gem_cand")
        .map_err(|e| e.to_string())?;
    let r = f();
    let _ = conn.execute_batch("ROLLBACK TO gem_cand");
    let _ = conn.execute_batch("RELEASE gem_cand");
    r
}

/// Pontua um candidato a **adicionar** (INSERT temporário + calc + ROLLBACK).
/// `level` = nível a usar no trial.
pub fn score_add(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    group: i64,
    base: &CalcResult,
    gem: &SupportGemInfo,
    level: i64,
) -> Result<(f64, f64), String> {
    with_savepoint(conn, || {
        build_edit::add_support(
            conn,
            game,
            character,
            group,
            &gem.name,
            &gem.granted_effect_id,
            level,
            0,
        )?;
        let with = calc::calculate(conn, game_db, game, character, 0)?;
        Ok(headline_delta(base, &with, group))
    })
}

/// Pontua um candidato a **trocar** o support em `position`.
pub fn score_swap(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    group: i64,
    position: i64,
    base: &CalcResult,
    gem: &SupportGemInfo,
    level: i64,
) -> Result<(f64, f64), String> {
    with_savepoint(conn, || {
        build_edit::swap_support(
            conn,
            game,
            character,
            group,
            position,
            &gem.name,
            &gem.granted_effect_id,
            level,
            0,
        )?;
        let with = calc::calculate(conn, game_db, game, character, 0)?;
        Ok(headline_delta(base, &with, group))
    })
}

/// Skill de referência do grupo (nome + part) a partir do calc base; fallback
/// `top_skill`.
pub fn ref_skill(base: &CalcResult, group: i64) -> (Option<i64>, Option<String>, Option<String>) {
    let head = |s: &calc::skills::SkillOut| {
        for k in ["CombinedDPS", "EffectiveDPS", "DPS", "AverageDamage"] {
            if let Some(v) = s.stats.get(k) {
                return v.value;
            }
        }
        0.
    };
    if let Some(s) = base
        .skills
        .iter()
        .filter(|s| s.group == group)
        .max_by(|a, b| head(a).total_cmp(&head(b)))
    {
        return (Some(s.group), Some(s.name.clone()), s.part.clone());
    }
    top_skill(base).map_or((None, None, None), |(g, n, p)| (Some(g), Some(n), p))
}

/// Diff via `contribution_deltas` (útil p/ testes / diagnóstico / select preview).
pub fn deltas_for_group(base: &CalcResult, with: &CalcResult, group: i64) -> Vec<StatDelta> {
    let (_, name, part) = ref_skill(base, group);
    // contribution_deltas(base, without): aqui `with` é a build nova, `base` a
    // actual → passamos with como «base» e base como «without» p/ delta=ganho.
    let mut deltas = contribution_deltas(
        with,
        base,
        Some(group),
        name.as_deref(),
        part.as_deref(),
    );
    crate::select_preview::sort_preview_deltas(&mut deltas);
    deltas
}

/// Preview de **troca** de support: SAVEPOINT + swap + calc + rollback.
pub fn preview_swap_deltas(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    group: i64,
    position: i64,
    gem: &SupportGemInfo,
    level: i64,
) -> Result<Vec<StatDelta>, String> {
    with_savepoint(conn, || {
        let base = calc::calculate(conn, game_db, game, character, 0)?;
        build_edit::swap_support(
            conn,
            game,
            character,
            group,
            position,
            &gem.name,
            &gem.granted_effect_id,
            level,
            0,
        )?;
        let with = calc::calculate(conn, game_db, game, character, 0)?;
        Ok(deltas_for_group(&base, &with, group))
    })
}

/// Preview de **adição** de support: SAVEPOINT + add + calc + rollback.
pub fn preview_add_deltas(
    conn: &Connection,
    game_db: &Connection,
    game: &str,
    character: &str,
    group: i64,
    gem: &SupportGemInfo,
    level: i64,
) -> Result<Vec<StatDelta>, String> {
    with_savepoint(conn, || {
        let base = calc::calculate(conn, game_db, game, character, 0)?;
        build_edit::add_support(
            conn,
            game,
            character,
            group,
            &gem.name,
            &gem.granted_effect_id,
            level,
            0,
        )?;
        let with = calc::calculate(conn, game_db, game, character, 0)?;
        Ok(deltas_for_group(&base, &with, group))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_by_delta_descending() {
        let mut c = vec![
            SupportCandidate {
                name: "A".into(),
                granted_effect_id: "a".into(),
                natural_max_level: 20,
                delta: -5.0,
                pct: -1.0,
                compatible: true,
            },
            SupportCandidate {
                name: "B".into(),
                granted_effect_id: "b".into(),
                natural_max_level: 20,
                delta: 10.0,
                pct: 2.0,
                compatible: true,
            },
            SupportCandidate {
                name: "C".into(),
                granted_effect_id: "c".into(),
                natural_max_level: 20,
                delta: 0.0,
                pct: 0.0,
                compatible: false,
            },
        ];
        sort_by_delta(&mut c);
        assert_eq!(c[0].name, "B");
        assert_eq!(c[1].name, "C");
        assert_eq!(c[2].name, "A");
    }

    #[test]
    fn delta_from_stats_picks_headline() {
        let deltas = vec![
            StatDelta {
                stat: "Life".into(),
                base: 100.,
                delta: 5.,
                pct: 5.,
            },
            StatDelta {
                stat: "CombinedDPS".into(),
                base: 1000.,
                delta: 50.,
                pct: 5.,
            },
        ];
        let (d, p) = delta_from_stats(&deltas);
        assert!((d - 50.).abs() < 1e-9);
        assert!((p - 5.).abs() < 1e-9);
    }
}
