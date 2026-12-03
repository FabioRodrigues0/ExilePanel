#!/usr/bin/env python3
"""Clusters da árvore 1.0 visualmente iguais aos da árvore atual PoE2 (0.5).

Gera `same_as_current.json`: para cada cluster (grupo da 0.5) que existe igual
na 1.0, os nós do grafo 1.0 com o nome/stats/escolhas da 0.5.

Uso: python3 -I match_current_clusters.py <gamedata.db> [saída.json]

Critério (estrito — na dúvida, não copia):
- alinhamento p10 = S * p05 + T (px de main.jpg);
- cada nó do grupo 0.5 (sem only_image / class_start) tem um nó 1.0 a <= 3 px,
  o 2.º mais próximo a > 6 px, e nenhum outro nó 0.5 aponta para o mesmo;
- o raio do planner bate com o tipo (normal/attribute/jewel 4, notable 7,
  keystone 10);
- as ligações internas do grupo são as mesmas nas duas árvores;
- nenhum nó 1.0 sem par na 0.5 dentro da área do grupo;
- grupos com pelo menos 2 nós (um nó sozinho não chega para dizer que o
  cluster é o mesmo);
- grupos com um nome que a revelação lista (posicionado ou não) ficam de fora.

Jewel sockets: na 0.5 cada socket é um grupo de um só nó, por isso o "cluster"
do socket é o próprio socket e as suas ligações. Marca-se o nó 1.0 quando o
socket 0.5 tem par a <= 3 px (mesmas regras acima), com o mesmo raio, e todos
os vizinhos 0.5 têm par a <= 3 px que são exatamente os vizinhos do nó 1.0
(mesmas ligações). A arte da 1.0 não distingue sockets de nós pequenos.
"""
import collections
import json
import math
import os
import sqlite3
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
S = 0.1079162871676049
T = (1375.97119140625, 1422.9183349609375)
TOL = 3.0
MIN_NODES = 2
RADIUS = {"normal": 4, "attribute": 4, "notable": 7, "keystone": 10, "jewel_socket": 4}


