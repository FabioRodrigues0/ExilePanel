//! Grafo da árvore passiva: caminho a alocar (`add_path`) e dependentes a
//! remover (`remove_dependents`). Semântica igual a `passive-tree-view.js`
//! (~L621–694). Sem GPUI nem BD.

use std::collections::{HashMap, HashSet, VecDeque};

/// Metadados mínimos dum nó p/ o grafo (ids = `node_id` PoB / i64).
#[derive(Clone, Debug)]
pub struct NodeMeta {
    pub node_type: String,
    pub asc: Option<String>,
    /// Índice de classe em `class_start` (PoE1), se `node_type == class_start`.
    pub class_start_idx: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct TreeGraph {
    pub adj: HashMap<i64, Vec<i64>>,
    pub meta: HashMap<i64, NodeMeta>,
}

impl TreeGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_node(&mut self, id: i64, meta: NodeMeta) {
        self.meta.entry(id).or_insert(meta);
        self.adj.entry(id).or_default();
    }

    pub fn add_edge(&mut self, a: i64, b: i64) {
        self.adj.entry(a).or_default().push(b);
        self.adj.entry(b).or_default().push(a);
    }

    /// Constrói a partir da árvore do `gamedata` (ids PoB).
    pub fn from_passive_tree(tree: &crate::gamedata::PassiveTree) -> Self {
        let mut g = Self::new();
        for n in &tree.nodes {
            let class_start_idx = n
                .class_start
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_i64());
            g.add_node(
                n.id,
                NodeMeta {
                    node_type: n.node_type.clone(),
                    asc: n.asc.clone(),
                    class_start_idx,
                },
            );
        }
        for e in &tree.edges {
            g.add_edge(e.a, e.b);
        }
        g
    }
}

fn is_blocked(meta: &NodeMeta) -> bool {
    matches!(meta.node_type.as_str(), "proxy" | "only_image")
}

fn is_gate(meta: &NodeMeta) -> bool {
    meta.asc.is_some()
        || matches!(
            meta.node_type.as_str(),
            "class_start" | "ascendancy_start"
        )
}

/// Nó de início: `class_start` com vizinho alocado; senão o da classe da personagem.
pub fn find_start(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    class_index: Option<i64>,
) -> Option<i64> {
    let mut fallback = None;
    for (&id, meta) in &g.meta {
        if meta.node_type != "class_start" {
            continue;
        }
        if g.adj
            .get(&id)
            .into_iter()
            .flatten()
            .any(|nb| allocated.contains(nb))
        {
            return Some(id);
        }
        if class_index.is_some() && meta.class_start_idx == class_index {
            fallback = Some(id);
        }
    }
    fallback
}

/// Caminho de nós **não alocados** até ao 1º alocado (inclui `id`).
/// Se já alocado → `[id]`. Se sem caminho → `[id]`.
/// Leap nodes (From Nothing / Controlled Metamorphosis): só `[id]` —
/// PoB2 `AllocNode` não aloca o caminho intermédio.
pub fn add_path(g: &TreeGraph, allocated: &HashSet<i64>, id: i64) -> Vec<i64> {
    add_path_ex(g, allocated, id, &HashSet::new())
}

/// Como [`add_path`], com `leap_nodes` (alocáveis sem ligação).
pub fn add_path_ex(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    id: i64,
    leap_nodes: &HashSet<i64>,
) -> Vec<i64> {
    if allocated.contains(&id) {
        return vec![id];
    }
    if leap_nodes.contains(&id) {
        return vec![id];
    }
    let mut prev: HashMap<i64, Option<i64>> = HashMap::new();
    prev.insert(id, None);
    let mut queue = VecDeque::new();
    queue.push_back(id);
    let mut target: Option<i64> = None;

    'bfs: while let Some(cur) = queue.pop_front() {
        let Some(nbs) = g.adj.get(&cur) else {
            continue;
        };
        for &nb in nbs {
            if prev.contains_key(&nb) {
                continue;
            }
            let Some(meta) = g.meta.get(&nb) else {
                continue;
            };
            if is_blocked(meta) {
                continue;
            }
            if is_gate(meta) && !allocated.contains(&nb) {
                continue;
            }
            prev.insert(nb, Some(cur));
            if allocated.contains(&nb) {
                target = Some(nb);
                break 'bfs;
            }
            queue.push_back(nb);
        }
    }

    let Some(t) = target else {
        return vec![id];
    };
    let mut path = Vec::new();
    let mut cur = prev.get(&t).copied().flatten();
    while let Some(c) = cur {
        path.push(c);
        cur = prev.get(&c).copied().flatten();
    }
    path
}

