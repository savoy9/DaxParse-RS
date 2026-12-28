"""Group synthetic Query captures. Run with --spark for the distributed version."""
import sys

import dax_parse as dax
import pyarrow as pa
import pyarrow.compute as pc


PREFIX = "EVALUATE FILTER(Sales, Sales[Amount] >"
EVENTS = [
    (1, "east", PREFIX + " 100)", 10),
    (2, "west", PREFIX + " 100)", 20),
    (3, "east", PREFIX + " 500)", 30),
    (4, "east", PREFIX, 40),
]
FIELDS = ["l1", "l2", "l2_canonical", "template", "literals"]


def scalar(source):
    try:
        analysis = dax.Document(source, source_kind="Query").analysis()
    except SyntaxError as error:
        assert error.diagnostics
        return None
    return analysis.fingerprints(FIELDS) if analysis else None


def check(facts):
    assert len(facts) == 4 and sum(f["ms"] for f in facts) == 100
    assert len({f["source"] for f in facts}) == 3
    assert all(f["fingerprint_error"] is None for f in facts)
    valid = [f for f in facts if f["l2"] is not None]
    assert len(valid) == 3 and facts[3]["status"] == "invalid"
    assert len({bytes(f["l1"]) for f in valid}) == 2
    assert {bytes(f["l2"]).hex() for f in valid} == {"4f60a79306cadebacbca38584533fb0f"}
    assert len({(f["tenant"], bytes(f["l2"])) for f in valid}) == 2
    # Compare actual streams for exact equality, not just the short keys.
    assert len({bytes(f["l2_canonical"]) for f in valid}) == 1
    representative = min(valid, key=lambda f: f["id"])
    assert representative["template"] == PREFIX + " @p0)"


def arrow():
    captures = pa.array([event[2] for event in EVENTS]).dictionary_encode()
    reports = dax.analyze_arrow(captures.dictionary, FIELDS, "Query")
    assert len(reports) == 3
    by_source = {source: scalar(source) for source in captures.dictionary.to_pylist()}
    assert reports.type.field("l2").metadata[b"dax.source_kind"] == b"Query"
    # The dictionary index is a local join key, never the fingerprint.
    joined = pc.take(reports, captures.indices)
    facts = []
    for (event, tenant, source, ms), result in zip(EVENTS, joined.to_pylist()):
        one = by_source[source]
        if one is None:
            assert result["status"] == "invalid"
        else:
            assert all(result[k] == one[k] for k in [*FIELDS, "placeholders"])
        facts.append(dict(result, id=event, tenant=tenant, source=source, ms=ms))
    check(facts)
    literals = reports.field("literals")
    detail = pa.table({"capture": pc.list_parent_indices(literals), "literal": pc.list_flatten(literals)})
    assert detail.num_rows == 2 and "ms" not in detail.column_names


def analyze_batches(batches):
    for batch in batches:
        source = batch.column("source")
        reports = dax.analyze_arrow(source, FIELDS, "Query")
        arrays = [source]
        for field, values in zip(reports.type, reports.flatten()):
            # Spark BinaryType requires ordinary rather than fixed-width binary.
            arrays.append(values.cast(pa.binary()) if pa.types.is_fixed_size_binary(field.type) else values)
        yield pa.record_batch(arrays, names=["source", *reports.type.names])


def spark():
    from pyspark.sql import SparkSession, functions as f
    from pyspark.sql.pandas.types import from_arrow_schema

    session = (SparkSession.builder.master("local[2]").appName("DAX workloads")
               .config("spark.ui.enabled", "false").config("spark.sql.shuffle.partitions", 2)
               .config("spark.sql.execution.arrow.maxRecordsPerBatch", 1).getOrCreate())
    try:
        events = session.createDataFrame(EVENTS, "id long, tenant string, source string, ms long")
        report = dax.analyze_arrow(pa.array([], type=pa.string()), FIELDS, "Query")
        schema = from_arrow_schema(pa.schema([pa.field("source", pa.string()), *report.type]))
        for field in report.type:
            if field.metadata:
                schema[field.name].metadata = {k.decode(): v.decode() for k, v in field.metadata.items()}
        # Materialize this consumer's dimension once for several Spark actions.
        captures = events.select("source").distinct().repartition(2).mapInArrow(analyze_batches, schema).persist()
        assert captures.schema["l2"].metadata["dax.level"] == "2"
        assert captures.count() == 3
        facts = events.join(captures, "source", "left")
        check(facts.orderBy("id").collect())
        groups = facts.filter("l2 IS NOT NULL").groupBy("l2").agg(f.sum("ms").alias("ms"))
        assert [row.ms for row in groups.collect()] == [60]
        detail = captures.select("source", f.explode("literals").alias("literal"))
        assert detail.count() == 2 and "ms" not in detail.columns
        captures.unpersist()
    finally:
        session.stop()


if __name__ == "__main__":
    arrow()
    if "--spark" in sys.argv:
        spark()
