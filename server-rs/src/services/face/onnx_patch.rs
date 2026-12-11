//! Minimal ONNX protobuf rewriting so the OpenCV zoo models run well under
//! ONNX Runtime.
//!
//! - YuNet declares a fixed 1x3x640x640 input and SFace a batch size of 1,
//!   but both graphs are shape-agnostic (reshapes use -1, resizes use scales,
//!   SFace ends in Flatten + Gemm). OpenCV ignores declared shapes; ONNX
//!   Runtime enforces them. Every fixed dimension of the graph inputs/outputs
//!   becomes symbolic and the intermediate `value_info` annotations are
//!   dropped.
//! - SFace also lists all of its weights as graph inputs, which makes ONNX
//!   Runtime treat them as overridable and skip constant folding (e.g.
//!   folding batch norms into convolutions). Those inputs are removed.

use std::collections::HashSet;

use anyhow::{Context, bail};

// Field numbers from onnx.proto.
const MODEL_GRAPH: u32 = 7;
const GRAPH_INITIALIZER: u32 = 5;
const TENSOR_NAME: u32 = 8;
const GRAPH_INPUT: u32 = 11;
const GRAPH_OUTPUT: u32 = 12;
const GRAPH_VALUE_INFO: u32 = 13;
const VALUE_INFO_NAME: u32 = 1;
const VALUE_INFO_TYPE: u32 = 2;
const TYPE_TENSOR: u32 = 1;
const TENSOR_SHAPE: u32 = 2;
const SHAPE_DIM: u32 = 1;
const DIM_VALUE: u32 = 1;
const DIM_PARAM: u32 = 2;

enum Value<'a> {
    Varint(u64),
    Fixed64(&'a [u8]),
    Bytes(&'a [u8]),
    Fixed32(&'a [u8]),
}

enum Output<'a> {
    Keep,
    Drop,
    Bytes(Vec<u8>),
    Other(u32, Value<'a>),
}

pub fn prepare_model(model: &[u8]) -> anyhow::Result<Vec<u8>> {
    rewrite(model, |field, value| match (field, value) {
        (MODEL_GRAPH, Value::Bytes(graph)) => Ok(Output::Bytes(patch_graph(graph)?)),
        _ => Ok(Output::Keep),
    })
    .context("patching ONNX model")
}

fn patch_graph(graph: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut initializers = HashSet::new();
    for_each_field(graph, |field, value| {
        if let (GRAPH_INITIALIZER, Value::Bytes(tensor)) = (field, value) {
            initializers.insert(string_field(tensor, TENSOR_NAME)?);
        }
        Ok(())
    })?;

    rewrite(graph, |field, value| match (field, value) {
        (GRAPH_VALUE_INFO, _) => Ok(Output::Drop),
        (GRAPH_INPUT, Value::Bytes(info))
            if initializers.contains(&string_field(info, VALUE_INFO_NAME)?) =>
        {
            Ok(Output::Drop)
        }
        (GRAPH_INPUT | GRAPH_OUTPUT, Value::Bytes(info)) => Ok(Output::Bytes(patch_value_info(info)?)),
        _ => Ok(Output::Keep),
    })
}

/// The last occurrence of string field `field` in a message, or "".
fn string_field(message: &[u8], field: u32) -> anyhow::Result<String> {
    let mut found = String::new();
    for_each_field(message, |f, value| {
        if f == field
            && let Value::Bytes(bytes) = value
        {
            found = String::from_utf8_lossy(bytes).into_owned();
        }
        Ok(())
    })?;
    Ok(found)
}

fn patch_value_info(info: &[u8]) -> anyhow::Result<Vec<u8>> {
    let name = string_field(info, VALUE_INFO_NAME)?;

    rewrite(info, |field, value| match (field, value) {
        (VALUE_INFO_TYPE, Value::Bytes(ty)) => Ok(Output::Bytes(rewrite(ty, |field, value| {
            match (field, value) {
                (TYPE_TENSOR, Value::Bytes(tensor)) => Ok(Output::Bytes(patch_tensor(tensor, &name)?)),
                _ => Ok(Output::Keep),
            }
        })?)),
        _ => Ok(Output::Keep),
    })
}

fn patch_tensor(tensor: &[u8], name: &str) -> anyhow::Result<Vec<u8>> {
    rewrite(tensor, |field, value| match (field, value) {
        (TENSOR_SHAPE, Value::Bytes(shape)) => {
            let mut index = 0;
            Ok(Output::Bytes(rewrite(shape, |field, value| match (field, value) {
                (SHAPE_DIM, Value::Bytes(dim)) => {
                    let param = format!("{name}_dim{index}");
                    index += 1;
                    Ok(Output::Bytes(rewrite(dim, |field, _| match field {
                        DIM_VALUE => Ok(Output::Other(DIM_PARAM, Value::Bytes(param.as_bytes()))),
                        _ => Ok(Output::Keep),
                    })?))
                }
                _ => Ok(Output::Keep),
            })?))
        }
        _ => Ok(Output::Keep),
    })
}

fn rewrite<'a>(
    buf: &'a [u8],
    mut f: impl FnMut(u32, Value<'a>) -> anyhow::Result<Output<'a>>,
) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(buf.len());
    let mut pos = 0;
    while pos < buf.len() {
        let start = pos;
        let (field, value) = read_field(buf, &mut pos)?;
        match f(field, value)? {
            Output::Keep => out.extend_from_slice(&buf[start..pos]),
            Output::Drop => {}
            Output::Bytes(bytes) => write_field(&mut out, field, &Value::Bytes(&bytes)),
            Output::Other(field, value) => write_field(&mut out, field, &value),
        }
    }
    Ok(out)
}

fn for_each_field<'a>(
    buf: &'a [u8],
    mut f: impl FnMut(u32, Value<'a>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut pos = 0;
    while pos < buf.len() {
        let (field, value) = read_field(buf, &mut pos)?;
        f(field, value)?;
    }
    Ok(())
}

fn read_field<'a>(buf: &'a [u8], pos: &mut usize) -> anyhow::Result<(u32, Value<'a>)> {
    let key = read_varint(buf, pos)?;
    let field = (key >> 3) as u32;
    let value = match key & 7 {
        0 => Value::Varint(read_varint(buf, pos)?),
        1 => Value::Fixed64(take(buf, pos, 8)?),
        2 => {
            let len = read_varint(buf, pos)? as usize;
            Value::Bytes(take(buf, pos, len)?)
        }
        5 => Value::Fixed32(take(buf, pos, 4)?),
        wire => bail!("unsupported protobuf wire type {wire}"),
    };
    Ok((field, value))
}