/// Nós que ficam desligados se tirares `id` (inclui `id`).
/// Folha / sem âncora → `[id]`. Não remove o `start`.
/// Leap nodes alocados são **raízes** (não órfãos). Escolha PoB2: um leap
/// node NÃO ancora vizinhos — só se mantém a si; nós só ligados a leaps
/// (sem caminho ao start) são órfãos.
pub fn remove_dependents(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    start: Option<i64>,
    id: i64,
) -> Vec<i64> {
    remove_dependents_ex(g, allocated, start, id, &HashSet::new())
}

/// Como [`remove_dependents`], com `leap_nodes` âncora.
pub fn remove_dependents_ex(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    start: Option<i64>,
    id: i64,
    leap_nodes: &HashSet<i64>,
) -> Vec<i64> {
    if Some(id) == start || !allocated.contains(&id) {
        return vec![id];
    }

    // 1. Componente alocado que contém o nó.
    let mut in_comp = HashSet::new();
    in_comp.insert(id);
    let mut q = VecDeque::new();
    q.push_back(id);
    while let Some(cur) = q.pop_front() {
        for &nb in g.adj.get(&cur).into_iter().flatten() {
            if allocated.contains(&nb) && in_comp.insert(nb) {
                q.push_back(nb);
            }
        }
    }

    // 2. Tira o nó; sub-componentes do resto.
    let mut comp: HashMap<i64, usize> = HashMap::new();
    let mut ci = 0usize;
    for &s in &in_comp {
        if s == id || comp.contains_key(&s) {
            continue;
        }
        let mut qq = VecDeque::new();
        qq.push_back(s);
        comp.insert(s, ci);
        while let Some(cur) = qq.pop_front() {
            for &nb in g.adj.get(&cur).into_iter().flatten() {
                if nb != id && in_comp.contains(&nb) && !comp.contains_key(&nb) {
                    comp.insert(nb, ci);
                    qq.push_back(nb);
                }
            }
        }
        ci += 1;
    }
    if ci <= 1 {
        return vec![id];
    }

    let mut sizes = vec![0usize; ci];
    for &c in comp.values() {
        sizes[c] += 1;
    }
    let mut keep = sizes
        .iter()
        .enumerate()
        .max_by_key(|(_, s)| *s)
        .map(|(i, _)| i)
        .unwrap_or(0);
    if let Some(st) = start {
        if let Some(&c) = comp.get(&st) {
            keep = c;
        }
    }

    let mut dep = vec![id];
    for (&node, &c) in &comp {
        if c != keep {
            // Leap nodes são raízes próprias — não órfãos.
            if leap_nodes.contains(&node) {
                continue;
            }
            dep.push(node);
        }
    }
    dep
}

/// Após o conjunto `leap_nodes` encolher (socket/jewel removido): nós
/// alocados que já não têm caminho ao `start` e não estão em `leap_nodes`.
pub fn prune_unreachable(
    g: &TreeGraph,
    allocated: &HashSet<i64>,
    start: Option<i64>,
    leap_nodes: &HashSet<i64>,
) -> Vec<i64> {
    // Reachable from start through allocated edges.
    let mut reach = HashSet::new();
    if let Some(s) = start {
        if allocated.contains(&s) || g.meta.contains_key(&s) {
            let mut q = VecDeque::new();
            // Start conta mesmo se não estiver em allocated (class_start).
            reach.insert(s);
            q.push_back(s);
            while let Some(cur) = q.pop_front() {
                for &nb in g.adj.get(&cur).into_iter().flatten() {
                    if allocated.contains(&nb) && reach.insert(nb) {
                        q.push_back(nb);
                    }
                }
            }
        }
    }
    let mut orphan = Vec::new();
    for &id in allocated {
        if Some(id) == start {
            continue;
        }
        if leap_nodes.contains(&id) {
            continue;
        }
        if reach.contains(&id) {
            continue;
        }
        orphan.push(id);
    }
    orphan
}

