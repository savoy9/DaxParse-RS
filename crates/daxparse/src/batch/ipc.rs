use super::*;
use crate::args::kind_named;
use crate::input::Reader;
use arrow_array::{
    Array, BooleanArray, Int32Array, StringArray, StructArray, UInt64Array, cast::AsArray,
};
use arrow_ipc::{
    reader::{FileReader, StreamReader, read_footer_length},
    writer::{FileWriter, StreamWriter},
};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::sync::Arc;

pub(super) struct Sink<'a> {
    out: Option<&'a mut dyn Write>,
    format: Format,
    writer: Option<(SchemaRef, Writer<'a>)>,
}

enum Writer<'a> {
    Stream(StreamWriter<&'a mut dyn Write>),
    File(FileWriter<&'a mut dyn Write>),
}

impl<'a> Sink<'a> {
    pub(super) fn new(out: &'a mut dyn Write, format: Format) -> Self {
        Self {
            out: Some(out),
            format,
            writer: None,
        }
    }

    pub(super) fn write(&mut self, product: Product) -> io::Result<()> {
        let data = match product {
            Product::Json(bytes) => return self.out.as_mut().unwrap().write_all(&bytes),
            Product::Arrow(data) => data,
        };
        if self.writer.is_none() {
            let out = self.out.take().unwrap();
            let schema = data.schema();
            let writer = if self.format == Format::Arrow {
                Writer::Stream(StreamWriter::try_new(out, &schema).map_err(invalid)?)
            } else {
                Writer::File(FileWriter::try_new(out, &schema).map_err(invalid)?)
            };
            self.writer = Some((schema, writer));
        }
        let (schema, writer) = self.writer.as_mut().unwrap();
        if data.schema() != *schema {
            return Err(invalid("incompatible passthrough schema"));
        }
        if data.num_rows() == 0 {
            return Ok(());
        }
        match writer {
            Writer::Stream(w) => w.write(&data),
            Writer::File(w) => w.write(&data),
        }
        .map_err(invalid)
    }

    pub(super) fn finish(self) -> io::Result<()> {
        match self.writer {
            None => self.out.unwrap().flush(),
            Some((_, Writer::Stream(mut w))) => {
                w.finish().map_err(invalid)?;
                w.get_mut().flush()
            }
            Some((_, Writer::File(mut w))) => {
                w.finish().map_err(invalid)?;
                w.get_mut().flush()
            }
        }
    }
}

fn string_column<'a>(batch: &'a RecordBatch, name: &str) -> io::Result<&'a ArrayRef> {
    let column = batch
        .column_by_name(name)
        .ok_or_else(|| invalid(format!("missing column {name:?}")))?;
    dax_arrow::bindings::check_type(column.data_type())
        .map_err(|e| invalid(format!("{name:?}: {e}")))?;
    Ok(column)
}

pub(super) fn string(column: &ArrayRef, i: usize) -> Option<&str> {
    column.is_valid(i).then(|| match column.data_type() {
        DataType::Utf8 => column.as_string::<i32>().value(i),
        DataType::LargeUtf8 => column.as_string::<i64>().value(i),
        DataType::Utf8View => column.as_string_view().value(i),
        _ => unreachable!("validated string column"),
    })
}

