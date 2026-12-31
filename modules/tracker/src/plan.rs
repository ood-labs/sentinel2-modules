//! Tracker's runtime plan (`sentinel:runtime/prepare@0.2.0`): its parameter,
//! its `trackers` input's element, which a link is checked against, and its
//! control outputs.

use crate::bindings::exports::sentinel::runtime0_2_0::prepare::Guest as PrepareGuest;
use crate::bindings::sentinel::buffers::types::{ElementLayout, FieldLayout};
use crate::bindings::sentinel::graphics::types::Diagnostic;
use crate::bindings::sentinel::runtime0_2_0::types as plan;
use crate::Component;
use sentinel_psn::record;

/// The outputs as the manifest declares them.
const OUTPUTS: [&str; 8] = ["position", "x", "y", "z", "speed", "orientation", "validity", "heard"];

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
        let port = |name: &str, direction, value_type: &str, buffer| plan::PortDecl {
            name: name.into(),
            direction,
            value_type: value_type.into(),
            required: false,
            extent: None,
            format: None,
            buffer,
        };
        let trackers = plan::BufferPort { element_layout: layout(), count: None, mirror: false, buffer: None };
        let mut ports = vec![port(crate::INPUT, plan::PortDirection::Input, "buffer", Some(trackers))];
        ports.extend(OUTPUTS.map(|name| port(name, plan::PortDirection::Output, "signal", None)));
        Ok(plan::ExecutionPlan {
            parameters: vec![plan::ParameterLayout {
                name: "tracker_id".into(),
                value_type: "enum".into(),
                offset: 0,
                size: 0,
                alignment: 1,
                default_json: "\"1\"".into(),
            }],
            ports,
            shaders: Vec::new(),
            resources: Vec::new(),
            source_map: Vec::new(),
            passes: Vec::new(),
            prepare_ms: 0.0,
        })
    }
}