/// Nó que gasta um ponto de passiva (exclui starts / mastery / proxy).
pub fn costs_point(meta: &NodeMeta) -> bool {
    !matches!(
        meta.node_type.as_str(),
        "class_start" | "ascendancy_start" | "mastery" | "proxy" | "only_image"
    )
}

/// Contagem de pontos usados: `(árvore principal, ascendancy)`.
/// Ascendancy = nós com `asc` que custam ponto; o resto que custa → main.
pub fn count_points(g: &TreeGraph, allocated: &HashSet<i64>) -> (usize, usize) {
    let mut main = 0usize;
    let mut asc = 0usize;
    for &id in allocated {
        let Some(meta) = g.meta.get(&id) else {
            continue;
        };
        if !costs_point(meta) {
            continue;
        }
        if meta.asc.is_some() {
            asc += 1;
        } else {
            main += 1;
        }
    }
    (main, asc)
}

/// Pontos disponíveis na árvore principal (PoE2): 1 por nível.
/// PoB2 `PassiveSpec.lua` não expõe fórmula fiável aparte; PoE2 = `level`.
pub fn available_main_points(level: Option<u64>) -> Option<usize> {
    level.map(|l| l as usize)
}

/// Cap de pontos de ascendancy (PoE1/PoE2).
pub const ASCENDANCY_POINT_CAP: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(ty: &str) -> NodeMeta {
        NodeMeta {
            node_type: ty.into(),
            asc: None,
            class_start_idx: None,
        }
    }

    fn meta_asc(ty: &str, asc: &str) -> NodeMeta {
        NodeMeta {
            node_type: ty.into(),
            asc: Some(asc.into()),
            class_start_idx: None,
        }
    }

    fn meta_start(idx: i64) -> NodeMeta {
        NodeMeta {
            node_type: "class_start".into(),
            asc: None,
            class_start_idx: Some(idx),
        }
    }

    /// start(0) — a(1) — b(2) — c(3); alocado só a.
    fn line_graph() -> (TreeGraph, HashSet<i64>) {
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_node(3, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 2);
        g.add_edge(2, 3);
        let mut alloc = HashSet::new();
        alloc.insert(1);
        (g, alloc)
    }

    #[test]
    fn add_path_shortest() {
        let (g, alloc) = line_graph();
        let mut p = add_path(&g, &alloc, 3);
        p.sort();
        // Do 1º alocado (1) até ao nó: 2 e 3 (ordem BFS = do alvo para trás).
        assert_eq!(p, vec![2, 3]);
    }

    #[test]
    fn add_path_picks_shorter_of_two() {
        // start(0)—a(1)—target(9)
        //         └—b(2)—c(3)—target(9)  (mais longo)
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_node(3, meta("normal"));
        g.add_node(9, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 9);
        g.add_edge(0, 2);
        g.add_edge(2, 3);
        g.add_edge(3, 9);
        let alloc: HashSet<i64> = [1, 2, 3].into_iter().collect();
        // A partir de 1 (alocado) o caminho curto é só [9].
        assert_eq!(add_path(&g, &alloc, 9), vec![9]);
        // Sem 1: caminho curto via 1 não existe; via 2–3 → [9] ainda (3 alocado).
        let alloc2: HashSet<i64> = [2, 3].into_iter().collect();
        assert_eq!(add_path(&g, &alloc2, 9), vec![9]);
        // Só start vizinho 1 alocado vs caminho longo — alocado só {1}:
        let alloc3: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(add_path(&g, &alloc3, 9), vec![9]);
        // Só {2}: caminho = [3,9] (mais curto até alocado).
        let alloc4: HashSet<i64> = [2].into_iter().collect();
        let mut p = add_path(&g, &alloc4, 9);
        p.sort();
        assert_eq!(p, vec![3, 9]);
    }

    #[test]
    fn add_path_hidden_ascendancy_blocked() {
        // 1 — asc(2) — 3; 2 não alocado → sem atravessar → [3]
        let mut g = TreeGraph::new();
        g.add_node(1, meta("normal"));
        g.add_node(2, meta_asc("notable", "Hidden"));
        g.add_node(3, meta("normal"));
        g.add_edge(1, 2);
        g.add_edge(2, 3);
        let alloc: HashSet<i64> = [1].into_iter().collect();
        assert_eq!(add_path(&g, &alloc, 3), vec![3]);
    }

    #[test]
    fn remove_middle_keeps_cycle_other_branch() {
        // start(0)—a(1)—mid(2)—b(3)
        //              └———————┘  (ciclo 1-2-3-1)
        // Tirar mid(2): b(3) continua ligado via a(1).
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_node(3, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 2);
        g.add_edge(2, 3);
        g.add_edge(3, 1);
        let alloc: HashSet<i64> = [1, 2, 3].into_iter().collect();
        let start = find_start(&g, &alloc, Some(0));
        assert_eq!(remove_dependents(&g, &alloc, start, 2), vec![2]);
    }

    #[test]
    fn count_points_main_and_asc() {
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("mastery")); // grátis
        g.add_node(10, meta_asc("ascendancy_start", "Hiero"));
        g.add_node(11, meta_asc("notable", "Hiero"));
        let alloc: HashSet<i64> = [0, 1, 2, 10, 11].into_iter().collect();
        assert_eq!(count_points(&g, &alloc), (1, 1));
        assert_eq!(available_main_points(Some(90)), Some(90));
        assert_eq!(available_main_points(None), None);
    }

    #[test]
    fn add_path_already_allocated() {
        let (g, alloc) = line_graph();
        assert_eq!(add_path(&g, &alloc, 1), vec![1]);
    }

    #[test]
    fn add_path_skips_unalloc_ascendancy() {
        let mut g = TreeGraph::new();
        g.add_node(1, meta("normal"));
        g.add_node(2, meta_asc("notable", "Hierophant"));
        g.add_node(3, meta("normal"));
        g.add_edge(1, 2);
        g.add_edge(2, 3);
        let mut alloc = HashSet::new();
        alloc.insert(1);
        // Sem atravessar ascendancy não alocada → sem caminho → [3].
        assert_eq!(add_path(&g, &alloc, 3), vec![3]);
        // Com a ascendancy alocada, passa.
        alloc.insert(2);
        assert_eq!(add_path(&g, &alloc, 3), vec![3]);
    }

    #[test]
    fn add_path_skips_unalloc_class_start() {
        let mut g = TreeGraph::new();
        g.add_node(10, meta_start(1)); // outra classe
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_edge(10, 1);
        g.add_edge(1, 2);
        let mut alloc = HashSet::new();
        alloc.insert(1);
        // class_start não alocado é gate — BFS a partir de 2 chega a 1 (alocado).
        assert_eq!(add_path(&g, &alloc, 2), vec![2]);
    }

    #[test]
    fn remove_leaf_only_self() {
        let (g, mut alloc) = line_graph();
        alloc.insert(2);
        alloc.insert(3);
        let start = find_start(&g, &alloc, Some(0));
        assert_eq!(remove_dependents(&g, &alloc, start, 3), vec![3]);
    }

    #[test]
    fn remove_anchor_two_branches() {
        // start(0)—hub(1)—a(2)
        //              └—b(3)
        // start não está em `allocated` (como no jogo); com ramos do mesmo
        // tamanho o JS fica com o maior (empate → 1º) — um ramo "keep".
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("notable"));
        g.add_node(3, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 2);
        g.add_edge(1, 3);
        let alloc: HashSet<i64> = [1, 2, 3].into_iter().collect();
        let start = find_start(&g, &alloc, Some(0));
        assert_eq!(start, Some(0));
        let dep = remove_dependents(&g, &alloc, start, 1);
        assert!(dep.contains(&1));
        assert!(dep.len() >= 2); // hub + pelo menos um ramo órfão
    }

    #[test]
    fn remove_keeps_start_side() {
        // start(0)—a(1)—mid(4)—hub(2)—b(3)  → lado do start é maior
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(4, meta("normal"));
        g.add_node(2, meta("normal"));
        g.add_node(3, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 4);
        g.add_edge(4, 2);
        g.add_edge(2, 3);
        let alloc: HashSet<i64> = [1, 4, 2, 3].into_iter().collect();
        let start = find_start(&g, &alloc, Some(0));
        let mut dep = remove_dependents(&g, &alloc, start, 2);
        dep.sort();
        // Mantém {1,4} (maior / lado start); b(3) é dependente.
        assert_eq!(dep, vec![2, 3]);
    }

    #[test]
    fn separate_ascendancy_component_ignored() {
        // main: start(0)—a(1); asc: s(10)—x(11) ambos alocados
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(10, meta_asc("ascendancy_start", "Hiero"));
        g.add_node(11, meta_asc("notable", "Hiero"));
        g.add_edge(0, 1);
        g.add_edge(10, 11);
        let alloc: HashSet<i64> = [1, 10, 11].into_iter().collect();
        let start = find_start(&g, &alloc, Some(0));
        // Remover 1 (folha main) não puxa a ascendancy.
        assert_eq!(remove_dependents(&g, &alloc, start, 1), vec![1]);
    }

    #[test]
    fn find_start_by_neighbor() {
        let (g, alloc) = line_graph();
        assert_eq!(find_start(&g, &alloc, None), Some(0));
    }

    #[test]
    fn leap_add_path_only_target() {
        let (g, alloc) = line_graph();
        let leap: HashSet<i64> = [3].into_iter().collect();
        // Sem leap: caminho 2+3. Com leap: só 3.
        let mut normal = add_path(&g, &alloc, 3);
        normal.sort();
        assert_eq!(normal, vec![2, 3]);
        assert_eq!(add_path_ex(&g, &alloc, 3, &leap), vec![3]);
    }

    #[test]
    fn leap_node_not_orphan_when_hub_removed() {
        // start(0)—hub(1)—a(2)
        //              └—b(3)
        //              └—leap(9)
        // Remover hub: a/b órfãos; leap fica (raiz).
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(2, meta("notable"));
        g.add_node(3, meta("notable"));
        g.add_node(9, meta("notable"));
        g.add_edge(0, 1);
        g.add_edge(1, 2);
        g.add_edge(1, 3);
        g.add_edge(1, 9);
        let alloc: HashSet<i64> = [1, 2, 3, 9].into_iter().collect();
        let leap: HashSet<i64> = [9].into_iter().collect();
        let start = Some(0);
        let dep = remove_dependents_ex(&g, &alloc, start, 1, &leap);
        assert!(dep.contains(&1));
        assert!(dep.contains(&2) || dep.contains(&3)); // pelo menos um ramo órfão
        assert!(!dep.contains(&9), "leap node is a root");
    }

    #[test]
    fn prune_after_socket_removes_loose_leap() {
        let mut g = TreeGraph::new();
        g.add_node(0, meta_start(0));
        g.add_node(1, meta("normal"));
        g.add_node(9, meta("notable"));
        g.add_edge(0, 1);
        let alloc: HashSet<i64> = [1, 9].into_iter().collect();
        // Sem leap (socket tirado): 9 órfão.
        let mut o = prune_unreachable(&g, &alloc, Some(0), &HashSet::new());
        o.sort();
        assert_eq!(o, vec![9]);
        // Com leap: fica.
        assert!(prune_unreachable(&g, &alloc, Some(0), &[9].into_iter().collect()).is_empty());
    }
}