fn consume(job: &mut Job, name: &str, data: RecordBatch) -> io::Result<()> {
    let opt = job.options;
    let b = &opt.batch;
    let schema = data.schema();
    let mut names = std::collections::HashSet::new();
    for f in schema.fields() {
        if !names.insert(f.name()) {
            return Err(invalid(format!("duplicate column {:?}", f.name())));
        }
    }
    let sources = string_column(&data, b.column())?;
    let kinds = b
        .kind_column
        .as_ref()
        .map(|k| string_column(&data, k))
        .transpose()?;
    let keep = if b.keep_all {
        (0..data.num_columns()).collect::<Vec<_>>()
    } else {
        b.keep
            .iter()
            .map(|k| schema.index_of(k).map_err(invalid))
            .collect::<io::Result<Vec<_>>>()?
    };
    for &k in &keep {
        passthrough::check_names(schema.field(k).data_type())?;
    }
    for start in (0..data.num_rows().max(1)).step_by(b.size()) {
        let len = b.size().min(data.num_rows() - start);
        let mut rows = Vec::with_capacity(len);
        for i in start..start + len {
            let index = job.counts.rows + rows.len() as u64;
            let kind = match kinds {
                Some(k) => string(k, i)
                    .and_then(kind_named)
                    .ok_or_else(|| invalid(format!("row_index {index}: null or unknown kind")))?,
                None => opt.kind,
            };
            let mut fields = Object::new();
            if !opt.format.arrow() {
                for &k in &keep {
                    let key = schema.field(k).name();
                    let value = passthrough::decode(data.column(k), i)
                        .map_err(|e| invalid(format!("row_index {index}: {key:?}: {e}")))?;
                    fields.insert(key.clone(), value);
                }
            }
            rows.push(Row {
                source: string(sources, i).map(str::to_owned),
                kind,
                keep: fields,
            });
        }
        let columns = keep
            .iter()
            .map(|&i| (schema.fields()[i].clone(), data.column(i).slice(start, len)))
            .collect();
        job.submit(name, &rows, columns)?;
    }
    Ok(())
}

struct Counted {
    reader: BufReader<Reader>,
    bytes: u64,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.reader.read(buf)?;
        self.bytes += n as u64;
        Ok(n)
    }
}

pub(super) fn stream(job: &mut Job, name: &str, reader: Reader) -> io::Result<()> {
    // StreamReader rejects unknown message types; StreamDecoder skips NONE.
    let mut input = Counted {
        reader: BufReader::new(reader),
        bytes: 0,
    };
    let mut batches = StreamReader::try_new(&mut input, None).map_err(invalid)?;
    let mut seen = false;
    for batch in batches.by_ref() {
        consume(job, name, batch.map_err(invalid)?)?;
        seen = true;
    }
    if !seen {
        consume(job, name, RecordBatch::new_empty(batches.schema()))?;
    }
    // EOF at a message boundary is valid; a partial length or data after
    // an explicit end marker must not silently truncate the result.
    if !input.bytes.is_multiple_of(4) || !input.reader.fill_buf()?.is_empty() {
        return Err(invalid(format!(
            "truncated or trailing IPC data at byte {}",
            input.bytes
        )));
    }
    job.bytes += input.bytes;
    Ok(())
}

// The IPC file reader allocates from declared lengths before reading the
// corresponding bytes. Check them against the actual file first.
fn check_file(reader: &mut (impl Read + Seek), len: u64) -> io::Result<()> {
    let mut magic = [0; 6];
    reader.read_exact(&mut magic)?;
    if &magic != b"ARROW1" {
        return Err(invalid("invalid Arrow file signature"));
    }
    reader.seek(SeekFrom::End(-10))?;
    let mut tail = [0; 10];
    reader.read_exact(&mut tail)?;
    let size = read_footer_length(tail).map_err(invalid)?;
    let start = len
        .checked_sub(size as u64 + 10)
        .filter(|&n| n >= 8)
        .ok_or_else(|| invalid("invalid Arrow footer size"))?;
    reader.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes)?;
    let footer = arrow_ipc::root_as_footer(&bytes).map_err(invalid)?;
    for blocks in [footer.dictionaries(), footer.recordBatches()]
        .into_iter()
        .flatten()
    {
        for block in blocks {
            if block.offset() < 8
                || block.metaDataLength() <= 0
                || block.bodyLength() < 0
                || block
                    .offset()
                    .checked_add(i64::from(block.metaDataLength()))
                    .and_then(|n| n.checked_add(block.bodyLength()))
                    .is_none_or(|n| n as u64 > start)
            {
                return Err(invalid(format!(
                    "invalid Arrow block at byte {}",
                    block.offset()
                )));
            }
        }
    }
    reader.rewind()
}

