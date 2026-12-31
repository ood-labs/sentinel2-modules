//! PSN In's runtime plan (`sentinel:runtime/prepare@0.2.0`): its parameters
//! as its manifest declares them, and its `trackers` output, a persistent
//! buffer of 256 `TrackerRecord` rows that the tick writes from the CPU.

use crate::bindings::exports::sentinel::runtime0_2_0::prepare::Guest as PrepareGuest;
use crate::bindings::sentinel::buffers::types::{ElementLayout, FieldLayout};
use crate::bindings::sentinel::graphics::types::Diagnostic;
use crate::bindings::sentinel::runtime0_2_0::types as plan;
use crate::Component;
use sentinel_psn::record;

/// The output's name, and its buffer's.
pub(crate) const OUTPUT: &str = "trackers";
pub(crate) const BYTES: u64 = (record::ROWS * record::BYTES) as u64;
/// wgpu's buffer usages COPY_SRC, COPY_DST and STORAGE.
const USAGE: u32 = (1 << 2) | (1 << 3) | (1 << 7);

/// The parameters as the manifest declares them: name, type and default.
const PARAMETERS: [(&str, &str, &str); 6] = [
    ("interface_address", "enum", "\"any\""),
    ("port", "int", "56565"),
    ("group", "text", "\"236.10.10.10\""),
    ("source", "enum", "\"first\""),
    ("timeout", "float", "0.5"),
    ("hear_this_app", "bool", "false"),
];

fn layout() -> ElementLayout {
    let field = |(name, wgsl_type, offset, size, alignment): (&str, &str, u32, u32, u32)| FieldLayout {
        name: name.into(),
        wgsl_type: wgsl_type.into(),
        offset,
        size,
        alignment,
    };
    ElementLayout {
        source: record::WGSL.into(),
        element: record::ELEMENT.into(),
        size: record::BYTES as u32,
        alignment: 16,
        stride: record::BYTES as u32,
        fields: record::FIELDS.map(field).into(),
    }
}

impl PrepareGuest for Component {
    fn prepare(_context: plan::PrepareContext) -> Result<plan::ExecutionPlan, Vec<Diagnostic>> {
        let parameters = PARAMETERS
            .iter()
            .map(|(name, value_type, default_json)| plan::ParameterLayout {
                name: (*name).into(),
                value_type: (*value_type).into(),
                offset: 0,
                size: 0,
                alignment: 1,
                default_json: (*default_json).into(),
            })
            .collect();
        Ok(plan::ExecutionPlan {
            parameters,
            ports: vec![plan::PortDecl {
                name: OUTPUT.into(),
                direction: plan::PortDirection::Output,
                value_type: "buffer".into(),
                required: false,
                extent: None,
                format: None,
                buffer: Some(plan::BufferPort {
                    element_layout: layout(),
                    count: Some(record::ROWS as u64),
                    mirror: true,
                    buffer: Some(OUTPUT.into()),
                }),
            }],
            shaders: Vec::new(),
            resources: vec![plan::ResourcePlan::Buffer(plan::BufferPlan {
                name: OUTPUT.into(),
                size: BYTES,
                usage: USAGE,
                element_layout: Some(layout()),
                count: Some(record::ROWS as u64),
                persistent: true,
                port: Some(OUTPUT.into()),
                mirror: true,
            })],
            source_map: Vec::new(),
            passes: Vec::new(),
            prepare_ms: 0.0,
        })
    }
}