fn take<'a>(buf: &'a [u8], pos: &mut usize, n: usize) -> anyhow::Result<&'a [u8]> {
    let Some(end) = pos.checked_add(n).filter(|&end| end <= buf.len()) else {
        bail!("truncated protobuf field")
    };
    let bytes = &buf[*pos..end];
    *pos = end;
    Ok(bytes)
}

fn read_varint(buf: &[u8], pos: &mut usize) -> anyhow::Result<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let Some(&byte) = buf.get(*pos) else { bail!("truncated protobuf varint") };
        *pos += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    bail!("protobuf varint too long")
}

fn write_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn write_field(out: &mut Vec<u8>, field: u32, value: &Value) {
    let (wire, payload): (u64, &[u8]) = match value {
        Value::Varint(v) => {
            write_varint(out, u64::from(field) << 3);
            write_varint(out, *v);
            return;
        }
        Value::Fixed64(b) => (1, b),
        Value::Bytes(b) => (2, b),
        Value::Fixed32(b) => (5, b),
    };
    write_varint(out, (u64::from(field) << 3) | wire);
    if wire == 2 {
        write_varint(out, payload.len() as u64);
    }
    out.extend_from_slice(payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes_field(field: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        write_field(&mut out, field, &Value::Bytes(payload));
        out
    }

    fn varint_field(field: u32, v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        write_field(&mut out, field, &Value::Varint(v));
        out
    }

    fn value_info(name: &[u8], dims: &[u64]) -> Vec<u8> {
        let dims: Vec<u8> = dims
            .iter()
            .flat_map(|&d| bytes_field(SHAPE_DIM, &varint_field(DIM_VALUE, d)))
            .collect();
        let tensor = [varint_field(1, 1), bytes_field(TENSOR_SHAPE, &dims)].concat();
        [
            bytes_field(VALUE_INFO_NAME, name),
            bytes_field(VALUE_INFO_TYPE, &bytes_field(TYPE_TENSOR, &tensor)),
        ]
        .concat()
    }

    #[test]
    fn symbolizes_dims_and_drops_value_info_and_weight_inputs() {
        let input = value_info(b"input", &[1, 3, 640, 640]);
        let weight_input = value_info(b"conv_w", &[16, 3, 3, 3]);
        let weight = bytes_field(TENSOR_NAME, b"conv_w");
        let graph = [
            bytes_field(2, b"g"),
            bytes_field(GRAPH_INITIALIZER, &weight),
            bytes_field(GRAPH_INPUT, &input),
            bytes_field(GRAPH_INPUT, &weight_input),
            bytes_field(GRAPH_VALUE_INFO, &input),
        ]
        .concat();
        let model = [varint_field(1, 7), bytes_field(MODEL_GRAPH, &graph)].concat();

        let patched = prepare_model(&model).unwrap();
        let text = String::from_utf8_lossy(&patched);
        for i in 0..4 {
            assert!(text.contains(&format!("input_dim{i}")));
        }
        assert!(!patched.windows(3).any(|w| w == [0x08, 0x80, 0x05]), "640 dim_value remains");

        let mut graph_fields = Vec::new();
        for_each_field(&patched, |field, value| {
            if let (MODEL_GRAPH, Value::Bytes(g)) = (field, value) {
                for_each_field(g, |f, _| {
                    graph_fields.push(f);
                    Ok(())
                })?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(graph_fields, [2, GRAPH_INITIALIZER, GRAPH_INPUT]);
    }
}
