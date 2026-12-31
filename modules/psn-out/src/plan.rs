//! PSN Out's runtime plan (`sentinel:runtime/prepare@0.2.0`): its parameters
//! and its `trackers` input's element, which a link is checked against.

use crate::bindings::exports::sentinel::runtime0_2_0::prepare::Guest as PrepareGuest;
use crate::bindings::sentinel::buffers::types::{ElementLayout, FieldLayout};
use crate::bindings::sentinel::graphics::types::Diagnostic;
use crate::bindings::sentinel::runtime0_2_0::types as plan;
use crate::Component;
use sentinel_psn::record;

/// The parameters as the manifest declares them: name, type and default.
const PARAMETERS: [(&str, &str, &str); 6] = [
    ("transmit", "bool", "true"),
    ("address", "text", "\"127.0.0.1\""),
    ("port", "int", "56565"),
    ("interface_address", "enum", "\"any\""),
    ("system_name", "text", "\"Sentinel\""),
    ("rate_hz", "float", "60.0"),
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
                name: crate::INPUT.into(),
                direction: plan::PortDirection::Input,
                value_type: "buffer".into(),
                required: false,
                extent: None,
                format: None,
                buffer: Some(plan::BufferPort { element_layout: layout(), count: None, mirror: false, buffer: None }),
            }],
            shaders: Vec::new(),
            resources: Vec::new(),
            source_map: Vec::new(),
            passes: Vec::new(),
            prepare_ms: 0.0,
        })
    }
}