pub(super) fn file(job: &mut Job, name: &str, reader: Reader) -> io::Result<()> {
    let file = match reader {
        Reader::File(f) => f,
        Reader::Stdin(mut stdin) => {
            let mut tmp = tempfile::tempfile()?;
            io::copy(&mut stdin, &mut tmp)?;
            tmp.rewind()?;
            tmp
        }
    };
    let len = file.metadata()?.len();
    job.bytes += len;
    let mut reader = BufReader::new(file);
    check_file(&mut reader, len)?;
    let mut batches = FileReader::try_new(reader, None).map_err(invalid)?;
    if batches.num_batches() == 0 {
        consume(job, name, RecordBatch::new_empty(batches.schema()))?;
    }
    for i in 0..batches.num_batches() {
        let batch = batches
            .next()
            .ok_or_else(|| invalid(format!("missing Arrow record batch {i}")))?;
        consume(job, name, batch.map_err(invalid)?)?;
    }
    Ok(())
}

pub(super) fn report(
    opt: &Options,
    plan: &BatchPlan,
    rows: &[Row],
    mut columns: Columns,
    base: u64,
    counts: &mut Counts,
) -> io::Result<RecordBatch> {
    for (_, column) in &mut columns {
        *column = passthrough::compact(column)?;
    }
    let inputs: Vec<_> = rows.iter().map(|r| (r.source.as_deref(), r.kind)).collect();
    let kind = opt.batch.kind_column.is_none().then_some(opt.kind);
    let result = plan.run(&inputs, kind).map_err(worker_failure)?;
    let states = result.column_by_name("status").unwrap().as_string::<i32>();
    let diagnostics = result
        .column_by_name("diagnostics")
        .unwrap()
        .as_list::<i32>();
    let issues: &StructArray = diagnostics.values().as_struct();
    let severity = issues
        .column_by_name("severity")
        .unwrap()
        .as_string::<i32>();
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let check = opt.command == Command::Check;
    for (i, offsets) in diagnostics.value_offsets().windows(2).enumerate() {
        let levels = severity.slice(offsets[0] as usize, (offsets[1] - offsets[0]) as usize);
        let n = levels.iter().filter(|s| *s == Some("Warning")).count();
        counts.record(states.value(i), n);
        if check {
            warnings.push(diagnostics.is_valid(i).then_some(n as i32));
            errors.push(
                diagnostics
                    .is_valid(i)
                    .then(|| levels.iter().filter(|s| *s == Some("Error")).count() as i32),
            );
        }
    }
    let kept = columns.len();
    let mut add = |key: &str, array: ArrayRef| {
        let field = Field::new(key, array.data_type().clone(), true);
        columns.push((Arc::new(field), array));
    };
    add(
        "row_index",
        Arc::new(UInt64Array::from_iter_values(
            base..base + rows.len() as u64,
        )),
    );
    add(
        "source_kind",
        Arc::new(StringArray::from_iter_values(
            rows.iter().map(|r| format!("{:?}", r.kind)),
        )),
    );
    if opt.include_source {
        add(
            "source",
            Arc::new(StringArray::from_iter(inputs.iter().map(|r| r.0))),
        );
    }
    if check {
        add(
            "valid",
            Arc::new(BooleanArray::from_iter(
                errors.iter().map(|e| e.map(|n| n == 0)),
            )),
        );
        add("error_count", Arc::new(Int32Array::from(errors)));
        add("warning_count", Arc::new(Int32Array::from(warnings)));
    }
    for (field, array) in result.fields().iter().zip(result.columns()) {
        if field.name() != "diagnostics" || opt.selection.diagnostics {
            columns.push((field.clone(), array.clone()));
        }
    }
    for (f, _) in &mut columns[kept..] {
        let name = opt.batch.generated(f.name());
        *f = Arc::new(f.as_ref().clone().with_name(name));
    }
    let mut names = std::collections::HashSet::new();
    for (f, _) in &columns {
        if !names.insert(f.name()) {
            return Err(invalid(format!(
                "column collision {:?}; use --prefix",
                f.name()
            )));
        }
    }
    let (fields, arrays): (Vec<_>, Vec<_>) = columns.into_iter().unzip();
    RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).map_err(invalid)
}
