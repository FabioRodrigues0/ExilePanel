//! Árvores feitas à mão (ex. PoE2 1.0 antes dos dados oficiais) — leitura do
//! mapa de ids da game DB (`tree_node_id_map`, escrito pelo Admin,
//! `passive_tree/planner_tree.rs`).
//!
//! Numa versão destas os `node_id` são **temporários** (intervalos que
//! nenhum id real do jogo usa) e o mapa diz, por node: a chave temporária
//! (`g:<índice do grafo>`, `u:<nome>`, `p:<id anterior>`), o id do mesmo node
//! na versão anterior (`prev_node_id` — os ids que vêm nas personagens), a
//! origem dos dados (`placeholder`, `same_cluster_prev`, …) e a confiança.
//!
//! As personagens trazem ids da árvore que o jogo usa (0.5); aqui
//! traduzem-se pros ids da versão mostrada. Ids sem par ficam **não
//! mapeados**: não contam no cálculo e aparecem listados na árvore.
//!
//! BDs sem a tabela (pacotes antigos, PoE1) → mapas vazios, comportamento de
//! sempre (id da personagem = id da árvore).

use rusqlite::{Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn has_column(conn: &Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!("PRAGMA table_info({table})"))
        .and_then(|mut s| {
            s.query_map([], |r| r.get::<_, String>(1))
                .map(|rows| rows.flatten().any(|c| c == column))
        })
        .unwrap_or(false)
}

/// Proveniência de um node duma versão feita à mão.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeInfo {
    pub temp_key: String,
    pub source: String,
    pub confidence: String,
    pub prev_node_id: Option<i64>,
    pub official_id: Option<i64>,
    pub note: Option<String>,
    pub manually_edited: bool,
}

impl NodeInfo {
    /// Sem dados (nem nome nem stats) e ainda não preenchido no Admin.
    pub fn is_placeholder(&self) -> bool {
        self.source == "placeholder" && !self.manually_edited
    }
}

/// `node_id` → proveniência, pra versão dada. Vazio se não for feita à mão.
pub fn node_info(conn: &Connection, game: &str, version: &str) -> HashMap<i64, NodeInfo> {
    if !has_table(conn, "tree_node_id_map") {
        return HashMap::new();
    }
    conn.prepare_cached(
        r#"SELECT m.node_id, m.temp_key, m.source, m.confidence, m.prev_node_id, m.official_id, m.note,
                  COALESCE(n.manually_edited, 0)
           FROM tree_node_id_map m
           LEFT JOIN passive_nodes n ON n.game = m.game AND n.tree_version = m.tree_version AND n.node_id = m.node_id
           WHERE m.game = ?1 AND m.tree_version = ?2"#,
    )
    .and_then(|mut st| {
        st.query_map((game, version), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                NodeInfo {
                    temp_key: r.get(1)?,
                    source: r.get(2)?,
                    confidence: r.get(3)?,
                    prev_node_id: r.get(4)?,
                    official_id: r.get(5)?,
                    note: r.get(6)?,
                    manually_edited: r.get::<_, i64>(7)? != 0,
                },
            ))
        })
        .map(|rows| rows.flatten().collect())
    })
    .unwrap_or_default()
}

