"""Installed source wheel: scalar, Arrow and optional local Spark consumers."""
import sys

import dax_parse as dax
from dax_parse.syntax import Call, Evaluate


def scalar():
    source = "/* totals */ DEFINE VAR a=1 VAR b=a+a EVALUATE TOPN(3, {b}) EVALUATE {a}"
    doc = dax.Document(source, source_kind="Query")
    assert next(next(doc.root.tokens()).leading_trivia).text == "/* totals */"
    analysis = doc.analysis()
    assert analysis is not None
    top = next(doc.root.walk(Call, name="TOPN"))
    first = next(doc.root.walk(Evaluate))
    a = analysis.declarations()[0]
    sites = [u for u in analysis.occurrences() if u["target"] == a["id"]]
    assert len(analysis.visible(top)) == 2 and analysis.traverse(first)["max_chain"] == 1
    assert len(sites) == 3 and analysis.metrics()["calls"] == 1


def arrow():
    import pyarrow as pa
    import pyarrow.compute as pc

    rows = pa.array([None, "// empty", "(", "1", "VAR a=1 RETURN F(a+a)"])
    counts = dax.analyze_arrow(rows, ["calls", "max_call_depth"])
    assert counts.field("calls").to_pylist() == [None, None, None, 0, 1]
    facts = dax.analyze_arrow(rows, ["occurrences", "edges"])
    edges = facts.field("edges")
    assert pc.list_parent_indices(edges).to_pylist() == [4]
    assert pc.list_flatten(edges)[0].as_py()["sites"] == [1, 2]


def analyze_batches(batches):
    import pyarrow as pa

    for batch in batches:
        report = dax.analyze_arrow(batch.column("formula"), ["calls", "edges"])
        yield pa.record_batch(
            [batch.column("id"), report.field("status"), report.field("calls"), report.field("edges")],
            names=["id", "status", "calls", "edges"],
        )


def spark():
    from pyspark.sql import SparkSession, functions as f

    session = (SparkSession.builder.master("local[1]").appName("Local DAX relationships")
               .config("spark.ui.enabled", "false")
               .config("spark.sql.execution.arrow.maxRecordsPerBatch", 2).getOrCreate())
    try:
        data = session.createDataFrame(
            [(1, None), (2, "1"), (3, "F("), (4, "VAR a=1 RETURN F(a+a)")],
            "id long, formula string",
        )
        facts = data.mapInArrow(
            analyze_batches,
            "id long, status string, calls long, edges array<struct<owner:bigint,target:bigint,sites:array<bigint>>>",
        )
        edges = facts.select("id", "calls", f.explode("edges").alias("edge"))
        rows = edges.select("id", "calls", "edge.sites").collect()
        assert [tuple(row) for row in rows] == [(4, 1, [1, 2])]
    finally:
        session.stop()


if __name__ == "__main__":
    scalar()
    arrow()
    if "--spark" in sys.argv:
        spark()