def main():
    db = sys.argv[1]
    out = sys.argv[2] if len(sys.argv) > 2 else os.path.join(ROOT, "same_as_current.json")
    g = json.load(open(os.path.join(ROOT, "graph.json")))
    preview = json.load(open(os.path.join(ROOT, "preview.json")))
    P = g["nodes"]
    c = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    ver = "0_5"
    consts = json.loads(
        c.execute(
            "SELECT constants FROM passive_tree_versions WHERE game='poe2' AND tree_version=?", (ver,)
        ).fetchone()[0]
    )
    radii, angles = consts["orbitRadii"], consts["orbitAnglesByOrbit"]
    rows = c.execute(
        """SELECT n.id, n.node_id, n.name, n.node_type, n.group_id, n.orbit, n.orbit_index, l.x, l.y,
                  (SELECT json_group_array(text) FROM (SELECT text FROM passive_node_stats
                       WHERE node_ref = n.id ORDER BY line_index))
           FROM passive_nodes n JOIN tree_layout_nodes l
             ON l.game = n.game AND l.tree_version = n.tree_version AND l.node_id = n.node_id
           WHERE n.game = 'poe2' AND n.tree_version = ? AND n.ascendancy_name IS NULL""",
        (ver,),
    ).fetchall()
    choices = collections.defaultdict(list)
    for ref, stats in c.execute(
        """SELECT ch.node_ref, ch.stats FROM passive_node_choices ch
           JOIN passive_nodes n ON n.id = ch.node_ref
           WHERE n.game = 'poe2' AND n.tree_version = ? ORDER BY ch.node_ref, ch.choice_index""",
        (ver,),
    ):
        choices[ref].append(json.loads(stats) if stats else [])
    nodes = []
    for ref, nid, name, typ, grp, orb, oi, x, y, st in rows:
        if typ == "class_start":
            continue
        nodes.append(
            dict(ref=ref, id=nid, name=name, type=typ, group=grp, orbit=orb, oi=oi, x=x, y=y,
                 stats=json.loads(st) if st else [], choices=choices.get(ref, []),
                 p=(S * x + T[0], S * y + T[1]))
        )
    e05 = {frozenset(e) for e in c.execute(
        "SELECT from_node, to_node FROM tree_layout_edges WHERE game='poe2' AND tree_version=?", (ver,))}
    e10 = {frozenset((a, b)) for a, b, _ in g["edges"]}

    grid = collections.defaultdict(list)
    for i, (x, y, _) in enumerate(P):
        grid[(int(x // 20), int(y // 20))].append(i)

    def near(p, reach=2):
        gx, gy = int(p[0] // 20), int(p[1] // 20)
        out = []
        for dx in range(-reach, reach + 1):
            for dy in range(-reach, reach + 1):
                for j in grid[(gx + dx, gy + dy)]:
                    out.append((math.hypot(P[j][0] - p[0], P[j][1] - p[1]), j))
        return sorted(out)

    by_id = {n["id"]: n for n in nodes}
    nodes = [n for n in nodes if n["type"] != "only_image"]
    cand = {}
    for n in nodes:
        o = near(n["p"])
        if o and o[0][0] <= TOL and (len(o) < 2 or o[1][0] > 2 * TOL):
            cand[n["id"]] = o[0][1]
    hits = collections.Counter(cand.values())
    match = {k: v for k, v in cand.items() if hits[v] == 1}
    used = set(match.values())

    revealed = {n["name"].lower() for grp in preview["main"]["known_unplaced"] for n in grp["nodes"]}
    revealed |= {p["name"].lower() for p in preview["main"]["placed"]}
    placed_nodes = {p["node"] for p in preview["main"]["placed"] if "node" in p}

    groups = collections.defaultdict(list)
    for n in nodes:
        groups[n["group"]].append(n)
    clusters = []
    for gid in sorted(groups):
        ns = groups[gid]
        if len(ns) < MIN_NODES or not all(n["id"] in match for n in ns):
            continue
        if any(P[match[n["id"]]][2] != RADIUS[n["type"]] for n in ns):
            continue
        ids = {n["id"] for n in ns}
        inv = {match[i]: i for i in ids}
        if {e for e in e05 if e <= ids} != {frozenset(inv[x] for x in e) for e in e10 if e <= set(inv)}:
            continue
        cs = []
        for n in ns:
            r, a = radii[n["orbit"]], angles[n["orbit"]][n["oi"]]
            cs.append((n["x"] - r * math.sin(a), n["y"] + r * math.cos(a)))
        cx = sum(x for x, _ in cs) / len(cs)
        cy = sum(y for _, y in cs) / len(cs)
        pc = (S * cx + T[0], S * cy + T[1])
        R = max(math.hypot(n["p"][0] - pc[0], n["p"][1] - pc[1]) for n in ns)
        if any(
            math.hypot(x - pc[0], y - pc[1]) <= R + 4 and j not in used
            for j, (x, y, _) in enumerate(P)
        ):
            continue
        if any(n["name"].lower() in revealed or match[n["id"]] in placed_nodes for n in ns):
            continue
        clusters.append({
            "group": gid,
            "nodes": [
                {k: v for k, v in (("node", match[n["id"]]), ("id", n["id"]), ("name", n["name"]),
                                   ("type", n["type"]), ("stats", n["stats"]),
                                   ("choices", n["choices"])) if v != []}
                for n in sorted(ns, key=lambda n: match[n["id"]])
            ],
        })
    adj10 = collections.defaultdict(set)
    for a, b, _ in g["edges"]:
        adj10[a].add(b)
        adj10[b].add(a)
    adj05 = collections.defaultdict(set)
    for e in e05:
        if len(e) != 2:
            continue
        a, b = tuple(e)
        adj05[a].add(b)
        adj05[b].add(a)
    sockets = []
    for n in nodes:
        if n["type"] != "jewel_socket" or n["id"] not in match:
            continue
        j = match[n["id"]]
        if P[j][2] != RADIUS["jewel_socket"] or j in placed_nodes:
            continue
        nb = set()
        for k in adj05[n["id"]]:
            m = by_id.get(k)
            o = near(m["p"]) if m else []
            if not o or o[0][0] > TOL:
                nb = None
                break
            nb.add(o[0][1])
        if nb is None or nb != adj10[j]:
            continue
        sockets.append({"node": j, "id": n["id"], "name": n["name"], "neighbours": sorted(nb)})
    sockets.sort(key=lambda s: s["node"])
    doc = {
        "note": "Clusters of the 1.0 planner graph identical to the current PoE2 tree (0.5): same cluster "
                "position, same node positions (<= 3 px in main.jpg), same node sizes and the same links "
                "inside the cluster. Names/stats copied from 0.5. Generated by tools/match_current_clusters.py.",
        "source": "poe2 0_5",
        "alignment": {"s": S, "t": list(T)},
        "clusters": clusters,
        "jewel_sockets": sockets,
    }
    with open(out, "w") as f:
        json.dump(doc, f, ensure_ascii=False, indent=1)
        f.write("\n")
    n_nodes = sum(len(c["nodes"]) for c in clusters)
    jewels = [n["node"] for c in clusters for n in c["nodes"] if n["type"] == "jewel_socket"]
    print(f"{len(clusters)} clusters, {n_nodes} nodes, jewel sockets in clusters {jewels}")
    print(f"jewel sockets (same place and links): {[s['node'] for s in sockets]}")


if __name__ == "__main__":
    main()
