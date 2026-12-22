from pyspark.sql import SparkSession


def check_batches(batches):
    import dax_parse as dax
    import pyarrow as pa

    for batch in batches:
        report = dax.validate_arrow(batch.column("formula"), "Measure")
        yield pa.record_batch(
            [batch.column("id"), report.field("valid"), report.field("error_count")],
            names=["id", "valid", "errors"],
        )


if __name__ == "__main__":
    spark = (
        SparkSession.builder.master("local[1]")
        .appName("DAX syntax")
        .config("spark.sql.execution.arrow.maxRecordsPerBatch", 2)
        .config("spark.ui.enabled", "false")
        .getOrCreate()
    )
    try:
        df = spark.createDataFrame(
            [(1, "[Tax]"), (2, None), (3, "SUM(")], "id long, formula string"
        )
        rows = df.mapInArrow(
            check_batches, "id long, valid boolean, errors int"
        ).orderBy("id").collect()
        assert [tuple(row) for row in rows[:2]] == [(1, True, 0), (2, None, None)]
        assert len(rows) == 3 and rows[2].id == 3
        assert rows[2].valid is False and rows[2].errors > 0
        print(rows)
    finally:
        spark.stop()
