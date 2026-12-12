#!/usr/bin/env python3
"""Compare two-facet lookups locally. Requires psycopg 3 and requests.

Use only with a disposable, empty Neo4j container. The PostgreSQL table
is temporary, but the Neo4j import persists until the container is removed.
"""
import argparse
import json
import os
import statistics
import time
import zipfile
from pathlib import Path

import psycopg
import requests

CASES = [
    ("서울 주거", "region", "seoul", "field", "housing"),
    ("부산 교육", "region", "busan", "field", "education"),
    ("휴학생 장학금", "enrollment", "on_leave", "type", "scholarship"),
    ("경기도 복지", "region", "gyeonggi", "field", "welfare"),
    ("서울 취업", "region", "seoul", "field", "employment"),
    ("존재하지 않는 값", "region", "missing", "type", "benefit"),
]


def compare(archive, port):
    with zipfile.ZipFile(archive) as wiki:
        rows = [json.loads(line) for line in wiki.read("raw/benefits.jsonl").splitlines()]
    edges = sorted({(p["id"], k, v) for p in rows for k, vs in p["relations"].items()
                    for v in (vs if isinstance(vs, list) else [vs]) if v})
    config = psycopg.conninfo.conninfo_to_dict(os.environ["DATABASE_URL"])
    if config.get("host") not in ("127.0.0.1", "localhost") or config.get("hostaddr") or config.get("service"):
        raise ValueError("Use a local PostgreSQL test instance")
    session = requests.Session()
    session.trust_env = False
    session.auth = ("neo4j", os.environ["NEO4J_PASSWORD"])

    def neo(query, **values):
        res = session.post(f"http://127.0.0.1:{port}/db/neo4j/tx/commit",
                           json={"statements": [{"statement": query, "parameters": values}]},
                           timeout=45, allow_redirects=False)
        res.raise_for_status()
        payload = res.json()
        if payload["errors"]:
            raise RuntimeError(payload["errors"][0]["code"])
        return [x["row"] for x in payload["results"][0]["data"]]

    if neo("MATCH (n) RETURN count(n)") != [[0]]:
        raise ValueError("Use an empty Neo4j test database")
    report = {"programs": len(rows), "edges": len(edges), "concepts": len({(k,v) for _,k,v in edges}),
              "cases": [], "runs": 12}
    with psycopg.connect(**config) as conn, conn.cursor() as cursor:
        cursor.execute("CREATE TEMP TABLE facts(pid text,k text,v text,PRIMARY KEY(pid,k,v)) ON COMMIT DROP")
        with cursor.copy("COPY facts FROM STDIN") as cp:
            for row in edges:
                cp.write_row(row)
        cursor.execute("CREATE INDEX facet_index ON facts(k,v,pid)")
        cursor.execute("ANALYZE facts")
        neo("CREATE CONSTRAINT prog IF NOT EXISTS FOR (p:Program) REQUIRE p.id IS UNIQUE")
        neo("CREATE CONSTRAINT concept IF NOT EXISTS FOR (n:Concept) REQUIRE (n.k,n.v) IS UNIQUE")
        for i in range(0, len(edges), 1500):
            neo("UNWIND $rows AS r MERGE (p:Program {id:r[0]}) MERGE (v:Concept {k:r[1],v:r[2]}) "
                "MERGE (p)-[:HAS]->(v)", rows=edges[i:i+1500])
        if neo("MATCH ()-[e:HAS]->() RETURN count(e)") != [[len(edges)]]:
            raise ValueError("Edge import mismatch")

        def postgres(params):
            cursor.execute("SELECT a.pid FROM facts a JOIN facts b ON a.pid=b.pid "
                           "WHERE a.k=%s AND a.v=%s AND b.k=%s AND b.v=%s ORDER BY a.pid", params)
            return [r[0] for r in cursor.fetchall()]

        def cypher(params):
            return [r[0] for r in neo("MATCH (a:Concept {k:$k,v:$v})<-[:HAS]-(p:Program)-[:HAS]->"
                                      "(b:Concept {k:$m,v:$n}) RETURN p.id ORDER BY p.id",
                                      **dict(zip("kvmn", params)))]

        for title, *params in CASES:
            expected = postgres(params)
            samples = [[], []]
            for i in range(2 + report["runs"]):
                for j in (i % 2, 1 - i % 2):
                    t = time.perf_counter()
                    actual = (postgres, cypher)[j](params)
                    elapsed = (time.perf_counter() - t) * 1000
                    if actual != expected:
                        raise ValueError(f"Programme IDs differ in {title}")
                    if i >= 2:
                        samples[j].append(elapsed)
            report["cases"].append({"question": title, "n": len(expected),
                                    "pg_ms": round(statistics.median(samples[0]), 2),
                                    "neo_ms": round(statistics.median(samples[1]), 2)})
    return report


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument("wiki", type=Path)
    cli.add_argument("--port", type=int, required=True)
    args = cli.parse_args()
    print(json.dumps(compare(args.wiki, args.port), ensure_ascii=False, indent=2))
