// Timeless Jewels: que nodes da árvore mudam e como, pra uma personagem.
//
// Port da lógica do PoB (sem ela não há forma de saber o resultado — é
// determinística a partir de seed + node, mas só via as tabelas de lookup):
//   - `Classes/PassiveSpec.lua::BuildAllDependsAndPaths` (regras por
//     conquistador: notables pela tabela, keystones pelo conquistador,
//     smalls com bónus fixos / tabela no Glorious Vanity),
//   - `Modules/DataLegionLookUpTableHelper.lua::readLUT` (formato das
//     tabelas clássicas, incluindo o caso especial do Glorious Vanity),
//   - `Modules/DataAbyssJewelLookUpTableHelper.lua` (jewels Abyss do PoE1:
//     formatos "ABYS" por socket e "ABYN" por node, Zorath).
//   - Padrões do texto da jewel e `conquerorList`: `Modules/ModParser.lua`.
// Os DADOS (passives de substituição, índices, tabelas) vêm da BD do Admin
// (tabelas `timeless_*`, ver ExilePanelAdmin/src-tauri/src/timeless.rs). As
// tabelas por seed só existem no PoE1 e só na BD do Admin (não no pacote
// offline) — sem elas os notables ficam por converter e a resposta diz isso.
//
// PoE2: o PoB2 ainda não tem dados por seed; aplica só keystones e o small
// das Abyss (o mesmo que o PoB2 faz).
use flate2::read::ZlibDecoder;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::{Arc, Mutex};

const ADDITIONS: i64 = 337; // data.timelessJewelAdditions (#legion additions)

struct JewelType {
    name: &'static str,
    lut: &'static str,
    seed_min: i64,
    seed_max: i64,
}

// data.timelessJewelTypes / SeedMin / SeedMax do PoB1 (índice = posição + 1).
const POE1_TYPES: [JewelType; 11] = [
    JewelType {
        name: "Glorious Vanity",
        lut: "GloriousVanity",
        seed_min: 100,
        seed_max: 8000,
    },
    JewelType {
        name: "Lethal Pride",
        lut: "LethalPride",
        seed_min: 10000,
        seed_max: 18000,
    },
    JewelType {
        name: "Brutal Restraint",
        lut: "BrutalRestraint",
        seed_min: 500,
        seed_max: 8000,
    },
    JewelType {
        name: "Militant Faith",
        lut: "MilitantFaith",
        seed_min: 2000,
        seed_max: 10000,
    },
    JewelType {
        name: "Elegant Hubris",
        lut: "ElegantHubris",
        seed_min: 100,
        seed_max: 8000,
    },
    JewelType {
        name: "Heroic Tragedy",
        lut: "HeroicTragedy",
        seed_min: 100,
        seed_max: 8000,
    },
    JewelType {
        name: "Abyss Tecrod",
        lut: "AbyssTecrod",
        seed_min: 100,
        seed_max: 8000,
    },
    JewelType {
        name: "Abyss Ulaman",
        lut: "AbyssUlaman",
        seed_min: 100,
        seed_max: 8000,
    },
    JewelType {
        name: "Abyss Kurgal",
        lut: "AbyssKurgal",
        seed_min: 100,
        seed_max: 8000,
    },
    JewelType {
        name: "Abyss Amanamu",
        lut: "AbyssAmanamu",
        seed_min: 100,
        seed_max: 8000,
    },
    JewelType {
        name: "Abyss Zorath",
        lut: "AbyssZorath",
        seed_min: 100,
        seed_max: 8000,
    },
];

/// Parse público da linha de conquista (testes / `tree_jewels`).
pub fn parse_conquest_pub(game: &str, line: &str) -> Option<(i64, String)> {
    parse_conquest(game, line)
}

/// conquerorList público (testes / `tree_jewels`).
pub fn conqueror_pub(game: &str, name: &str) -> Option<(&'static str, &'static str)> {
    conqueror(game, name)
}

// conquerorList do ModParser: nome -> (tipo, id).
fn conqueror(game: &str, name: &str) -> Option<(&'static str, &'static str)> {
    let list: &[(&str, &str, &str)] = if game == "poe2" {
        &[
            ("vorana", "kalguur", "1"),
            ("medved", "kalguur", "2"),
            ("olroth", "kalguur", "3"),
            ("amanamu", "abyss", "1"),
            ("kulemak", "abyss", "2"),
            ("kurgal", "abyss", "3"),
            ("tecrod", "abyss", "4"),
            ("ulaman", "abyss", "5"),
        ]
    } else {
        &[
            ("xibaqua", "vaal", "1"),
            ("zerphi", "vaal", "2"),
            ("doryani", "vaal", "3"),
            ("ahuana", "vaal", "2_v2"),
            ("deshret", "maraketh", "1"),
            ("asenath", "maraketh", "2"),
            ("nasima", "maraketh", "3"),
            ("balbala", "maraketh", "1_v2"),
            ("cadiro", "eternal", "1"),
            ("victario", "eternal", "2"),
            ("chitus", "eternal", "3"),
            ("caspiro", "eternal", "3_v2"),
            ("kaom", "karui", "1"),
            ("rakiata", "karui", "2"),
            ("kiloava", "karui", "3"),
            ("akoya", "karui", "3_v2"),
            ("venarius", "templar", "1"),
            ("dominus", "templar", "2"),
            ("avarius", "templar", "3"),
            ("maxarius", "templar", "1_v2"),
            ("vorana", "kalguur", "1"),
            ("uhtred", "kalguur", "2"),
            ("medved", "kalguur", "3"),
            ("tecrod", "abyss_murderous", "1"),
            ("ulaman", "abyss_searching", "1"),
            ("kurgal", "abyss_hypnotic", "1"),
            ("amanamu", "abyss_ghastly", "1"),
            ("zorath", "abyss_special", "1"),
        ]
    };
    list.iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, t, i)| (*t, *i))
}