/// id na versão anterior → `node_id` na versão dada (só nodes com par).
pub fn prev_map(conn: &Connection, game: &str, version: &str) -> HashMap<i64, i64> {
    if !has_table(conn, "tree_node_id_map") {
        return HashMap::new();
    }
    conn.prepare_cached(
        "SELECT prev_node_id, node_id FROM tree_node_id_map
         WHERE game = ?1 AND tree_version = ?2 AND prev_node_id IS NOT NULL",
    )
    .and_then(|mut st| {
        st.query_map((game, version), |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
    })
    .unwrap_or_default()
}

/// Versão cujos sprites a versão dada usa (`art_version`; senão a base).
pub fn art_version(conn: &Connection, game: &str, version: &str) -> String {
    let own = crate::gamedata::base_version(version);
    if !has_column(conn, "passive_tree_versions", "art_version") {
        return own;
    }
    conn.query_row(
        "SELECT art_version FROM passive_tree_versions WHERE game = ?1 AND tree_version = ?2",
        (game, version),
        |r| r.get::<_, Option<String>>(0),
    )
    .ok()
    .flatten()
    .unwrap_or(own)
}

/// Node conhecido sem posição na árvore (sem `tree_layout_nodes`).
#[derive(Clone, Debug)]
pub struct UnplacedNode {
    pub node_id: i64,
    pub name: String,
    pub node_type: String,
    pub stats: Vec<String>,
    pub source: String,
    pub note: Option<String>,
}

/// Nodes da árvore principal sem posição, por origem e nome (só versões com
/// mapa — nas importadas do PoB os sem posição são nodes de cluster jewel).
pub fn known_unplaced(conn: &Connection, game: &str, version: &str) -> Vec<UnplacedNode> {
    if !has_table(conn, "tree_node_id_map") {
        return Vec::new();
    }
    conn.prepare(
        r#"SELECT n.node_id, n.name, n.node_type,
                  (SELECT json_group_array(text) FROM
                       (SELECT text FROM passive_node_stats WHERE node_ref = n.id ORDER BY line_index)),
                  m.source, m.note
           FROM passive_nodes n
           JOIN tree_node_id_map m ON m.game = n.game AND m.tree_version = n.tree_version AND m.node_id = n.node_id
           WHERE n.game = ?1 AND n.tree_version = ?2 AND n.ascendancy_name IS NULL
             AND NOT EXISTS (SELECT 1 FROM tree_layout_nodes l
                             WHERE l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id)
           ORDER BY m.source, n.name"#,
    )
    .and_then(|mut st| {
        st.query_map((game, version), |r| {
            let stats: String = r.get(3)?;
            Ok(UnplacedNode {
                node_id: r.get(0)?,
                name: r.get(1)?,
                node_type: r.get(2)?,
                stats: serde_json::from_str(&stats).unwrap_or_default(),
                source: r.get(4)?,
                note: r.get(5)?,
            })
        })
        .map(|rows| rows.flatten().collect())
    })
    .unwrap_or_default()
}

/// Node alocado na personagem que não existe na versão mostrada.
#[derive(Clone, Debug, PartialEq)]
pub struct UnmappedNode {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AllocMap {
    /// Ids na versão `to`.
    pub mapped: Vec<i64>,
    pub unmapped: Vec<UnmappedNode>,
}

/// Traduz os nodes alocados da personagem (ids da versão `from` — a ligada —
/// ou já da `to`) pra versão `to`. Sem mapa na `to`: tudo passa tal e qual.
pub fn map_allocations(
    conn: &Connection,
    game: &str,
    from: Option<&str>,
    to: &str,
    ids: &[i64],
) -> AllocMap {
    let prev = prev_map(conn, game, to);
    if prev.is_empty() {
        return AllocMap { mapped: ids.to_vec(), unmapped: Vec::new() };
    }
    let in_tree: HashSet<i64> = conn
        .prepare_cached("SELECT node_id FROM passive_nodes WHERE game = ?1 AND tree_version = ?2")
        .and_then(|mut st| st.query_map((game, to), |r| r.get(0)).map(|r| r.flatten().collect()))
        .unwrap_or_default();
    let mut out = AllocMap::default();
    let mut seen: HashSet<i64> = HashSet::new();
    for &id in ids {
        let target = if in_tree.contains(&id) { Some(id) } else { prev.get(&id).copied() };
        match target {
            Some(t) => {
                if seen.insert(t) {
                    out.mapped.push(t);
                }
            }
            None => out.unmapped.push(UnmappedNode { id, name: node_name(conn, game, from, id) }),
        }
    }
    out.unmapped.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    out
}

/// Nome do node noutra versão (a ligada primeiro); vazio se não houver.
fn node_name(conn: &Connection, game: &str, from: Option<&str>, id: i64) -> String {
    conn.query_row(
        "SELECT name FROM passive_nodes WHERE game = ?1 AND node_id = ?2
         ORDER BY (tree_version = COALESCE(?3, '')) DESC LIMIT 1",
        (game, id, from),
        |r| r.get::<_, String>(0),
    )
    .unwrap_or_default()
}

/// A personagem está ligada a outra versão da árvore que não a que a app
/// usa agora (ex. ligada à 0.5 e a por omissão passou a ser a 1.0) — tem de
/// voltar a ligar-se pra o cálculo usar a árvore certa.
pub fn link_is_stale(user: &Connection, game_db: &Connection, game: &str, name: &str) -> bool {
    let linked: Option<Option<String>> = user
        .query_row(
            "SELECT tree_version FROM character_link_status WHERE game = ?1 AND character = ?2",
            (game, name),
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(linked) = linked else {
        return false;
    };
    let ruthless = user
        .query_row(
            "SELECT json_extract(data, '$.ruthless') FROM characters WHERE game = ?1 AND name = ?2",
            (game, name),
            |r| r.get::<_, Option<bool>>(0),
        )
        .ok()
        .flatten()
        .unwrap_or(false);
    match crate::gamedata::pick_version(game_db, game, ruthless) {
        Ok((current, _)) => linked.as_deref() != Some(current.as_str()),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game_db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            r#"
            CREATE TABLE passive_tree_versions (game TEXT, tree_version TEXT, display TEXT, is_latest INTEGER,
                constants TEXT, jewel_slots TEXT, build_source TEXT, art_version TEXT);
            CREATE TABLE passive_nodes (id INTEGER PRIMARY KEY, game TEXT, tree_version TEXT, node_id INTEGER,
                name TEXT, node_type TEXT, ascendancy_name TEXT, manually_edited INTEGER DEFAULT 0);
            CREATE TABLE passive_node_stats (node_ref INTEGER, line_index INTEGER, text TEXT);
            CREATE TABLE tree_layout_nodes (game TEXT, tree_version TEXT, node_id INTEGER, x REAL, y REAL);
            CREATE TABLE tree_node_id_map (game TEXT, tree_version TEXT, temp_key TEXT, node_id INTEGER,
                official_id INTEGER, official_match TEXT, prev_version TEXT, prev_node_id INTEGER,
                source TEXT, confidence TEXT, note TEXT);
            INSERT INTO passive_tree_versions VALUES ('poe2','0_5','0_5',0,NULL,NULL,NULL,NULL),
                                                     ('poe2','1_0_preview','1.0',1,NULL,NULL,'test','0_5');
            INSERT INTO passive_nodes (game, tree_version, node_id, name, node_type) VALUES
                ('poe2','0_5',10,'Same','normal'), ('poe2','0_5',11,'Gone','notable'),
                ('poe2','1_0_preview',100000001,'Same','normal'), ('poe2','1_0_preview',100000002,'','normal'),
                ('poe2','1_0_preview',110000000,'Embrace the Night','keystone');
            INSERT INTO passive_node_stats VALUES (5, 1, 'You have no Spirit');
            INSERT INTO tree_layout_nodes VALUES ('poe2','1_0_preview',100000001,0,0), ('poe2','1_0_preview',100000002,1,1);
            INSERT INTO tree_node_id_map VALUES
                ('poe2','1_0_preview','g:1',100000001,NULL,NULL,'0_5',10,'same_cluster_prev','to_confirm',NULL),
                ('poe2','1_0_preview','g:2',100000002,NULL,NULL,NULL,NULL,'placeholder','unknown',NULL),
                ('poe2','1_0_preview','u:Embrace the Night',110000000,NULL,NULL,NULL,NULL,'official_keystone','official_text','PN 855');
            "#,
        )
        .unwrap();
        c
    }

    #[test]
    fn maps_previous_ids_and_lists_unmapped() {
        let c = game_db();
        let m = map_allocations(&c, "poe2", Some("0_5"), "1_0_preview", &[10, 11, 100000002]);
        assert_eq!(m.mapped, vec![100000001, 100000002]);
        assert_eq!(m.unmapped, vec![UnmappedNode { id: 11, name: "Gone".into() }]);
        // Sem mapa (versão importada): passa tal e qual.
        let m = map_allocations(&c, "poe2", Some("0_5"), "0_5", &[10, 11]);
        assert_eq!((m.mapped, m.unmapped.len()), (vec![10, 11], 0));
    }

    #[test]
    fn node_info_placeholder_and_unplaced() {
        let c = game_db();
        let info = node_info(&c, "poe2", "1_0_preview");
        assert!(info[&100000002].is_placeholder());
        assert!(!info[&100000001].is_placeholder());
        c.execute("UPDATE passive_nodes SET manually_edited = 1 WHERE node_id = 100000002", []).unwrap();
        assert!(!node_info(&c, "poe2", "1_0_preview")[&100000002].is_placeholder());
        let u = known_unplaced(&c, "poe2", "1_0_preview");
        assert_eq!(u.len(), 1);
        assert_eq!((u[0].name.as_str(), u[0].stats.clone()), ("Embrace the Night", vec!["You have no Spirit".to_string()]));
        assert_eq!(art_version(&c, "poe2", "1_0_preview"), "0_5");
        assert_eq!(art_version(&c, "poe2", "0_5"), "0_5");
    }

    #[test]
    fn stale_link_follows_the_version_in_use() {
        let g = game_db();
        let u = Connection::open_in_memory().unwrap();
        u.execute_batch(
            "CREATE TABLE characters (game TEXT, name TEXT, data TEXT);
             CREATE TABLE character_link_status (game TEXT, character TEXT, tree_version TEXT);
             INSERT INTO characters VALUES ('poe2','A','{}'), ('poe2','B','{}');
             INSERT INTO character_link_status VALUES ('poe2','A','0_5'), ('poe2','B','1_0_preview');",
        )
        .unwrap();
        assert!(link_is_stale(&u, &g, "poe2", "A"));
        assert!(!link_is_stale(&u, &g, "poe2", "B"));
        assert!(!link_is_stale(&u, &g, "poe2", "Unlinked"));
    }
}
