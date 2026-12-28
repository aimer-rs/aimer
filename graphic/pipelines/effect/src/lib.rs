#![doc = include_str!("../README.md")]

mod contract;
mod effect;
mod header;
mod params;
mod pipeline;
mod registry;
mod sdf;
mod source;
mod sprite;
mod stdlib;

pub use contract::{EffectProgram, analyze};
pub use effect::{EffectCommand, ShaderEffect, decode_payload};
pub use header::HEADER_SIZE;
pub use params::ParamWriter;
pub use pipeline::EffectPipeline;
pub use registry::{EffectSpec, generation, register, registered, samples_backdrop};
pub use sdf::{SDF_PAYLOAD_SIZE, SDF_PIPELINE_NAME, SdfDraw, SdfPipeline};
pub use sprite::{
    SPRITE_PIPELINE_NAME, Sprite, SpriteBatch, SpriteFilter, SpritePipeline, SpriteSheet, SpriteSheetError,
};