fn jewel_type_index(conqueror_type: &str) -> usize {
    match conqueror_type {
        "vaal" => 1,
        "karui" => 2,
        "maraketh" => 3,
        "templar" => 4,
        "kalguur" => 6,
        "abyss_murderous" => 7,
        "abyss_searching" => 8,
        "abyss_hypnotic" => 9,
        "abyss_ghastly" => 10,
        "abyss_special" => 11,
        _ => 5, // eternal (e o default do PoB)
    }
}

// "Carved to glorify 9066 new faithful converted by High Templar Dominus"
// -> (9066, "dominus"). Padrões do ModParser (texto em minúsculas).
fn parse_conquest(game: &str, line: &str) -> Option<(i64, String)> {
    let l = line.to_lowercase();
    let patterns: &[(&str, &str)] = if game == "poe2" {
        &[
            ("remembrancing ", " songworthy deeds by the line of "),
            ("glorifying the defilement of ", " souls in tribute to "),
        ]
    } else {
        &[
            ("bathed in the blood of ", " sacrificed in the name of "),
            (
                "carved to glorify ",
                " new faithful converted by high templar ",
            ),
            ("commanded leadership over ", " warriors under "),
            ("commissioned ", " coins to commemorate "),
            ("denoted service of ", " dekhara in the akhara of "),
            ("remembrancing ", " songworthy deeds by the line of "),
            ("subjugating ", " souls in the thrall of "),
            ("binding ", " souls to phylacteries to sustain "),
        ]
    };
    for (prefix, middle) in patterns {
        let Some(rest) = l.strip_prefix(prefix) else {
            continue;
        };
        let Some((num, name)) = rest.split_once(middle) else {
            continue;
        };
        let Ok(num) = num.trim().parse() else {
            continue;
        };
        return Some((num, name.trim().to_string()));
    }
    None
}

fn mod_lines(item: &JsonValue) -> Vec<String> {
    ["explicitMods", "implicitMods"]
        .iter()
        .flat_map(|k| {
            item.get(*k)
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .filter_map(|m| {
            m.as_str().map(str::to_string).or_else(|| {
                m.get("description")
                    .and_then(|d| d.as_str())
                    .map(str::to_string)
            })
        })
        .flat_map(|m| m.split('\n').map(str::to_string).collect::<Vec<_>>())
        .collect()
}

// ---------- Saída ----------

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NodeOverride {
    pub name: String,
    // Linhas finais do node (substituição ou originais + adicionadas).
    pub stats: Vec<String>,
    // Linhas acrescentadas por cima do node original (a UI pinta-as à parte).
    pub added: Vec<String>,
    pub replaced: bool,
    // Ícone do passive de substituição (sprites `legion`), se mudou.
    pub icon: Option<String>,
    pub kind: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct TimelessJewel {
    pub socket: i64,
    pub radius: Option<f64>,
    pub item_name: String,
    pub jewel_type: String,
    pub conqueror: String,
    pub seed: i64,
    pub nodes_changed: usize,
    pub warning: Option<String>,
}

#[derive(Serialize, Clone, Default, Debug)]
pub struct TimelessResult {
    pub jewels: Vec<TimelessJewel>,
    pub overrides: HashMap<i64, NodeOverride>,
    // Tamanhos dos ícones `legion` disponíveis ({key: [w, h]}).
    pub legion_sprites: JsonValue,
    // Mods de raio «Transformed…» (`radius_transform`): jewels com regras,
    // nó → nome da jewel que o transformou, e linhas extra p/ a Calculator.
    pub radius_jewels: Vec<crate::radius_transform::RadiusJewelInfo>,
    pub radius_nodes: HashMap<i64, String>,
    pub radius_extra: Vec<crate::radius_transform::RadiusExtraLines>,
}

// ---------- Dados ----------

struct TreeNode {
    name: String,
    kind: String,
    asc: Option<String>,
    x: f64,
    y: f64,
    stats: Vec<String>,
}

#[derive(Clone)]
struct Legion {
    name: String,
    icon: Option<String>,
    sd: Vec<String>,
    sorted: Vec<String>,
    stats: JsonValue,
}

fn json_list(v: Option<&JsonValue>) -> Vec<JsonValue> {
    match v {
        Some(JsonValue::Array(a)) => a.clone(),
        Some(JsonValue::Object(o)) => {
            let mut items: Vec<(i64, JsonValue)> = o
                .iter()
                .filter_map(|(k, v)| Some((k.parse().ok()?, v.clone())))
                .collect();
            items.sort_by_key(|(k, _)| *k);
            items.into_iter().map(|(_, v)| v).collect()
        }
        _ => Vec::new(),
    }
}

fn legion_from(v: &JsonValue) -> Legion {
    Legion {
        name: v
            .get("dn")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string(),
        icon: v.get("icon").and_then(|x| x.as_str()).map(str::to_string),
        sd: json_list(v.get("sd"))
            .iter()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect(),
        sorted: json_list(v.get("sortedStats"))
            .iter()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect(),
        stats: v.get("stats").cloned().unwrap_or(JsonValue::Null),
    }
}

struct Data {
    nodes: Vec<Legion>,     // legionNodes (0 = idx 1)
    additions: Vec<Legion>, // legionAdditions
    by_id: HashMap<String, usize>,
    node_index: HashMap<i64, (i64, i64)>, // node -> (index, size)
    size: i64,
    size_notable: i64,
    local_to_global: JsonValue,
}

impl Data {
    fn load(conn: &Connection, game: &str) -> Result<Data, String> {
        let mut nodes = Vec::new();
        let mut additions = Vec::new();
        let mut by_id = HashMap::new();
        let mut stmt = conn
            .prepare("SELECT kind, legion_id, data FROM timeless_legion WHERE game = ?1 ORDER BY kind, idx")
            .map_err(|e| format!("dados Timeless em falta (importa-os no Admin): {e}"))?;
        let rows = stmt
            .query_map([game], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (kind, id, data) = row.map_err(|e| e.to_string())?;
            let v: JsonValue = serde_json::from_str(&data).map_err(|e| e.to_string())?;
            if kind == "node" {
                if let Some(id) = id {
                    by_id.insert(id, nodes.len());
                }
                nodes.push(legion_from(&v));
            } else {
                additions.push(legion_from(&v));
            }
        }
        if nodes.is_empty() {
            return Err("dados Timeless em falta — importa-os no Admin (tab Passive Tree, \"Importar Timeless\")".into());
        }
        let mut node_index = HashMap::new();
        let mut stmt = conn
            .prepare("SELECT node_id, idx, size FROM timeless_node_index WHERE game = ?1")
            .map_err(|e| e.to_string())?;
        for row in stmt
            .query_map([game], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?
        {
            let (n, i, s) = row.map_err(|e| e.to_string())?;
            if let Some(i) = i {
                node_index.insert(n, (i, s.unwrap_or(0)));
            }
        }
        let meta = |k: &str| -> Option<JsonValue> {
            conn.query_row(
                "SELECT value FROM timeless_meta WHERE game = ?1 AND key = ?2",
                (game, k),
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
        };
        Ok(Data {
            nodes,
            additions,
            by_id,
            node_index,
            size: meta("size").and_then(|v| v.as_i64()).unwrap_or(0),
            size_notable: meta("sizeNotable").and_then(|v| v.as_i64()).unwrap_or(0),
            local_to_global: meta("localIdToGlobalId").unwrap_or(JsonValue::Null),
        })
    }

    // legionNodes[id + 1 - 337] (Lua 1-based) -> índice 0-based.
    fn replacement(&self, global_id: i64) -> Option<&Legion> {
        let i = global_id - ADDITIONS;
        (i >= 0).then(|| self.nodes.get(i as usize)).flatten()
    }

    fn global_id(&self, jewel_type: usize, local: i64) -> i64 {
        let by_type = match &self.local_to_global {
            JsonValue::Array(a) => a.get(jewel_type - 1),
            JsonValue::Object(o) => o.get(&jewel_type.to_string()),
            _ => None,
        };
        let found = match by_type {
            Some(JsonValue::Object(o)) => o.get(&local.to_string()).and_then(|v| v.as_i64()),
            Some(JsonValue::Array(a)) => a.get(local as usize).and_then(|v| v.as_i64()),
            _ => None,
        };
        found.unwrap_or(local)
    }
}

// Tabelas descomprimidas em memória (Glorious Vanity ~50 MB) — partilhadas
// entre pedidos; carregadas só quando uma personagem tem essa jewel.
#[derive(Default)]
pub struct LutCache(Mutex<HashMap<String, Arc<Vec<u8>>>>);

fn lut(
    cache: &LutCache,
    conn: &Connection,
    game: &str,
    name: &str,
) -> Result<Option<Arc<Vec<u8>>>, String> {
    let key = format!("{game}:{name}");
    if let Some(v) = cache.0.lock().unwrap().get(&key) {
        return Ok(Some(v.clone()));
    }
    let raw: Option<Vec<u8>> = conn
        .query_row(
            "SELECT data FROM timeless_luts WHERE game = ?1 AND name = ?2",
            (game, name),
            |r| r.get(0),
        )
        .optional()
        .unwrap_or(None);
    let Some(raw) = raw else { return Ok(None) };
    let mut out = Vec::new();
    ZlibDecoder::new(&raw[..])
        .read_to_end(&mut out)
        .map_err(|e| format!("{name}: {e}"))?;
    let out = Arc::new(out);
    cache.0.lock().unwrap().insert(key, out.clone());
    Ok(Some(out))
}

// ---------- readLUT (clássicas) ----------

// Resultado em bytes como o PoB devolve: GV = bytes do registo (com ids já
// globais na 1ª metade/1º byte), outras = [id global] (só notables).
fn read_classic(d: &Data, lut: &[u8], seed: i64, node_id: i64, jt: usize) -> Vec<i64> {
    let t = &POE1_TYPES[jt - 1];
    let seed = if jt == 5 { seed / 20 } else { seed };
    let seed_offset = seed - t.seed_min;
    let seed_size = t.seed_max - t.seed_min + 1;
    let Some(&(index, _)) = d.node_index.get(&node_id) else {
        return vec![];
    };
    if jt == 1 {
        // GV: `sizes` (1 byte por node×seed) e depois um bloco por node, por
        // ordem de índice, com os registos de cada seed seguidos.
        let size_offset = (d.size * seed_size) as usize;
        let sizes = &lut[..lut.len().min(size_offset + 1)];
        let mut block = size_offset;
        let mut by_index: Vec<(i64, i64)> = d.node_index.values().copied().collect();
        by_index.sort();
        for (i, s) in &by_index {
            if *i >= index {
                break;
            }
            block += *s as usize;
        }
        let base = (index * seed_size) as usize;
        let mut off = block;
        for k in 0..seed_offset as usize {
            off += *sizes.get(base + k).unwrap_or(&0) as usize;
        }
        let len = *sizes.get(base + seed_offset as usize).unwrap_or(&0) as usize;
        let Some(bytes) = lut.get(off..off + len) else {
            return vec![];
        };
        let mut out: Vec<i64> = bytes.iter().map(|b| *b as i64).collect();
        match len {
            2 | 3 => out[0] = d.global_id(1, out[0]),
            6 | 8 => {
                for v in out.iter_mut().take(len / 2) {
                    *v = d.global_id(1, *v);
                }
            }
            _ => {}
        }
        return out;
    }
    if index <= d.size_notable {
        if let Some(b) = lut.get((index * seed_size + seed_offset) as usize) {
            return vec![d.global_id(jt, *b as i64)];
        }
    }
    vec![]
}

// replaceHelperFunc do PoB: põe o valor rolado no lugar de "(min-max)".
fn num(v: f64) -> String {
    if v.fract() == 0. {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn apply_roll(line: &str, stat_key: &str, m: &JsonValue, value: f64) -> String {
    let mut value = value;
    if m.get("fmt").and_then(|f| f.as_str()) == Some("g") {
        if stat_key.contains("per_minute") {
            value = (value / 60. * 10.).round() / 10.;
        } else if stat_key.contains("permyriad") {
            value /= 100.;
        } else if stat_key.contains("_ms") {
            value /= 1000.;
        }
    }
    let (Some(min), Some(max)) = (
        m.get("min").and_then(|v| v.as_f64()),
        m.get("max").and_then(|v| v.as_f64()),
    ) else {
        return line.to_string();
    };
    if min != max {
        line.replace(&format!("({}-{})", num(min), num(max)), &num(value))
    } else if min != value {
        line.replace(&num(min), &num(value))
    } else {
        line.to_string()
    }
}

// ---------- Abyss (PoE1 tipos 7-11) ----------

struct Component {
    replace: bool,
    id: i64,
    rolls: Vec<i64>,
}

fn u16_at(b: &[u8], o: usize) -> i64 {
    b.get(o).copied().unwrap_or(0) as i64 + b.get(o + 1).copied().unwrap_or(0) as i64 * 256
}

fn skip_modification(b: &[u8], mut o: usize) -> usize {
    let count = b.get(o).copied().unwrap_or(0);
    o += 1;
    for _ in 0..count {
        let stats = b.get(o + 2).copied().unwrap_or(0) as usize;
        o += 3 + stats * 2;
    }
    o
}

fn read_modification(d: &Data, b: &[u8], mut o: usize, jt: usize) -> Vec<Component> {
    let count = b.get(o).copied().unwrap_or(0);
    o += 1;
    let mut out = Vec::new();
    for _ in 0..count {
        let (kind, local, stats) = (
            b.get(o).copied().unwrap_or(0),
            b.get(o + 1).copied().unwrap_or(0) as i64,
            b.get(o + 2).copied().unwrap_or(0),
        );
        o += 3;
        let mut rolls = Vec::new();
        for _ in 0..stats {
            let r = u16_at(b, o);
            rolls.push(if r >= 32768 { r - 65536 } else { r });
            o += 2;
        }
        out.push(Component {
            replace: kind == 1,
            id: d.global_id(jt, local),
            rolls,
        });
    }
    out
}

struct AbyssLut<'a> {
    b: &'a [u8],
    format: [u8; 4],
    seed_min: i64,
    seed_max: i64,
    seed_inc: i64,
    seed_count: i64,
    blocks: HashMap<i64, usize>,
    ascendancies: HashMap<String, usize>,
}

fn parse_abyss(b: &[u8]) -> Option<AbyssLut<'_>> {
    let format: [u8; 4] = b.get(0..4)?.try_into().ok()?;
    let (seed_min, seed_max, seed_inc) = (u16_at(b, 6), u16_at(b, 8), u16_at(b, 10));
    if b.get(4) != Some(&1) || seed_inc == 0 {
        return None;
    }
    let mut lut = AbyssLut {
        b,
        format,
        seed_min,
        seed_max,
        seed_inc,
        seed_count: (seed_max - seed_min) / seed_inc + 1,
        blocks: HashMap::new(),
        ascendancies: HashMap::new(),
    };
    let mut o = 12;
    if &format == b"ABYS" {
        let sockets = *b.get(o)? as usize;
        o += 2;
        let ids: Vec<i64> = (0..sockets).map(|i| u16_at(b, o + i * 2)).collect();
        o += sockets * 2;
        for id in ids {
            lut.blocks.insert(id, o);
            for _ in 0..lut.seed_count {
                let affected = *b.get(o)? as usize;
                o += 1;
                for _ in 0..affected {
                    o = skip_modification(b, o + 2);
                }
            }
        }
    } else if &format == b"ABYN" {
        let n = u16_at(b, o) as usize;
        o += 2;
        let ids: Vec<i64> = (0..n).map(|i| u16_at(b, o + i * 2)).collect();
        o += n * 2;
        for id in ids {
            lut.blocks.insert(id, o);
            for _ in 0..lut.seed_count {
                o = skip_modification(b, o);
            }
        }
        if b.get(o..o + 4)? != b"ASCS" {
            return None;
        }
        o += 4;
        let n = u16_at(b, o) as usize;
        o += 2;
        for _ in 0..n {
            let len = *b.get(o)? as usize;
            let name = String::from_utf8_lossy(b.get(o + 1..o + 1 + len)?).to_string();
            o += len + 1;
            lut.ascendancies.insert(name, o);
            for _ in 0..lut.seed_count {
                o += 1 + *b.get(o)? as usize * 2;
            }
        }
    } else {
        return None;
    }
    Some(lut)
}

impl AbyssLut<'_> {
    fn seed_index(&self, seed: i64) -> Option<usize> {
        let off = seed - self.seed_min;
        (off >= 0 && seed <= self.seed_max && off % self.seed_inc == 0)
            .then_some((off / self.seed_inc) as usize)
    }

    // Avança `seed_index` registos a partir do início do bloco.
    fn record(
        &self,
        mut o: usize,
        seed_index: usize,
        skip: impl Fn(&[u8], usize) -> usize,
    ) -> usize {
        for _ in 0..seed_index {
            o = skip(self.b, o);
        }
        o
    }
}

fn skip_socket_record(b: &[u8], mut o: usize) -> usize {
    let n = b.get(o).copied().unwrap_or(0);
    o += 1;
    for _ in 0..n {
        o = skip_modification(b, o + 2);
    }
    o
}

// readAbyssJewelLUT: tipos 7-10 por socket; 11 (Zorath) pelos nodes do
// caminho alocado socket -> início de classe + 1 node por ascendancy.
fn read_abyss(
    d: &Data,
    lut: &AbyssLut,
    seed: i64,
    socket: i64,
    jt: usize,
    path: &HashSet<i64>,
) -> HashMap<i64, Vec<Component>> {
    let mut out = HashMap::new();
    let Some(si) = lut.seed_index(seed) else {
        return out;
    };
    if (7..=10).contains(&jt) && &lut.format == b"ABYS" {
        let Some(&block) = lut.blocks.get(&socket) else {
            return out;
        };
        let mut o = lut.record(block, si, skip_socket_record);
        let n = lut.b.get(o).copied().unwrap_or(0);
        o += 1;
        for _ in 0..n {
            let node = u16_at(lut.b, o);
            let m = read_modification(d, lut.b, o + 2, jt);
            o = skip_modification(lut.b, o + 2);
            out.insert(node, m);
        }
    } else if jt == 11 && &lut.format == b"ABYN" {
        let read_node = |node: i64| -> Vec<Component> {
            lut.blocks
                .get(&node)
                .map(|&block| {
                    read_modification(d, lut.b, lut.record(block, si, skip_modification), jt)
                })
                .unwrap_or_default()
        };
        for &node in path {
            let m = read_node(node);
            if !m.is_empty() {
                out.insert(node, m);
            }
        }
        for &block in lut.ascendancies.values() {
            let mut o = lut.record(block, si, |b, o| {
                o + 1 + b.get(o).copied().unwrap_or(0) as usize * 2
            });
            let n = lut.b.get(o).copied().unwrap_or(0);
            o += 1;
            for _ in 0..n {
                let node = u16_at(lut.b, o);
                o += 2;
                out.insert(node, read_node(node));
            }
        }
    }
    out
}

// ---------- Aplicação ----------

fn replaced_override(l: &Legion, stats: Vec<String>, kind: &str) -> NodeOverride {
    NodeOverride {
        name: l.name.clone(),
        stats,
        added: vec![],
        replaced: true,
        icon: l.icon.clone(),
        kind: Some(kind.into()),
    }
}

fn stat_mod<'a>(l: &'a Legion, i: usize) -> Option<(&'a str, &'a JsonValue)> {
    let key = l.sorted.get(i)?;
    Some((key.as_str(), l.stats.get(key)?))
}

// Regras do PassiveSpec pra um node no raio de uma jewel clássica (tipos 1-6).
#[allow(clippy::too_many_arguments)]
fn convert_classic(
    d: &Data,
    lut: Option<&[u8]>,
    game: &str,
    node: &TreeNode,
    node_id: i64,
    ctype: &str,
    cid: &str,
    seed: i64,
    jt: usize,
) -> Option<NodeOverride> {
    let kind = node.kind.as_str();
    let attrs = ["Dexterity", "Intelligence", "Strength"];
    let is_attr = attrs.contains(&node.name.as_str());
    let add = |lines: Vec<String>| {
        let mut stats = node.stats.clone();
        stats.extend(lines.iter().cloned());
        Some(NodeOverride {
            name: node.name.clone(),
            stats,
            added: lines,
            replaced: false,
            icon: None,
            kind: None,
        })
    };
    match kind {
        "keystone" => {
            let l = d
                .by_id
                .get(&format!("{ctype}_keystone_{cid}"))
                .map(|&i| &d.nodes[i])?;
            Some(replaced_override(l, l.sd.clone(), "keystone"))
        }
        "notable" if game == "poe1" => {
            let t = &POE1_TYPES[jt - 1];
            let s = if jt == 5 { seed / 20 } else { seed };
            if s < t.seed_min || s > t.seed_max {
                return None;
            }
            let tbl = read_classic(d, lut?, seed, node_id, jt);
            if tbl.is_empty() {
                return None;
            }
            if jt == 1 {
                match tbl.len() {
                    2 | 3 => {
                        let l = d.replacement(tbl[0])?;
                        let stats = l
                            .sd
                            .iter()
                            .enumerate()
                            .map(|(i, line)| match stat_mod(l, i) {
                                Some((k, m)) => {
                                    let idx = m.get("index").and_then(|v| v.as_i64()).unwrap_or(1)
                                        as usize;
                                    tbl.get(idx)
                                        .map(|v| apply_roll(line, k, m, *v as f64))
                                        .unwrap_or_else(|| line.clone())
                                }
                                None => line.clone(),
                            })
                            .collect();
                        Some(replaced_override(l, stats, "notable"))
                    }
                    6 | 8 => {
                        let half = tbl.len() / 2;
                        let bias: i64 = tbl[..half]
                            .iter()
                            .map(|v| if *v <= 21 { 1 } else { -1 })
                            .sum();
                        // legionNodes[77] might / [78] legacy of the vaal (1-based).
                        let base = d.nodes.get(if bias >= 0 { 76 } else { 77 })?;
                        let mut adds: Vec<(i64, i64)> = Vec::new();
                        for i in 0..half {
                            match adds.iter_mut().find(|(id, _)| *id == tbl[i]) {
                                Some(e) => e.1 += tbl[i + half],
                                None => adds.push((tbl[i], tbl[i + half])),
                            }
                        }
                        let mut stats = Vec::new();
                        for (id, val) in adds {
                            let Some(a) = d.additions.get(id as usize) else {
                                continue;
                            };
                            for line in &a.sd {
                                let mut line = line.clone();
                                for (k, m) in a.stats.as_object().into_iter().flatten() {
                                    line = apply_roll(&line, k, m, val as f64);
                                }
                                stats.push(line);
                            }
                        }
                        Some(replaced_override(base, stats, "notable"))
                    }
                    _ => None,
                }
            } else {
                let mut result: Option<NodeOverride> = None;
                for id in tbl {
                    if id >= ADDITIONS {
                        let l = d.replacement(id)?;
                        result = Some(replaced_override(l, l.sd.clone(), "notable"));
                    } else if let Some(a) = d.additions.get(id as usize) {
                        let mut o = result.take().unwrap_or(NodeOverride {
                            name: node.name.clone(),
                            stats: node.stats.clone(),
                            added: vec![],
                            replaced: false,
                            icon: None,
                            kind: None,
                        });
                        o.stats.extend(a.sd.iter().cloned());
                        o.added.extend(a.sd.iter().cloned());
                        result = Some(o);
                    }
                }
                result
            }
        }
        "normal" | "attribute" => match ctype {
            "vaal" if game == "poe1" => {
                let tbl = read_classic(d, lut?, seed, node_id, 1);
                let l = d.replacement(*tbl.first()?)?;
                let roll = *tbl.get(1)? as f64;
                let stats =
                    l.sd.iter()
                        .enumerate()
                        .map(|(i, line)| {
                            stat_mod(l, i)
                                .map(|(k, m)| apply_roll(line, k, m, roll))
                                .unwrap_or_else(|| line.clone())
                        })
                        .collect();
                Some(replaced_override(l, stats, "normal"))
            }
            "karui" => add(vec![format!(
                "+{} to Strength",
                if is_attr { 2 } else { 4 }
            )]),
            "maraketh" => add(vec![format!(
                "+{} to Dexterity",
                if is_attr { 2 } else { 4 }
            )]),
            "kalguur" if game == "poe1" => add(vec![format!(
                "{}% increased Ward",
                if is_attr { 1 } else { 2 }
            )]),
            "templar" => {
                if is_attr {
                    let l = d.nodes.get(90)?; // templar_devotion_node
                    Some(replaced_override(l, l.sd.clone(), "normal"))
                } else {
                    add(vec!["+5 to Devotion".into()])
                }
            }
            "eternal" => {
                let l = d.nodes.get(109)?; // eternal_small_blank
                Some(replaced_override(l, l.sd.clone(), "normal"))
            }
            "abyss" if game == "poe2" => {
                if is_attr {
                    add(vec!["+3 to Tribute".into()])
                } else {
                    let l = d.nodes.get(200)?; // abyss_small_tribute
                    Some(replaced_override(l, l.sd.clone(), "normal"))
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn convert_abyss(d: &Data, node: &TreeNode, comps: &[Component]) -> Option<NodeOverride> {
    let mut o = NodeOverride {
        name: node.name.clone(),
        stats: node.stats.clone(),
        added: vec![],
        replaced: false,
        icon: None,
        kind: None,
    };
    let mut any = false;
    for c in comps {
        let (changed, replaces) = if c.replace {
            (d.replacement(c.id), true)
        } else {
            (d.additions.get(c.id as usize), false)
        };
        let Some(l) = changed else { continue };
        any = true;
        let lines: Vec<String> =
            l.sd.iter()
                .map(|line| {
                    let mut line = line.clone();
                    for (k, m) in l.stats.as_object().into_iter().flatten() {
                        let idx = m.get("index").and_then(|v| v.as_i64()).unwrap_or(1) as usize;
                        if let Some(r) = c.rolls.get(idx.saturating_sub(1)) {
                            line = apply_roll(&line, k, m, *r as f64);
                        }
                    }
                    line
                })
                .collect();
        if replaces {
            o = NodeOverride {
                name: l.name.clone(),
                stats: lines,
                added: vec![],
                replaced: true,
                icon: l.icon.clone(),
                kind: None,
            };
        } else {
            o.stats.extend(lines.iter().cloned());
            o.added.extend(lines);
        }
    }
    any.then_some(o)
}

// ---------- Entrada ----------

pub fn compute(
    conn: &Connection,
    cache: &LutCache,
    game: &str,
    version: &str,
    character: &JsonValue,
) -> Result<TimelessResult, String> {
    let mut result = compute_conquest(conn, cache, game, version, character)?;
    // Pós-passo: mods de raio «Transformed…» por cima do Timeless (ou das
    // stats originais). Falha aqui não deve partir o Timeless.
    if let Err(e) = crate::radius_transform::apply(conn, game, version, character, &mut result) {
        eprintln!("[radius_transform] {e}");
    }
    Ok(result)
}

/// Só Timeless (conquista por seed), sem os mods de raio.
fn compute_conquest(
    conn: &Connection,
    cache: &LutCache,
    game: &str,
    version: &str,
    character: &JsonValue,
) -> Result<TimelessResult, String> {
    let mut result = TimelessResult::default();
    let passives = &character["passives"];
    let allocated: HashSet<i64> = json_list(passives.get("hashes"))
        .iter()
        .filter_map(|v| v.as_i64())
        .collect();

    // Jewels com conquistador no texto.
    let mut found = Vec::new();
    for item in character
        .get("jewels")
        .and_then(|j| j.as_array())
        .into_iter()
        .flatten()
    {
        for line in mod_lines(item) {
            if let Some((seed, name)) = parse_conquest(game, &line) {
                found.push((item, seed, name));
                break;
            }
        }
    }
    if found.is_empty() {
        return Ok(result);
    }

    let slots: Vec<i64> = conn
        .query_row(
            "SELECT jewel_slots FROM passive_tree_versions WHERE game = ?1 AND tree_version = ?2",
            (game, version),
            |r| r.get::<_, Option<String>>(0),
        )
        .map_err(|e| e.to_string())?
        .and_then(|s| serde_json::from_str::<JsonValue>(&s).ok())
        .map(|v| {
            json_list(Some(&v))
                .iter()
                .filter_map(|x| x.as_i64())
                .collect()
        })
        .unwrap_or_default();

    let mut tree: HashMap<i64, TreeNode> = HashMap::new();
    let mut stmt = conn
        .prepare(
            r#"SELECT n.node_id, n.name, n.node_type, n.ascendancy_name, l.x, l.y,
                      (SELECT json_group_array(text) FROM (SELECT text FROM passive_node_stats WHERE node_ref = n.id ORDER BY line_index))
               FROM passive_nodes n JOIN tree_layout_nodes l ON l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id
               WHERE n.game = ?1 AND n.tree_version = ?2"#,
        )
        .map_err(|e| e.to_string())?;
    for row in stmt
        .query_map((game, version), |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, String>(6)?,
            ))
        })
        .map_err(|e| e.to_string())?
    {
        let (id, name, kind, asc, x, y, stats) = row.map_err(|e| e.to_string())?;
        let stats: Vec<String> = serde_json::from_str(&stats).unwrap_or_default();
        tree.insert(
            id,
            TreeNode {
                name,
                kind,
                asc,
                x,
                y,
                stats,
            },
        );
    }

    let data = Data::load(conn, game)?;

    for (item, seed, cname) in found {
        let x = item.get("x").and_then(|v| v.as_i64()).unwrap_or(-1);
        let socket = slots.get(x as usize).copied().unwrap_or(-1);
        let radius = passives["jewel_data"][x.to_string()]["radius"].as_f64();
        let item_name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let mut jewel = TimelessJewel {
            socket,
            radius,
            item_name: item_name.clone(),
            jewel_type: String::new(),
            // Nome como aparece no jogo ("Dominus").
            conqueror: cname
                .split(' ')
                .map(|w| {
                    let mut c = w.chars();
                    c.next()
                        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" "),
            seed,
            nodes_changed: 0,
            warning: None,
        };
        let Some((ctype, cid)) = conqueror(game, &cname) else {
            jewel.warning = Some(format!("conquistador desconhecido: {cname}"));
            result.jewels.push(jewel);
            continue;
        };
        let jt = jewel_type_index(ctype);
        jewel.jewel_type = if game == "poe2" {
            item_name.clone()
        } else {
            POE1_TYPES[jt - 1].name.to_string()
        };
        let Some(sock) = tree.get(&socket) else {
            jewel.warning = Some("socket não encontrado na árvore".into());
            result.jewels.push(jewel);
            continue;
        };

        let lut_bytes = if game == "poe1" {
            lut(cache, conn, game, POE1_TYPES[jt - 1].lut)?
        } else {
            None
        };
        if game == "poe1" && lut_bytes.is_none() {
            jewel.warning = Some("tabela desta jewel indisponível (dados offline ou não importados) — só keystones/smalls convertidos".into());
        } else if game == "poe2" {
            jewel.warning =
                Some("PoE2: o PoB2 ainda não tem dados por seed — notables por converter".into());
        }

        let mut changed = 0;
        if game == "poe1" && jt >= 7 {
            let Some(bytes) = lut_bytes.as_deref() else {
                result.jewels.push(jewel);
                continue;
            };
            let Some(abyss) = parse_abyss(bytes) else {
                jewel.warning = Some("tabela Abyss inválida".into());
                result.jewels.push(jewel);
                continue;
            };
            let path = if jt == 11 {
                path_to_class_start(conn, game, version, socket, &allocated, &tree)?
            } else {
                HashSet::new()
            };
            for (node_id, comps) in read_abyss(&data, &abyss, seed, socket, jt, &path) {
                let Some(node) = tree.get(&node_id) else {
                    continue;
                };
                if node.kind == "mastery" {
                    continue;
                }
                if let Some(o) = convert_abyss(&data, node, &comps) {
                    result.overrides.insert(node_id, o);
                    changed += 1;
                }
            }
        } else {
            let r2 = radius.unwrap_or(1800.).powi(2);
            for (&node_id, node) in &tree {
                if node.asc.is_some()
                    || matches!(
                        node.kind.as_str(),
                        "class_start" | "jewel_socket" | "mastery" | "ascendancy_start"
                    )
                {
                    continue;
                }
                if (node.x - sock.x).powi(2) + (node.y - sock.y).powi(2) > r2 {
                    continue;
                }
                if let Some(o) = convert_classic(
                    &data,
                    lut_bytes.as_deref().map(|v| v.as_slice()),
                    game,
                    node,
                    node_id,
                    ctype,
                    cid,
                    seed,
                    jt,
                ) {
                    result.overrides.insert(node_id, o);
                    changed += 1;
                }
            }
        }
        jewel.nodes_changed = changed;
        result.jewels.push(jewel);
    }

    let mut stmt = conn
        .prepare("SELECT key, w, h FROM tree_sprites WHERE game = ?1 AND tree_version = 'legion'")
        .map_err(|e| e.to_string())?;
    let mut sizes = serde_json::Map::new();
    for row in stmt
        .query_map([game], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?
    {
        let (k, w, h) = row.map_err(|e| e.to_string())?;
        sizes.insert(k, serde_json::json!([w, h]));
    }
    result.legion_sprites = JsonValue::Object(sizes);
    Ok(result)
}

// Zorath: caminho mais curto (pelos nodes alocados) do socket ao início de
// classe — `GetShortestPathToClassStart` do PoB. BFS nas ligações da árvore.
fn path_to_class_start(
    conn: &Connection,
    game: &str,
    version: &str,
    socket: i64,
    allocated: &HashSet<i64>,
    tree: &HashMap<i64, TreeNode>,
) -> Result<HashSet<i64>, String> {
    let mut adj: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut stmt = conn
        .prepare("SELECT from_node, to_node FROM passive_node_connections WHERE game = ?1 AND tree_version = ?2")
        .map_err(|e| e.to_string())?;
    for row in stmt
        .query_map((game, version), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })
        .map_err(|e| e.to_string())?
    {
        let (a, b) = row.map_err(|e| e.to_string())?;
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    let mut prev: HashMap<i64, i64> = HashMap::new();
    let mut queue = VecDeque::from([socket]);
    let mut seen = HashSet::from([socket]);
    while let Some(n) = queue.pop_front() {
        if tree
            .get(&n)
            .map(|t| t.kind == "class_start")
            .unwrap_or(false)
        {
            let mut path = HashSet::new();
            let mut cur = n;
            while let Some(&p) = prev.get(&cur) {
                path.insert(cur);
                cur = p;
            }
            path.insert(socket);
            path.retain(|id| {
                tree.get(id)
                    .map(|t| t.kind != "class_start")
                    .unwrap_or(false)
            });
            return Ok(path);
        }
        for &m in adj.get(&n).into_iter().flatten() {
            let ok = allocated.contains(&m)
                || tree
                    .get(&m)
                    .map(|t| t.kind == "class_start")
                    .unwrap_or(false);
            if ok && seen.insert(m) {
                prev.insert(m, n);
                queue.push_back(m);
            }
        }
    }
    Ok(HashSet::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_jewel_text() {
        assert_eq!(
            parse_conquest(
                "poe1",
                "Carved to glorify 9066 new faithful converted by High Templar Dominus"
            ),
            Some((9066, "dominus".into()))
        );
        assert_eq!(
            parse_conquest(
                "poe1",
                "Bathed in the blood of 3456 sacrificed in the name of Xibaqua"
            ),
            Some((3456, "xibaqua".into()))
        );
        assert_eq!(
            parse_conquest(
                "poe2",
                "Remembrancing 1234 songworthy deeds by the line of Vorana"
            ),
            Some((1234, "vorana".into()))
        );
        assert_eq!(conqueror("poe1", "dominus"), Some(("templar", "2")));
        assert_eq!(jewel_type_index("templar"), 4);
    }

    // Personagem real contra uma BD tipo Admin (árvore + Timeless com
    // tabelas). Só corre com TIMELESS_TEST_DB e TIMELESS_TEST_CHAR (JSON do
    // objeto `character`) — ambos gerados à mão, ver SPEC.
    #[test]
    #[ignore]
    fn converts_real_character() {
        let (Ok(db), Ok(ch)) = (
            std::env::var("TIMELESS_TEST_DB"),
            std::env::var("TIMELESS_TEST_CHAR"),
        ) else {
            return;
        };
        let conn = Connection::open(db).unwrap();
        let ch: JsonValue = serde_json::from_str(&std::fs::read_to_string(ch).unwrap()).unwrap();
        let r = compute(&conn, &LutCache::default(), "poe1", "3_29", &ch).unwrap();
        for j in &r.jewels {
            println!("{j:?}");
        }
        let mut o: Vec<_> = r.overrides.iter().collect();
        o.sort_by_key(|(k, _)| **k);
        for (k, v) in o {
            println!("{k}: {} {:?} +{:?} {:?}", v.name, v.stats, v.added, v.icon);
        }
        if let Ok(out) = std::env::var("TIMELESS_TEST_OUT") {
            std::fs::write(out, serde_json::to_string(&r).unwrap()).unwrap();
        }
        assert!(
            r.jewels.iter().all(|j| j.warning.is_none()),
            "{:?}",
            r.jewels
        );
        assert!(!r.overrides.is_empty());
    }

    /// Keystone + small Undying Hate (PoE2) contra `timeless_legion` na BD.
    /// Corre se `GAMEDATA_DB` apontar a um gamedata com legion poe2.
    #[test]
    fn poe2_undying_hate_keystone_and_small() {
        let path = std::env::var("GAMEDATA_DB").unwrap_or_else(|_| {
            // Caminhos típicos no monorepo / pack.
            for p in [
                "../src-tauri/resources/gamedata.db",
                "src-tauri/resources/gamedata.db",
            ] {
                if std::path::Path::new(p).exists() {
                    return p.to_string();
                }
            }
            String::new()
        });
        if path.is_empty() || !std::path::Path::new(&path).exists() {
            eprintln!("skip: sem gamedata.db");
            return;
        }
        let conn = Connection::open(&path).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT count(*) FROM timeless_legion WHERE game='poe2'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if n == 0 {
            eprintln!("skip: sem timeless_legion poe2");
            return;
        }
        let data = Data::load(&conn, "poe2").unwrap();
        // Amanamu keystone
        let ks = data
            .by_id
            .get("abyss_keystone_1")
            .map(|&i| &data.nodes[i])
            .expect("abyss_keystone_1");
        assert_eq!(ks.name, "Sacrifice of Flesh");
        // small tribute @ idx 201 → nodes[200]
        let small = data.nodes.get(200).expect("abyss_small_tribute idx");
        assert!(
            small.name == "Tribute" || small.sd.iter().any(|s| s.contains("Tribute")),
            "{:?} {:?}",
            small.name,
            small.sd
        );
        // convert_classic path: attribute → +3 Tribute
        let attr = TreeNode {
            name: "Strength".into(),
            kind: "normal".into(),
            asc: None,
            x: 0.0,
            y: 0.0,
            stats: vec!["+10 to Strength".into()],
        };
        let o = convert_classic(&data, None, "poe2", &attr, 1, "abyss", "1", 100, 2)
            .expect("attr tribute");
        assert!(o.added.iter().any(|s| s.contains("+3 to Tribute")), "{:?}", o);
        let plain = TreeNode {
            name: "Some Small".into(),
            kind: "normal".into(),
            asc: None,
            x: 0.0,
            y: 0.0,
            stats: vec!["1% increased Damage".into()],
        };
        let o2 = convert_classic(&data, None, "poe2", &plain, 2, "abyss", "1", 100, 2)
            .expect("small tribute replace");
        assert!(o2.replaced);
        assert_eq!(o2.name, small.name);
    }

    #[test]
    fn rolls_like_pob() {
        let m = serde_json::json!({"fmt": "d", "min": 7, "max": 12, "index": 1});
        assert_eq!(
            apply_roll("(7-12)% increased Fire Damage", "fire_damage_+%", &m, 10.),
            "10% increased Fire Damage"
        );
        let g = serde_json::json!({"fmt": "g", "min": 60, "max": 120, "index": 1});
        // fmt "g" + per_minute: o valor guardado é por minuto (90 -> 1.5/s).
        assert_eq!(
            apply_roll(
                "Regenerate (60-120) Life per second",
                "life_regeneration_rate_per_minute",
                &g,
                90.
            ),
            "Regenerate 1.5 Life per second"
        );
    }
}
